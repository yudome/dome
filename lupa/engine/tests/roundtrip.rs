use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lupa_engine::placement::OmniVramEstimator;
use lupa_engine::{
    BackendProvider, EarsBackend, EarsEvent, EmbedVectors, EngineClient, EngineConfig, EngineEvent,
    EngineServer, EyesBackend, GpuProbe, Listen, Model, OmniBackend, Placement, Placements,
    Residency, ServerHandle,
};
use lupa_eyes::{Detected, ElementKind, Ep, Rect, Rgba};
use lupa_omni::{AskUsage, VramEstimate};
use lupa_stream::{CancelFlag, DecodeStatus, KvPolicy, TokenGroupItem};

struct FakeOmniVram {
    devices: u32,
    free_mb: Option<u64>,
    needed_mb: Box<dyn Fn(i32) -> u64 + Send + Sync>,
}

#[derive(Default)]
struct FakeState {
    ears_loads: AtomicUsize,
    ears_unloads: AtomicUsize,
    ears_loaded: AtomicBool,
    ears_listening: AtomicBool,
    ears_ptt: AtomicBool,
    ears_feeds: AtomicUsize,
    eyes_loads: AtomicUsize,
    eyes_loaded: AtomicBool,
    eyes_ocr: AtomicUsize,
    eyes_embed: AtomicUsize,
    eyes_tiles: Mutex<Vec<Vec<Rect>>>,
    eyes_frames: Mutex<Vec<(u32, u32, Vec<u8>)>>,
    omni_loads: AtomicUsize,
    omni_unloads: AtomicUsize,
    omni_loaded: AtomicBool,
    omni_prefills: AtomicUsize,
    omni_audio: Mutex<Vec<(u64, Vec<f32>)>>,
    omni_images: Mutex<Vec<(u64, usize, u32, u32)>>,
    omni_texts: Mutex<Vec<(u64, String)>>,
    omni_asks: Mutex<Vec<String>>,
    omni_ask_grammars: Mutex<Vec<Option<String>>>,
    ears_plans: Mutex<Vec<Placements>>,
    omni_decode_calls: AtomicUsize,
    omni_decode_run: AtomicUsize,
    gpu_free_mb: Mutex<Option<u64>>,
    ears_fail_gpu: AtomicBool,
    ears_fallback_cpu: AtomicBool,
    eyes_fail_gpu: AtomicBool,
    omni_fail_gpu: AtomicBool,
    gpu_fail_attempts: AtomicUsize,
    omni_vram: Mutex<Option<FakeOmniVram>>,
}

impl FakeState {
    fn set_omni_vram(
        &self,
        devices: u32,
        free_mb: Option<u64>,
        needed_mb: impl Fn(i32) -> u64 + Send + Sync + 'static,
    ) {
        *self.omni_vram.lock().unwrap() = Some(FakeOmniVram {
            devices,
            free_mb,
            needed_mb: Box::new(needed_mb),
        });
    }

    fn omni_vram_estimate(&self, layers: i32) -> VramEstimate {
        let margin = lupa_omni::VRAM_MARGIN_BYTES;
        let margin_mb = margin.div_ceil(1 << 20);
        let guard = self.omni_vram.lock().unwrap();
        let (devices, free_bytes, needed_mb) = match guard.as_ref() {
            Some(fake) => (
                fake.devices,
                fake.free_mb
                    .map_or(u64::MAX, |mb| mb.saturating_mul(1 << 20)),
                (fake.needed_mb)(layers),
            ),
            None => (1, u64::MAX, Model::Omni.vram_mb()),
        };
        VramEstimate {
            required_bytes: needed_mb.saturating_sub(margin_mb).saturating_mul(1 << 20),
            free_bytes,
            margin_bytes: margin,
            devices,
            n_gpu_layers: layers,
            ..VramEstimate::default()
        }
    }
}

impl GpuProbe for FakeState {
    fn free_mb(&self) -> Option<u64> {
        *self.gpu_free_mb.lock().unwrap()
    }
}

struct FakeEars {
    state: Arc<FakeState>,
    loaded: bool,
    listening: bool,
    ptt: bool,
    placements: Placements,
}

impl EarsBackend for FakeEars {
    fn load(&mut self, plan: &Placements) -> Result<Placements, String> {
        let requested_gpu = [plan.wake, plan.vad, plan.stt, plan.eot].contains(&Placement::Gpu);
        if requested_gpu && self.state.ears_fail_gpu.load(Ordering::Acquire) {
            self.state.gpu_fail_attempts.fetch_add(1, Ordering::AcqRel);
            return Err("CUDA out of memory".to_string());
        }
        self.loaded = true;
        self.state.ears_plans.lock().unwrap().push(*plan);
        self.state.ears_loads.fetch_add(1, Ordering::AcqRel);
        self.state.ears_loaded.store(true, Ordering::Release);
        let fallback = requested_gpu && self.state.ears_fallback_cpu.load(Ordering::Acquire);
        let actual = if fallback { plan.cpu_fallback() } else { *plan };
        self.placements = Placements {
            wake: actual.wake,
            vad: actual.vad,
            stt: actual.stt,
            eot: actual.eot,
            ..Placements::default()
        };
        Ok(self.placements)
    }

    fn unload(&mut self) {
        self.loaded = false;
        self.listening = false;
        self.ptt = false;
        self.placements = Placements::default();
        self.state.ears_unloads.fetch_add(1, Ordering::AcqRel);
        self.state.ears_loaded.store(false, Ordering::Release);
    }

    fn set_listening(&mut self, on: bool) -> Result<Placements, String> {
        self.listening = on;
        self.state.ears_listening.store(on, Ordering::Release);
        Ok(self.placements)
    }

    fn toggle_listening(&mut self) -> Result<Placements, String> {
        self.set_listening(!self.listening)
    }

    fn push_to_talk(&mut self, down: bool) -> Result<Placements, String> {
        self.ptt = down;
        self.state.ears_ptt.store(down, Ordering::Release);
        Ok(self.placements)
    }

    fn is_listening(&self) -> bool {
        self.listening || self.ptt
    }

    fn feed(
        &mut self,
        samples: &[f32],
        t_ns: u64,
        emit: &mut dyn FnMut(EarsEvent),
    ) -> Result<(), String> {
        self.state.ears_feeds.fetch_add(1, Ordering::AcqRel);
        if !self.loaded {
            return Ok(());
        }
        if samples[0] == -2.0 {
            emit(EarsEvent::EotProb { prob: 0.75, t_ns });
            return Ok(());
        }
        if samples[0] == -3.0 {
            emit(EarsEvent::Levels {
                levels: [0.1, 0.2, 0.3, 0.4, 0.5],
                t_ns,
            });
            return Ok(());
        }
        if !self.is_listening() {
            self.listening = true;
            self.state.ears_listening.store(true, Ordering::Release);
            emit(EarsEvent::Wake { score: 0.9, t_ns });
        } else {
            emit(EarsEvent::Partial {
                text: "hello".to_string(),
                predicted: false,
                confidence: 0.8,
                t_ns,
            });
            emit(EarsEvent::Final {
                text: "hello world".to_string(),
                t_ns,
            });
        }
        Ok(())
    }
}

struct FakeEyes {
    state: Arc<FakeState>,
}

impl EyesBackend for FakeEyes {
    fn load(&mut self, plan: &Placements) -> Result<Placements, String> {
        if (plan.ocr == Placement::Gpu
            || plan.embed == Placement::Gpu
            || plan.detector == Placement::Gpu)
            && self.state.eyes_fail_gpu.load(Ordering::Acquire)
        {
            self.state.gpu_fail_attempts.fetch_add(1, Ordering::AcqRel);
            return Err("CUDA out of memory".to_string());
        }
        self.state.eyes_loads.fetch_add(1, Ordering::AcqRel);
        self.state.eyes_loaded.store(true, Ordering::Release);
        Ok(Placements {
            ocr: plan.ocr,
            embed: plan.embed,
            detector: plan.detector,
            ..Placements::default()
        })
    }

    fn unload(&mut self) {
        self.state.eyes_loaded.store(false, Ordering::Release);
    }

    fn ocr(
        &mut self,
        window: u64,
        frame: Arc<Rgba>,
        tiles: &[Rect],
    ) -> Result<Vec<Detected>, String> {
        self.state.eyes_ocr.fetch_add(1, Ordering::AcqRel);
        self.state.eyes_tiles.lock().unwrap().push(tiles.to_vec());
        self.state
            .eyes_frames
            .lock()
            .unwrap()
            .push((frame.width, frame.height, frame.data.clone()));
        if frame.width == 0 || frame.height == 0 {
            return Err("empty frame".to_string());
        }
        if frame.width == 8 {
            return Ok(vec![Detected {
                rect: Rect::new(0, 0, 4, 4),
                kind: ElementKind::Icon,
                score: 0.7,
                text: None,
                icon_label: Some("trash".to_string()),
            }]);
        }
        Ok(vec![Detected {
            rect: Rect::new(1, 2, 3, 4),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some(format!("w{window}")),
            icon_label: None,
        }])
    }

    fn embed(
        &mut self,
        _frame: Option<&Rgba>,
        rects: &[Rect],
        texts: &[String],
    ) -> Result<EmbedVectors, String> {
        self.state.eyes_embed.fetch_add(1, Ordering::AcqRel);
        Ok(EmbedVectors {
            images: rects.iter().map(|_| vec![1.0, 2.0]).collect(),
            texts: texts.iter().map(|_| vec![3.0, 4.0]).collect(),
        })
    }
}

struct FakeOmni {
    state: Arc<FakeState>,
    loaded: bool,
    sink: Option<lupa_engine::OmniSink>,
}

impl OmniBackend for FakeOmni {
    fn load(&mut self, plan: &Placements) -> Result<Placements, String> {
        if plan.omni.is_gpu() && self.state.omni_fail_gpu.load(Ordering::Acquire) {
            self.state.gpu_fail_attempts.fetch_add(1, Ordering::AcqRel);
            return Err("CUDA out of memory".to_string());
        }
        self.loaded = true;
        self.state.omni_loads.fetch_add(1, Ordering::AcqRel);
        self.state.omni_loaded.store(true, Ordering::Release);
        Ok(Placements {
            omni: plan.omni,
            ..Placements::default()
        })
    }

    fn unload(&mut self) {
        self.loaded = false;
        self.sink = None;
        self.state.omni_unloads.fetch_add(1, Ordering::AcqRel);
        self.state.omni_loaded.store(false, Ordering::Release);
    }

    fn prefill(&mut self, _group: &[TokenGroupItem]) {
        self.state.omni_prefills.fetch_add(1, Ordering::AcqRel);
    }

    fn decode(&mut self, cancel: &CancelFlag) -> DecodeStatus {
        self.state.omni_decode_calls.fetch_add(1, Ordering::AcqRel);
        if cancel.is_cancelled() {
            self.state.omni_decode_run.store(0, Ordering::Release);
            return DecodeStatus::Done;
        }
        let run = self.state.omni_decode_run.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(sink) = self.sink.as_mut() {
            let token = format!("tok{run} ");
            sink(token.as_bytes());
        }
        if run >= 8 {
            self.state.omni_decode_run.store(0, Ordering::Release);
            DecodeStatus::Done
        } else {
            DecodeStatus::Working
        }
    }

    fn evict(&mut self, _policy: &KvPolicy) {}

    fn push_audio(&mut self, t_ns: u64, samples: &[f32], _rate_hz: u32) -> Result<(), String> {
        self.state
            .omni_audio
            .lock()
            .unwrap()
            .push((t_ns, samples.to_vec()));
        Ok(())
    }

    fn push_image(
        &mut self,
        t_ns: u64,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        self.state
            .omni_images
            .lock()
            .unwrap()
            .push((t_ns, rgba.len(), width, height));
        Ok(())
    }

    fn push_text(&mut self, t_ns: u64, text: &str) -> Result<(), String> {
        self.state
            .omni_texts
            .lock()
            .unwrap()
            .push((t_ns, text.to_string()));
        Ok(())
    }

    fn ask_with(
        &mut self,
        question: &str,
        grammar: Option<&str>,
        _lora_scale: f32,
        _grounding: bool,
    ) -> Result<(String, AskUsage), String> {
        self.state
            .omni_asks
            .lock()
            .unwrap()
            .push(question.to_string());
        self.state
            .omni_ask_grammars
            .lock()
            .unwrap()
            .push(grammar.map(str::to_string));
        Ok((
            format!("answer:{question}"),
            AskUsage {
                input_tokens: 5,
                cached_tokens: 2,
                output_tokens: 3,
            },
        ))
    }

    fn set_token_sink(&mut self, sink: Option<lupa_engine::OmniSink>) {
        self.sink = sink;
    }

    fn take_errors(&mut self) -> Vec<String> {
        Vec::new()
    }
}

struct FakeProvider {
    state: Arc<FakeState>,
}

impl BackendProvider for FakeProvider {
    fn ears(&self) -> Box<dyn EarsBackend> {
        Box::new(FakeEars {
            state: self.state.clone(),
            loaded: false,
            listening: false,
            ptt: false,
            placements: Placements::default(),
        })
    }

    fn eyes(&self) -> Box<dyn EyesBackend> {
        Box::new(FakeEyes {
            state: self.state.clone(),
        })
    }

    fn omni(&self) -> Box<dyn OmniBackend> {
        Box::new(FakeOmni {
            state: self.state.clone(),
            loaded: false,
            sink: None,
        })
    }

    fn omni_vram_estimator(&self) -> Option<OmniVramEstimator> {
        let state = self.state.clone();
        Some(std::sync::Arc::new(move |layers| {
            Ok(state.omni_vram_estimate(layers))
        }))
    }
}

fn temp_socket(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lupa-engine-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("lupa-engine.sock")
}

fn start_engine_mode(
    name: &str,
    idle: Duration,
    ep: Ep,
    budget_mb: u64,
    gpu_free_mb: Option<u64>,
) -> (ServerHandle, Arc<FakeState>, PathBuf) {
    let state = Arc::new(FakeState::default());
    *state.gpu_free_mb.lock().unwrap() = gpu_free_mb;
    let socket = temp_socket(name);
    let config = EngineConfig {
        socket: socket.clone(),
        idle_timeout: idle,
        ep,
        vram_budget_mb: budget_mb,
        gpu_probe: Some(state.clone() as Arc<dyn GpuProbe>),
        placement_overrides: Default::default(),
    };
    let server = EngineServer::bind(
        config,
        Box::new(FakeProvider {
            state: state.clone(),
        }),
    )
    .unwrap();
    let handle = server.spawn();
    let socket = handle.socket_path().to_path_buf();
    (handle, state, socket)
}

fn start_engine(name: &str, idle: Duration) -> (ServerHandle, Arc<FakeState>, PathBuf) {
    start_engine_mode(
        name,
        idle,
        Ep::Cpu,
        lupa_engine::placement::DEFAULT_VRAM_BUDGET_MB,
        None,
    )
}

fn start_engine_gpu(
    name: &str,
    budget_mb: u64,
    gpu_free_mb: Option<u64>,
) -> (ServerHandle, Arc<FakeState>, PathBuf) {
    start_engine_mode(
        name,
        Duration::from_secs(5),
        Ep::Auto,
        budget_mb,
        gpu_free_mb,
    )
}

fn start_engine_with_state(
    name: &str,
    budget_mb: u64,
    state: Arc<FakeState>,
) -> (ServerHandle, PathBuf) {
    let socket = temp_socket(name);
    let config = EngineConfig {
        socket: socket.clone(),
        idle_timeout: Duration::from_secs(5),
        ep: Ep::Auto,
        vram_budget_mb: budget_mb,
        gpu_probe: Some(state.clone() as Arc<dyn GpuProbe>),
        placement_overrides: Default::default(),
    };
    let server = EngineServer::bind(
        config,
        Box::new(FakeProvider {
            state: state.clone(),
        }),
    )
    .unwrap();
    let handle = server.spawn();
    let socket = handle.socket_path().to_path_buf();
    (handle, socket)
}

fn cpu_residency(ears: bool, eyes: bool, omni: bool) -> Residency {
    Residency {
        ears,
        eyes,
        omni,
        placements: Placements {
            wake: if ears { Placement::Cpu } else { Placement::Off },
            vad: if ears { Placement::Cpu } else { Placement::Off },
            stt: if ears { Placement::Cpu } else { Placement::Off },
            eot: if ears { Placement::Cpu } else { Placement::Off },
            ocr: if eyes { Placement::Cpu } else { Placement::Off },
            embed: if eyes { Placement::Cpu } else { Placement::Off },
            detector: if eyes { Placement::Cpu } else { Placement::Off },
            omni: if omni { Placement::Cpu } else { Placement::Off },
        },
    }
}

fn wait_until(label: &str, timeout: Duration, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {label}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn next_event(events: &lupa_engine::Events, label: &str) -> EngineEvent {
    events
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_else(|| panic!("timed out waiting for event {label}"))
}

fn connect_retry(socket: &PathBuf) -> EngineClient {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match EngineClient::connect_to(socket) {
            Ok(client) => return client,
            Err(error) => {
                assert!(Instant::now() < deadline, "connect failed: {error}");
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

#[test]
fn warm_unload_residency_transitions() {
    let (server, state, socket) = start_engine("warm_unload", Duration::from_secs(5));
    let client = EngineClient::connect_to(&socket).unwrap();
    assert_eq!(client.status().unwrap().residency, Residency::default());
    let residency = client.warm_with(true, true, true).unwrap();
    assert_eq!(residency, cpu_residency(true, true, true));
    assert_eq!(state.ears_loads.load(Ordering::Acquire), 1);
    assert_eq!(state.eyes_loads.load(Ordering::Acquire), 1);
    assert_eq!(state.omni_loads.load(Ordering::Acquire), 1);
    assert!(state.ears_loaded.load(Ordering::Acquire));
    assert!(state.eyes_loaded.load(Ordering::Acquire));
    assert!(state.omni_loaded.load(Ordering::Acquire));

    let residency = client.warm_with(true, true, true).unwrap();
    assert!(residency.ears && residency.eyes && residency.omni);
    assert_eq!(state.ears_loads.load(Ordering::Acquire), 1);
    assert_eq!(state.eyes_loads.load(Ordering::Acquire), 1);
    assert_eq!(state.omni_loads.load(Ordering::Acquire), 1);

    let residency = client.unload().unwrap();
    assert_eq!(residency, Residency::default());
    assert!(!state.ears_loaded.load(Ordering::Acquire));
    assert!(!state.eyes_loaded.load(Ordering::Acquire));
    assert!(!state.omni_loaded.load(Ordering::Acquire));
    assert!(state.ears_unloads.load(Ordering::Acquire) >= 1);
    assert!(state.omni_unloads.load(Ordering::Acquire) >= 1);

    let residency = client.warm(true, false).unwrap();
    assert!(residency.ears && !residency.eyes && !residency.omni);
    assert_eq!(state.ears_loads.load(Ordering::Acquire), 2);
    client.unload().unwrap();
    drop(client);
    server.stop();
}

#[test]
fn idle_unloads_models_and_pins_ears_while_listening() {
    let (server, state, socket) = start_engine("idle", Duration::from_millis(80));
    let client = connect_retry(&socket);
    client.warm_with(true, true, true).unwrap();
    client.listen(Listen::On).unwrap();
    wait_until("eyes and omni idle unload", Duration::from_secs(2), || {
        let residency = client.status().unwrap().residency;
        !residency.eyes && !residency.omni
    });
    let status = client.status().unwrap();
    assert!(status.residency.ears);
    assert!(status.listening);
    assert!(state.ears_loaded.load(Ordering::Acquire));
    assert!(!state.eyes_loaded.load(Ordering::Acquire));
    assert!(!state.omni_loaded.load(Ordering::Acquire));

    client.listen(Listen::Off).unwrap();
    wait_until("ears idle unload", Duration::from_secs(2), || {
        !client.status().unwrap().residency.ears
    });
    assert!(!state.ears_loaded.load(Ordering::Acquire));
    assert!(!client.status().unwrap().listening);
    drop(client);
    server.stop();
}

#[test]
fn events_flow_audio_screen_pool() {
    let (server, state, socket) = start_engine("events", Duration::from_secs(5));
    let client = connect_retry(&socket);
    client.warm(true, true).unwrap();
    let events = client.events();

    client.push_audio(0, &[0.1; 640]).unwrap();
    match next_event(&events, "wake") {
        EngineEvent::Wake { score, .. } => assert!((score - 0.9).abs() < 1e-6),
        other => panic!("expected Wake, got {other:?}"),
    }
    client.push_audio(40_000_000, &[0.1; 640]).unwrap();
    match next_event(&events, "partial") {
        EngineEvent::Partial {
            text,
            predicted,
            confidence,
            ..
        } => {
            assert_eq!(text, "hello");
            assert!(!predicted);
            assert!((confidence - 0.8).abs() < 1e-6);
        }
        other => panic!("expected Partial, got {other:?}"),
    }
    match next_event(&events, "final") {
        EngineEvent::Final { text, .. } => assert_eq!(text, "hello world"),
        other => panic!("expected Final, got {other:?}"),
    }
    client.push_audio(80_000_000, &[-2.0; 640]).unwrap();
    match next_event(&events, "eot") {
        EngineEvent::EotProb { prob, .. } => assert!((prob - 0.75).abs() < 1e-6),
        other => panic!("expected EotProb, got {other:?}"),
    }
    client.push_audio(120_000_000, &[-3.0; 640]).unwrap();
    match next_event(&events, "levels") {
        EngineEvent::Levels { levels, t_ns } => {
            assert_eq!(levels, [0.1, 0.2, 0.3, 0.4, 0.5]);
            assert_eq!(t_ns, 120_000_000);
        }
        other => panic!("expected Levels, got {other:?}"),
    }

    let frame = Rgba::filled(4, 4, [255, 0, 0, 255]);
    let seq = client.send_frame(7, &frame).unwrap();
    assert!(seq > 0);
    let count = client.ocr(7).unwrap();
    assert_eq!(count, 1);
    match next_event(&events, "detection") {
        EngineEvent::Detections {
            window,
            rect,
            kind,
            score,
            text,
            icon_label,
        } => {
            assert_eq!(window, 7);
            assert_eq!(rect, [1, 2, 3, 4]);
            assert_eq!(kind, ElementKind::Button);
            assert!((score - 0.9).abs() < 1e-6);
            assert_eq!(text.as_deref(), Some("w7"));
            assert_eq!(icon_label, None);
        }
        other => panic!("expected Detections, got {other:?}"),
    }
    let vectors = client
        .embed(7, &[Rect::new(0, 0, 2, 2)], &["save".to_string()])
        .unwrap();
    assert_eq!(vectors.images, vec![vec![1.0, 2.0]]);
    assert_eq!(vectors.texts, vec![vec![3.0, 4.0]]);
    assert_eq!(state.eyes_ocr.load(Ordering::Acquire), 1);
    assert_eq!(state.eyes_embed.load(Ordering::Acquire), 1);
    drop(client);
    server.stop();
}

#[test]
fn partial_frame_batch_updates_persistent_frame() {
    let (server, state, socket) = start_engine("partial", Duration::from_secs(5));
    let client = connect_retry(&socket);
    client.warm(true, true).unwrap();
    let events = client.events();

    let first = Rgba::filled(4, 4, [255, 0, 0, 255]);
    client.send_frame(7, &first).unwrap();
    assert_eq!(client.ocr_rects(7, &[Rect::new(0, 0, 4, 4)]).unwrap(), 1);
    next_event(&events, "detection");

    let second = Rgba::filled(4, 4, [0, 255, 0, 255]);
    client
        .send_frame_rects(7, &second, &[Rect::new(1, 1, 2, 2)])
        .unwrap();
    assert_eq!(client.ocr_rects(7, &[Rect::new(1, 1, 2, 2)]).unwrap(), 1);
    next_event(&events, "detection");

    let tiles = state.eyes_tiles.lock().unwrap();
    assert_eq!(tiles.len(), 2);
    assert_eq!(tiles[1], vec![Rect::new(1, 1, 2, 2)]);
    let frames = state.eyes_frames.lock().unwrap();
    let (width, height, data) = &frames[1];
    assert_eq!((*width, *height), (4, 4));
    let pixel = |x: usize, y: usize| {
        let offset = (y * 4 + x) * 4;
        [data[offset], data[offset + 1], data[offset + 2], data[offset + 3]]
    };
    assert_eq!(pixel(0, 0), [255, 0, 0, 255]);
    assert_eq!(pixel(1, 1), [0, 255, 0, 255]);
    assert_eq!(pixel(3, 3), [255, 0, 0, 255]);
    drop(tiles);
    drop(frames);
    drop(client);
    server.stop();
}

#[test]
fn icon_label_roundtrips_through_engine() {
    let (server, _state, socket) = start_engine("icon-label", Duration::from_secs(5));
    let client = connect_retry(&socket);
    client.warm(true, true).unwrap();
    let events = client.events();
    let frame = Rgba::filled(8, 8, [0, 0, 0, 255]);
    client.send_frame(9, &frame).unwrap();
    assert_eq!(client.ocr(9).unwrap(), 1);
    match next_event(&events, "icon detection") {
        EngineEvent::Detections {
            window,
            kind,
            text,
            icon_label,
            ..
        } => {
            assert_eq!(window, 9);
            assert_eq!(kind, ElementKind::Icon);
            assert_eq!(text, None);
            assert_eq!(icon_label.as_deref(), Some("trash"));
        }
        other => panic!("expected Detections, got {other:?}"),
    }
    drop(client);
    server.stop();
}

#[test]
fn ptt_and_toggle_control_listening() {
    let (server, state, socket) = start_engine("listen", Duration::from_secs(5));
    let client = connect_retry(&socket);
    client.listen(Listen::Toggle).unwrap();
    let status = client.status().unwrap();
    assert!(status.residency.ears);
    assert!(status.listening);
    assert!(state.ears_loaded.load(Ordering::Acquire));
    client.listen(Listen::Off).unwrap();
    assert!(!client.status().unwrap().listening);
    client.listen(Listen::Ptt(true)).unwrap();
    assert!(client.status().unwrap().listening);
    assert!(state.ears_ptt.load(Ordering::Acquire));
    client.listen(Listen::Ptt(false)).unwrap();
    let status = client.status().unwrap();
    assert!(!status.listening);
    assert!(!state.ears_ptt.load(Ordering::Acquire));
    drop(client);
    server.stop();
}

#[test]
fn reconnect_gets_fresh_session() {
    let (server, state, socket) = start_engine("reconnect", Duration::from_secs(5));
    let first = connect_retry(&socket);
    first.warm(true, false).unwrap();
    assert!(state.ears_loaded.load(Ordering::Acquire));
    assert_eq!(state.ears_loads.load(Ordering::Acquire), 1);
    drop(first);
    let second = connect_retry(&socket);
    assert_eq!(second.status().unwrap().residency, Residency::default());
    wait_until("previous session unloaded", Duration::from_secs(2), || {
        !state.ears_loaded.load(Ordering::Acquire)
    });
    let residency = second.warm(true, false).unwrap();
    assert!(residency.ears);
    assert_eq!(state.ears_loads.load(Ordering::Acquire), 2);
    drop(second);
    server.stop();
}

fn collect_event(
    events: &lupa_engine::Events,
    label: &str,
    mut predicate: impl FnMut(&EngineEvent) -> bool,
) -> EngineEvent {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(event) = events.recv_timeout(Duration::from_millis(100))
            && predicate(&event)
        {
            return event;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {label}");
    }
}

#[test]
fn omni_roundtrip_text_image_audio_ask_decode_and_cut() {
    let (server, state, socket) = start_engine("omni", Duration::from_secs(5));
    let client = connect_retry(&socket);
    let events = client.events();
    assert!(client.omni_text(1, "not loaded").is_err());
    assert!(client.omni_ask(1, "not loaded").is_err());
    assert!(client.omni_decode("reflex").is_err());

    let residency = client.warm_omni(true).unwrap();
    assert_eq!(residency, cpu_residency(false, false, true));
    assert_eq!(state.omni_loads.load(Ordering::Acquire), 1);
    assert!(client.status().unwrap().residency.omni);

    client.omni_text(123, "hello text").unwrap();
    let frame = Rgba::filled(2, 3, [10, 20, 30, 255]);
    client.send_omni_frame(2_200_000_000, &frame).unwrap();
    wait_until("omni image and text", Duration::from_secs(2), || {
        !state.omni_texts.lock().unwrap().is_empty()
            && !state.omni_images.lock().unwrap().is_empty()
    });
    {
        let texts = state.omni_texts.lock().unwrap();
        assert_eq!(texts[0], (123, "hello text".to_string()));
        let images = state.omni_images.lock().unwrap();
        assert_eq!(images[0], (2_200_000_000, 24, 2, 3));
    }

    client
        .push_audio(1_000_000_000, &vec![0.25f32; 16000])
        .unwrap();
    client
        .push_audio(2_000_000_000, &vec![0.5f32; 640])
        .unwrap();
    wait_until("omni audio group prefill", Duration::from_secs(2), || {
        state
            .omni_audio
            .lock()
            .unwrap()
            .iter()
            .any(|(_, pcm)| pcm.len() == 16000)
            && state.omni_prefills.load(Ordering::Acquire) >= 1
    });
    {
        let audio = state.omni_audio.lock().unwrap();
        let (t_ns, pcm) = audio.iter().find(|(_, pcm)| pcm.len() == 16000).unwrap();
        assert_eq!(*t_ns, 1_000_000_000);
        assert!(pcm.iter().all(|&sample| (sample - 0.25).abs() < 1e-6));
    }

    client.omni_ask(42, "what is up?").unwrap();
    let answer = collect_event(&events, "omni answer", |event| {
        matches!(event, EngineEvent::OmniAnswer { id: 42, .. })
    });
    match answer {
        EngineEvent::OmniAnswer { id, text, usage } => {
            assert_eq!(id, 42);
            assert_eq!(text, "answer:what is up?");
            assert_eq!(
                usage,
                lupa_engine::OmniUsage {
                    input_tokens: 5,
                    cached_tokens: 2,
                    output_tokens: 3,
                }
            );
        }
        other => panic!("expected OmniAnswer, got {other:?}"),
    }

    let grammar = r#"root ::= "done""#;
    client
        .omni_ask_with(43, "grammar ask", Some(grammar), 1.0, true)
        .unwrap();
    let answer = collect_event(&events, "omni grammar answer", |event| {
        matches!(event, EngineEvent::OmniAnswer { id: 43, .. })
    });
    match answer {
        EngineEvent::OmniAnswer { id, text, .. } => {
            assert_eq!(id, 43);
            assert_eq!(text, "answer:grammar ask");
        }
        other => panic!("expected OmniAnswer, got {other:?}"),
    }
    assert_eq!(
        state.omni_ask_grammars.lock().unwrap().as_slice(),
        &[None, Some(grammar.to_string())]
    );

    client.omni_decode("reflex").unwrap();
    let mut tokens = String::new();
    let done = collect_event(&events, "omni decode done", |event| {
        if let EngineEvent::OmniToken { text } = event {
            tokens.push_str(text);
            false
        } else {
            matches!(event, EngineEvent::OmniDone { .. })
        }
    });
    assert_eq!(done, EngineEvent::OmniDone { cancelled: false });
    assert!(tokens.contains("tok1"), "tokens: {tokens:?}");

    client.omni_decode("voice_request").unwrap();
    let first_token = collect_event(&events, "first cut token", |event| {
        matches!(event, EngineEvent::OmniToken { .. })
    });
    assert!(matches!(first_token, EngineEvent::OmniToken { .. }));
    client.omni_cancel().unwrap();
    let cut_done = collect_event(&events, "omni cancel done", |event| {
        matches!(event, EngineEvent::OmniDone { cancelled: true })
    });
    assert_eq!(cut_done, EngineEvent::OmniDone { cancelled: true });
    let deadline = Instant::now() + Duration::from_millis(120);
    while Instant::now() < deadline {
        if let Some(event) = events.recv_timeout(Duration::from_millis(20))
            && matches!(event, EngineEvent::OmniToken { .. })
        {
            panic!("token emitted after cancel: {event:?}");
        }
    }
    assert!(client.omni_decode("bogus").is_err());

    let residency = client.unload().unwrap();
    assert_eq!(residency, Residency::default());
    assert!(!state.omni_loaded.load(Ordering::Acquire));
    assert!(state.omni_unloads.load(Ordering::Acquire) >= 1);
    drop(client);
    server.stop();
}

#[test]
fn gpu_budget_admission_prioritizes_reflex_and_demotes_omni() {
    let budget = Model::Omni.vram_mb() + 100;
    let (server, state, socket) = start_engine_gpu("budget", budget, Some(8192));
    let client = connect_retry(&socket);
    let residency = client.warm_omni(true).unwrap();
    assert!(residency.omni);
    assert_eq!(residency.placements.omni, Placement::Gpu);
    let status = client.status().unwrap();
    assert_eq!(status.vram.budget_mb, budget);
    assert_eq!(status.vram.used_mb, Model::Omni.vram_mb());
    assert_eq!(status.vram.free_mb, budget - Model::Omni.vram_mb());
    assert_eq!(status.vram.available_mb, budget - Model::Omni.vram_mb());

    let residency = client.warm(true, false).unwrap();
    assert!(residency.ears);
    assert!(!residency.omni);
    assert_eq!(residency.placements.wake, Placement::Cpu);
    assert_eq!(residency.placements.vad, Placement::Cpu);
    assert_eq!(residency.placements.stt, Placement::Gpu);
    assert_eq!(residency.placements.eot, Placement::Gpu);
    assert_eq!(residency.placements.omni, Placement::Off);
    assert!(!state.omni_loaded.load(Ordering::Acquire));
    assert!(state.omni_unloads.load(Ordering::Acquire) >= 1);
    let used_reflex = Model::Stt.vram_mb() + Model::Eot.vram_mb();
    assert_eq!(client.status().unwrap().vram.used_mb, used_reflex);

    let residency = client.warm_with(false, true, false).unwrap();
    assert!(residency.eyes);
    assert_eq!(residency.placements.ocr, Placement::Gpu);
    assert_eq!(residency.placements.embed, Placement::Gpu);
    assert_eq!(residency.placements.detector, Placement::Gpu);
    let used_eyes =
        used_reflex + Model::Ocr.vram_mb() + Model::Embed.vram_mb() + Model::Detector.vram_mb();
    assert_eq!(client.status().unwrap().vram.used_mb, used_eyes);

    let residency = client.warm_omni(true).unwrap();
    assert!(residency.omni);
    assert_eq!(residency.placements.omni, Placement::Cpu);
    assert_eq!(client.status().unwrap().vram.used_mb, used_eyes);
    drop(client);
    server.stop();
}

#[test]
fn omni_partial_selection_uses_estimate_budget_and_device_free() {
    let state = Arc::new(FakeState::default());
    *state.gpu_free_mb.lock().unwrap() = Some(8192);
    state.set_omni_vram(1, None, |layers| 800 + u64::try_from(layers).unwrap() * 2);
    let (server, socket) = start_engine_with_state("partial-budget", 1200, state.clone());
    let client = connect_retry(&socket);
    let residency = client.warm_omni(true).unwrap();
    assert!(residency.omni);
    assert_eq!(residency.placements.omni, Placement::Partial(200));
    let status = client.status().unwrap();
    assert_eq!(status.vram.used_mb, 1200);
    assert_eq!(status.vram.free_mb, 0);
    drop(client);
    server.stop();

    let state = Arc::new(FakeState::default());
    *state.gpu_free_mb.lock().unwrap() = Some(8192);
    state.set_omni_vram(1, Some(1000), |layers| {
        800 + u64::try_from(layers).unwrap() * 2
    });
    let (server, socket) = start_engine_with_state("partial-free", 5632, state);
    let client = connect_retry(&socket);
    let residency = client.warm_omni(true).unwrap();
    assert_eq!(residency.placements.omni, Placement::Partial(100));
    assert_eq!(client.status().unwrap().vram.used_mb, 1000);
    drop(client);
    server.stop();
}

#[test]
fn config_override_sets_per_model_device() {
    let state = Arc::new(FakeState::default());
    *state.gpu_free_mb.lock().unwrap() = Some(8192);
    let socket = temp_socket("override");
    let mut overrides = lupa_engine::PlacementOverrides::new();
    overrides.insert(Model::Wake, Placement::Gpu);
    overrides.insert(Model::Stt, Placement::Cpu);
    let config = EngineConfig {
        socket: socket.clone(),
        idle_timeout: Duration::from_secs(5),
        ep: Ep::Auto,
        vram_budget_mb: 5632,
        gpu_probe: Some(state.clone() as Arc<dyn GpuProbe>),
        placement_overrides: overrides,
    };
    let server = EngineServer::bind(
        config,
        Box::new(FakeProvider {
            state: state.clone(),
        }),
    )
    .unwrap();
    let handle = server.spawn();
    let client = connect_retry(&handle.socket_path().to_path_buf());
    let residency = client.warm(true, false).unwrap();
    assert_eq!(residency.placements.wake, Placement::Gpu);
    assert_eq!(residency.placements.vad, Placement::Cpu);
    assert_eq!(residency.placements.stt, Placement::Cpu);
    assert_eq!(residency.placements.eot, Placement::Gpu);
    assert_eq!(
        client.status().unwrap().vram.used_mb,
        Model::Wake.vram_mb() + Model::Eot.vram_mb()
    );
    drop(client);
    handle.stop();
}

#[test]
fn preferred_cpu_wake_and_vad_never_take_vram_and_ears_fallback_reports_cpu() {
    let (server, state, socket) = start_engine_gpu("preferred", 5632, Some(8192));
    let client = connect_retry(&socket);
    let residency = client.warm_with(true, true, true).unwrap();
    assert_eq!(residency.placements.wake, Placement::Cpu);
    assert_eq!(residency.placements.vad, Placement::Cpu);
    assert_eq!(residency.placements.stt, Placement::Gpu);
    assert_eq!(residency.placements.eot, Placement::Gpu);
    assert_eq!(residency.placements.ocr, Placement::Gpu);
    assert_eq!(residency.placements.embed, Placement::Gpu);
    assert_eq!(residency.placements.detector, Placement::Gpu);
    assert_eq!(residency.placements.omni, Placement::Gpu);
    {
        let plans = state.ears_plans.lock().unwrap();
        let plan = plans.last().expect("ears plan");
        assert_eq!(plan.wake, Placement::Cpu);
        assert_eq!(plan.vad, Placement::Cpu);
        assert_eq!(plan.stt, Placement::Gpu);
        assert_eq!(plan.eot, Placement::Gpu);
    }
    let used_gpu = Model::Stt.vram_mb()
        + Model::Eot.vram_mb()
        + Model::Ocr.vram_mb()
        + Model::Embed.vram_mb()
        + Model::Detector.vram_mb()
        + Model::Omni.vram_mb();
    assert_eq!(client.status().unwrap().vram.used_mb, used_gpu);

    client.unload().unwrap();
    state.ears_fallback_cpu.store(true, Ordering::Release);
    let residency = client.warm_with(true, false, false).unwrap();
    assert_eq!(residency.placements.wake, Placement::Cpu);
    assert_eq!(residency.placements.vad, Placement::Cpu);
    assert_eq!(residency.placements.stt, Placement::Cpu);
    assert_eq!(residency.placements.eot, Placement::Cpu);
    assert_eq!(client.status().unwrap().vram.used_mb, 0);
    drop(client);
    server.stop();
}

#[test]
fn gpu_load_oom_retries_cpu_for_every_backend() {
    let (server, state, socket) = start_engine_gpu("oom", 5632, Some(8192));
    state.ears_fail_gpu.store(true, Ordering::Release);
    state.eyes_fail_gpu.store(true, Ordering::Release);
    state.omni_fail_gpu.store(true, Ordering::Release);
    let client = connect_retry(&socket);
    let residency = client.warm_with(true, true, true).unwrap();
    assert!(residency.ears && residency.eyes && residency.omni);
    assert_eq!(
        residency.placements,
        Placements {
            wake: Placement::Cpu,
            vad: Placement::Cpu,
            stt: Placement::Cpu,
            eot: Placement::Cpu,
            ocr: Placement::Cpu,
            embed: Placement::Cpu,
            detector: Placement::Cpu,
            omni: Placement::Cpu,
        }
    );
    assert_eq!(state.gpu_fail_attempts.load(Ordering::Acquire), 3);
    let status = client.status().unwrap();
    assert_eq!(status.vram.used_mb, 0);
    assert_eq!(status.vram.free_mb, 5632);
    assert_eq!(status.vram.available_mb, 5632);
    drop(client);
    server.stop();
}

#[test]
fn game_holding_vram_forces_cpu_and_reports_available() {
    let (server, state, socket) = start_engine_gpu("game", 5632, Some(64));
    let client = connect_retry(&socket);
    let residency = client.warm_with(true, true, true).unwrap();
    assert!(residency.ears && residency.eyes && residency.omni);
    assert_eq!(
        residency.placements,
        Placements {
            wake: Placement::Cpu,
            vad: Placement::Cpu,
            stt: Placement::Cpu,
            eot: Placement::Cpu,
            ocr: Placement::Cpu,
            embed: Placement::Cpu,
            detector: Placement::Cpu,
            omni: Placement::Cpu,
        }
    );
    let status = client.status().unwrap();
    assert_eq!(status.vram.budget_mb, 5632);
    assert_eq!(status.vram.used_mb, 0);
    assert_eq!(status.vram.free_mb, 5632);
    assert_eq!(status.vram.available_mb, 64);
    assert_eq!(status.vram.device_free_mb, Some(64));
    assert_eq!(state.gpu_fail_attempts.load(Ordering::Acquire), 0);

    client.unload().unwrap();
    *state.gpu_free_mb.lock().unwrap() = Some(8192);
    let residency = client.warm_omni(true).unwrap();
    assert_eq!(residency.placements.omni, Placement::Gpu);
    assert_eq!(
        client.status().unwrap().vram.available_mb,
        5632 - Model::Omni.vram_mb()
    );
    drop(client);
    server.stop();
}
