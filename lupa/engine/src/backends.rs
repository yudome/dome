use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use lupa_ears::EarsConfig;
use lupa_eyes::{
    Detected, DfineDetector, ElementKind, EmbedModel, EmbedPaths, Embedder, Ep, Ocr, Pipeline, Rect,
    Rgba,
};
use lupa_stream::{CancelFlag, DecodeStatus, KvPolicy, OmniModel, TokenGroupItem};

use crate::placement::{
    OMNI_FULL_LAYERS, OMNI_PARTIAL_MIN_LAYERS, OmniVramEstimator, largest_fitting_omni_layers,
    omni_config_estimator,
};
use crate::protocol::{EmbedVectors, Placement, Placements};

pub type OmniSink = Box<dyn FnMut(&[u8]) + Send>;

#[derive(Clone, Debug, PartialEq)]
pub enum EarsEvent {
    Partial {
        text: String,
        predicted: bool,
        confidence: f32,
        t_ns: u64,
    },
    Final {
        text: String,
        t_ns: u64,
    },
    Wake {
        score: f32,
        t_ns: u64,
    },
    EotProb {
        prob: f32,
        t_ns: u64,
    },
    Levels {
        levels: [f32; 5],
        t_ns: u64,
    },
}

pub trait EarsBackend {
    fn load(&mut self, plan: &Placements) -> Result<Placements, String>;
    fn unload(&mut self);
    fn set_listening(&mut self, on: bool) -> Result<Placements, String>;
    fn toggle_listening(&mut self) -> Result<Placements, String>;
    fn push_to_talk(&mut self, down: bool) -> Result<Placements, String>;
    fn is_listening(&self) -> bool;
    fn feed(
        &mut self,
        samples: &[f32],
        t_ns: u64,
        emit: &mut dyn FnMut(EarsEvent),
    ) -> Result<(), String>;
}

pub trait EyesBackend {
    fn load(&mut self, plan: &Placements) -> Result<Placements, String>;
    fn unload(&mut self);
    fn ocr(&mut self, window: u64, frame: Arc<Rgba>, tiles: &[Rect])
    -> Result<Vec<Detected>, String>;
    fn embed(
        &mut self,
        frame: Option<&Rgba>,
        rects: &[Rect],
        texts: &[String],
    ) -> Result<EmbedVectors, String>;
}

pub trait OmniBackend {
    fn load(&mut self, plan: &Placements) -> Result<Placements, String>;
    fn unload(&mut self);
    fn prefill(&mut self, group: &[TokenGroupItem]);
    fn decode(&mut self, cancel: &CancelFlag) -> DecodeStatus;
    fn evict(&mut self, policy: &KvPolicy);
    fn push_audio(&mut self, t_ns: u64, samples: &[f32], rate_hz: u32) -> Result<(), String>;
    fn push_image(&mut self, t_ns: u64, rgba: &[u8], width: u32, height: u32)
    -> Result<(), String>;
    fn push_text(&mut self, t_ns: u64, text: &str) -> Result<(), String>;
    fn ask_with(
        &mut self,
        question: &str,
        grammar: Option<&str>,
        lora_scale: f32,
        grounding: bool,
    ) -> Result<(String, lupa_omni::AskUsage), String>;
    fn set_token_sink(&mut self, sink: Option<OmniSink>);
    fn take_errors(&mut self) -> Vec<String>;
}

pub trait BackendProvider: Send + Sync {
    fn ears(&self) -> Box<dyn EarsBackend>;
    fn eyes(&self) -> Box<dyn EyesBackend>;
    fn omni(&self) -> Box<dyn OmniBackend>;
    fn omni_vram_estimator(&self) -> Option<OmniVramEstimator> {
        None
    }
}

fn map_ears_event(event: lupa_ears::Event) -> EarsEvent {
    match event {
        lupa_ears::Event::Partial {
            text,
            t_ns,
            predicted,
            confidence,
        } => EarsEvent::Partial {
            text,
            t_ns,
            predicted,
            confidence,
        },
        lupa_ears::Event::Final { text, t_ns } => EarsEvent::Final { text, t_ns },
        lupa_ears::Event::Wake { score, t_ns } => EarsEvent::Wake { score, t_ns },
        lupa_ears::Event::EotProb { p, t_ns } => EarsEvent::EotProb { prob: p, t_ns },
        lupa_ears::Event::Levels { levels, t_ns } => EarsEvent::Levels { levels, t_ns },
    }
}

pub struct RealEars {
    config: EarsConfig,
    ears: Option<lupa_ears::Ears>,
    pending: Arc<Mutex<Vec<EarsEvent>>>,
    placements: Placements,
}

impl RealEars {
    pub fn new(config: EarsConfig) -> Self {
        Self {
            config,
            ears: None,
            pending: Arc::new(Mutex::new(Vec::new())),
            placements: Placements::default(),
        }
    }

    fn refresh_placements(&mut self) -> Placements {
        let actual = self.ears.as_ref().map(ears_placements).unwrap_or_default();
        self.placements = actual;
        actual
    }
}

fn ears_placements(ears: &lupa_ears::Ears) -> Placements {
    Placements {
        wake: placement_from_ep(ears.wake_ep()),
        vad: placement_from_ep(ears.vad_ep()),
        stt: ears
            .predictive_ep()
            .map(placement_from_ep)
            .unwrap_or(Placement::Off),
        eot: ears
            .eot_ep()
            .map(placement_from_ep)
            .unwrap_or(Placement::Off),
        ..Placements::default()
    }
}

fn ears_ep(placement: Placement) -> Ep {
    if placement == Placement::Gpu {
        Ep::Cuda
    } else {
        Ep::Cpu
    }
}

fn ears_config(config: &EarsConfig, plan: &Placements) -> EarsConfig {
    let mut config = config.clone();
    config.wake_ep = ears_ep(plan.wake);
    config.vad_ep = ears_ep(plan.vad);
    config.predictive_ep = ears_ep(plan.stt);
    config.eot_ep = ears_ep(plan.eot);
    config
}

impl EarsBackend for RealEars {
    fn load(&mut self, plan: &Placements) -> Result<Placements, String> {
        if self.ears.is_some() {
            return Ok(self.placements);
        }
        let config = ears_config(&self.config, plan);
        self.pending.lock().unwrap().clear();
        let pending = self.pending.clone();
        let mut ears = lupa_ears::Ears::new(config, move |event| {
            pending.lock().unwrap().push(map_ears_event(event));
        })
        .map_err(|e| e.to_string())?;
        ears.load_listen_only().map_err(|e| e.to_string())?;
        let actual = ears_placements(&ears);
        self.ears = Some(ears);
        self.placements = actual;
        Ok(actual)
    }

    fn unload(&mut self) {
        self.ears = None;
        self.placements = Placements::default();
        self.pending.lock().unwrap().clear();
        crate::trim_heap();
    }

    fn set_listening(&mut self, on: bool) -> Result<Placements, String> {
        if let Some(ears) = self.ears.as_mut() {
            if on {
                ears.load_full().map_err(|e| e.to_string())?;
            }
            ears.set_listening(on).map_err(|e| e.to_string())?;
            if !ears.is_listening() {
                ears.unload_heavy();
            }
        }
        Ok(self.refresh_placements())
    }

    fn toggle_listening(&mut self) -> Result<Placements, String> {
        let next = self.ears.as_ref().is_some_and(|ears| !ears.is_listening());
        self.set_listening(next)
    }

    fn push_to_talk(&mut self, down: bool) -> Result<Placements, String> {
        if let Some(ears) = self.ears.as_mut() {
            if down {
                ears.load_full().map_err(|e| e.to_string())?;
            }
            ears.push_to_talk(down).map_err(|e| e.to_string())?;
            if !ears.is_listening() {
                ears.unload_heavy();
            }
        }
        Ok(self.refresh_placements())
    }

    fn is_listening(&self) -> bool {
        self.ears.as_ref().is_some_and(|ears| ears.is_listening())
    }

    fn feed(
        &mut self,
        samples: &[f32],
        t_ns: u64,
        emit: &mut dyn FnMut(EarsEvent),
    ) -> Result<(), String> {
        let Some(ears) = self.ears.as_mut() else {
            return Ok(());
        };
        let result = ears.feed(samples, t_ns).map_err(|e| e.to_string());
        let pending: Vec<EarsEvent> = {
            let mut pending = self.pending.lock().unwrap();
            std::mem::take(&mut *pending)
        };
        for event in pending {
            emit(event);
        }
        result
    }
}

fn placement_from_ep(ep: Ep) -> Placement {
    match ep {
        Ep::Cpu => Placement::Cpu,
        Ep::TensorRt | Ep::Cuda => Placement::Gpu,
        Ep::Auto => Placement::Cpu,
    }
}

pub struct RealEyes {
    ep: Ep,
    pipeline: Option<Pipeline>,
    embedder: Option<Embedder>,
    icon_vocab: Vec<Vec<f32>>,
    placements: Placements,
}

impl RealEyes {
    pub fn new(ep: Ep) -> Self {
        Self {
            ep,
            pipeline: None,
            embedder: None,
            icon_vocab: Vec::new(),
            placements: Placements::default(),
        }
    }
}

impl EyesBackend for RealEyes {
    fn load(&mut self, plan: &Placements) -> Result<Placements, String> {
        if self.pipeline.is_some() && self.embedder.is_some() {
            return Ok(self.placements);
        }
        let ep_for = |planned: Placement| {
            if planned == Placement::Gpu && self.ep != Ep::Cpu {
                self.ep
            } else {
                Ep::Cpu
            }
        };
        let mut ocr =
            Ocr::for_model(&Ocr::model_from_env(), ep_for(plan.ocr)).map_err(|e| e.to_string())?;
        ocr.warmup().map_err(|e| e.to_string())?;
        let ocr_placement = placement_from_ep(ocr.ep());
        let det_ep = if plan.detector == Placement::Gpu && self.ep != Ep::Cpu {
            match self.ep {
                Ep::Auto if ocr.ep() != Ep::Cpu => ocr.ep(),
                Ep::Auto => Ep::Cpu,
                other => other,
            }
        } else {
            Ep::Cpu
        };
        let detector = DfineDetector::from_default(det_ep).map_err(|e| e.to_string())?;
        let detector_placement = match &detector {
            Some(det) => placement_from_ep(det.ep()),
            None => Placement::Off,
        };
        let mut pipeline = match detector {
            Some(det) => Pipeline::with_detector(ocr, Box::new(det)),
            None => Pipeline::ocr_only(ocr),
        };
        pipeline.warmup_tile().map_err(|e| e.to_string())?;
        let mut embedder = Embedder::new(
            &EmbedPaths::for_model(EmbedModel::from_env()),
            ep_for(plan.embed),
        )
        .map_err(|e| e.to_string())?;
        embedder.warmup().map_err(|e| e.to_string())?;
        let vocab_words: Vec<&str> = lupa_eyes::ICON_VOCABULARY
            .iter()
            .map(|&(_, word)| word)
            .collect();
        let icon_vocab = embedder.text(&vocab_words).map_err(|e| e.to_string())?;
        let embed_placement = placement_from_ep(embedder.ep());
        self.pipeline = Some(pipeline);
        self.embedder = Some(embedder);
        self.icon_vocab = icon_vocab;
        let actual = Placements {
            ocr: ocr_placement,
            embed: embed_placement,
            detector: detector_placement,
            ..Placements::default()
        };
        self.placements = actual;
        Ok(actual)
    }

    fn unload(&mut self) {
        self.pipeline = None;
        self.embedder = None;
        self.icon_vocab.clear();
        self.placements = Placements::default();
        crate::trim_heap();
    }

    fn ocr(
        &mut self,
        window: u64,
        frame: Arc<Rgba>,
        tiles: &[Rect],
    ) -> Result<Vec<Detected>, String> {
        let trace = engine_trace_path();
        let trace_start = trace.map(|_| Instant::now());
        let mut detected = {
            let pipeline = self
                .pipeline
                .as_mut()
                .ok_or_else(|| "eyes is not loaded".to_string())?;
            pipeline
                .process_tiles_for(window, Arc::clone(&frame), tiles)
                .map_err(|e| e.to_string())?
        };
        let pipeline_ms = trace_start
            .map(|start| start.elapsed().as_secs_f64() * 1e3)
            .unwrap_or(0.0);
        let embed_start = trace.map(|_| Instant::now());
        let mut embed_ms = 0.0;
        let frame_area = u64::from(frame.width) * u64::from(frame.height);
        let has_icons = detected
            .iter()
            .any(|d| d.text.is_none() && d.icon_label.is_none() && icon_geometry(d, frame_area));
        if has_icons
            && !self.icon_vocab.is_empty()
            && let Some(embedder) = self.embedder.as_mut()
        {
            label_icons(embedder, &frame, &self.icon_vocab, &mut detected)?;
        }
        if let Some(start) = embed_start {
            embed_ms = start.elapsed().as_secs_f64() * 1e3;
        }
        if let Some(path) = trace
            && let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path)
        {
            let _ = writeln!(file, "E {pipeline_ms:.6} {embed_ms:.6}");
        }
        Ok(detected)
    }

    fn embed(
        &mut self,
        frame: Option<&Rgba>,
        rects: &[Rect],
        texts: &[String],
    ) -> Result<EmbedVectors, String> {
        let embedder = self
            .embedder
            .as_mut()
            .ok_or_else(|| "eyes is not loaded".to_string())?;
        let images = if rects.is_empty() {
            Vec::new()
        } else {
            let frame = frame.ok_or_else(|| "no frame for window".to_string())?;
            embedder
                .image_frame(frame, rects)
                .map_err(|e| e.to_string())?
        };
        let text_vectors = if texts.is_empty() {
            Vec::new()
        } else {
            embedder.text(texts).map_err(|e| e.to_string())?
        };
        Ok(EmbedVectors {
            images,
            texts: text_vectors,
        })
    }
}

const ICON_MATCH_MIN: f32 = 0.2;

fn engine_trace_path() -> Option<&'static PathBuf> {
    static TRACE: OnceLock<Option<PathBuf>> = OnceLock::new();
    TRACE
        .get_or_init(|| {
            std::env::var_os("LUPA_BENCH_ENGINE_TRACE")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .as_ref()
}

fn label_icons(
    embedder: &mut Embedder,
    frame: &Rgba,
    vocab: &[Vec<f32>],
    detected: &mut [Detected],
) -> Result<(), String> {
    let frame_area = u64::from(frame.width) * u64::from(frame.height);
    let icons: Vec<(usize, Rect)> = detected
        .iter()
        .enumerate()
        .filter_map(|(index, det)| {
            (det.text.is_none()
                && det.icon_label.is_none()
                && icon_geometry(det, frame_area)
                && icon_visual(det, frame))
            .then_some((index, det.rect))
        })
        .collect();
    if icons.is_empty() {
        return Ok(());
    }
    let rects: Vec<Rect> = icons.iter().map(|(_, rect)| *rect).collect();
    let images = embedder
        .image_frame(frame, &rects)
        .map_err(|e| e.to_string())?;
    let choices = best_icon_labels(vocab, &images);
    for ((index, _), choice) in icons.into_iter().zip(choices) {
        if let Some(word_index) = choice
            && let Some(&(_, word)) = lupa_eyes::ICON_VOCABULARY.get(word_index)
        {
            detected[index].icon_label = Some(word.to_string());
        }
    }
    Ok(())
}

fn icon_geometry(det: &Detected, frame_area: u64) -> bool {
    if det.rect.area() <= 0
        || matches!(
            det.kind,
            ElementKind::Text
                | ElementKind::Field
                | ElementKind::Slider
                | ElementKind::Link
        )
    {
        return false;
    }
    let w = det.rect.w;
    let h = det.rect.h;
    let long = w.max(h);
    let short = w.min(h);
    long <= 320
        && short >= 36
        && (short as i64) * 5 >= (long as i64) * 3
        && (det.rect.area() as u64).saturating_mul(100) < frame_area.saturating_mul(20)
}

fn icon_visual(det: &Detected, frame: &Rgba) -> bool {
    let x0 = det.rect.x.clamp(0, frame.width as i32) as usize;
    let y0 = det.rect.y.clamp(0, frame.height as i32) as usize;
    let x1 = det.rect.right().clamp(0, frame.width as i32) as usize;
    let y1 = det.rect.bottom().clamp(0, frame.height as i32) as usize;
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    let width = frame.width as usize;
    let mut min = u32::MAX;
    let mut max = 0u32;
    let mut sum = 0u64;
    let mut sumsq = 0u64;
    let mut count = 0u64;
    let mut edges = 0u64;
    let mut pairs = 0u64;
    for y in (y0..y1).step_by(4) {
        for x in (x0..x1).step_by(4) {
            let offset = (y * width + x) * 4;
            let r = frame.data[offset];
            let g = frame.data[offset + 1];
            let b = frame.data[offset + 2];
            let lum = (u32::from(r) * 77 + u32::from(g) * 150 + u32::from(b) * 29) >> 8;
            min = min.min(lum);
            max = max.max(lum);
            sum += u64::from(lum);
            sumsq += u64::from(lum) * u64::from(lum);
            count += 1;
            if x + 4 < x1 {
                let next = (y * width + x + 4) * 4;
                let diff = (i32::from(r) - i32::from(frame.data[next]))
                    .abs()
                    + (i32::from(g) - i32::from(frame.data[next + 1])).abs()
                    + (i32::from(b) - i32::from(frame.data[next + 2])).abs();
                if diff > 40 {
                    edges += 1;
                }
                pairs += 1;
            }
            if y + 4 < y1 {
                let next = ((y + 4) * width + x) * 4;
                let diff = (i32::from(r) - i32::from(frame.data[next]))
                    .abs()
                    + (i32::from(g) - i32::from(frame.data[next + 1])).abs()
                    + (i32::from(b) - i32::from(frame.data[next + 2])).abs();
                if diff > 40 {
                    edges += 1;
                }
                pairs += 1;
            }
        }
    }
    if count < 4 || max - min < 40 || pairs == 0 {
        return false;
    }
    let mean = sum as f64 / count as f64;
    let variance = (sumsq as f64 / count as f64 - mean * mean).max(0.0);
    variance.sqrt() >= 20.0 && edges * 10 >= pairs
}

fn best_icon_labels(texts: &[Vec<f32>], images: &[Vec<f32>]) -> Vec<Option<usize>> {
    images
        .iter()
        .map(|image| {
            let mut best: Option<(usize, f32)> = None;
            for (word_index, text) in texts.iter().enumerate() {
                let score = lupa_eyes::cosine(text, image);
                if score >= ICON_MATCH_MIN && best.is_none_or(|(_, current)| score > current) {
                    best = Some((word_index, score));
                }
            }
            best.map(|(word_index, _)| word_index)
        })
        .collect()
}

pub struct RealOmni {
    config: lupa_omni::Config,
    model: Option<lupa_omni::LlamaOmni>,
    placements: Placements,
}

impl RealOmni {
    pub fn new(config: lupa_omni::Config) -> Self {
        Self {
            config,
            model: None,
            placements: Placements::default(),
        }
    }
}

fn load_omni_layers(
    base: &lupa_omni::Config,
    mut layers: i32,
) -> Result<(lupa_omni::LlamaOmni, i32), String> {
    let cpu = |base: &lupa_omni::Config| {
        let mut config = base.clone();
        config.n_gpu_layers = 0;
        config.threads = config.threads.clamp(1, 2);
        lupa_omni::LlamaOmni::new(config)
            .map(|model| (model, 0))
            .map_err(|error| error.to_string())
    };
    if layers <= 0 {
        return cpu(base);
    }
    loop {
        let mut config = base.clone();
        config.n_gpu_layers = layers;
        match lupa_omni::LlamaOmni::new(config) {
            Ok(model) => return Ok((model, layers)),
            Err(lupa_omni::OmniError::InsufficientVram(_)) => {
                if layers <= 1 {
                    return cpu(base);
                }
                let found =
                    largest_fitting_omni_layers(layers - 1, u64::MAX, u64::MAX, |candidate| {
                        let mut config = base.clone();
                        config.n_gpu_layers = candidate;
                        lupa_omni::estimate_vram(&config).map_err(|error| error.to_string())
                    });
                let Some((next, _)) = found else {
                    return cpu(base);
                };
                if next < OMNI_PARTIAL_MIN_LAYERS {
                    return cpu(base);
                }
                layers = next;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

fn omni_placement(layers: i32) -> Placement {
    if layers <= 0 {
        Placement::Cpu
    } else if layers >= OMNI_FULL_LAYERS {
        Placement::Gpu
    } else {
        Placement::Partial(layers as u32)
    }
}

impl OmniBackend for RealOmni {
    fn load(&mut self, plan: &Placements) -> Result<Placements, String> {
        if self.model.is_some() {
            return Ok(self.placements);
        }
        let env_layers = std::env::var("LUPA_OMNI_GPU_LAYERS")
            .ok()
            .and_then(|value| value.parse::<i32>().ok());
        let layers = match env_layers {
            Some(layers) => layers,
            None if plan.omni == Placement::Gpu => OMNI_FULL_LAYERS,
            None => plan
                .omni
                .partial_layers()
                .and_then(|layers| i32::try_from(layers).ok())
                .unwrap_or(0)
                .min(OMNI_FULL_LAYERS),
        };
        let (model, layers) = load_omni_layers(&self.config, layers)?;
        self.model = Some(model);
        let actual = Placements {
            omni: omni_placement(layers),
            ..Placements::default()
        };
        self.placements = actual;
        Ok(actual)
    }

    fn unload(&mut self) {
        self.model = None;
        self.placements = Placements::default();
        crate::trim_heap();
    }

    fn prefill(&mut self, group: &[TokenGroupItem]) {
        if let Some(model) = self.model.as_mut() {
            model.prefill(group);
        }
    }

    fn decode(&mut self, cancel: &CancelFlag) -> DecodeStatus {
        self.model
            .as_mut()
            .map_or(DecodeStatus::Done, |model| model.decode(cancel))
    }

    fn evict(&mut self, policy: &KvPolicy) {
        if let Some(model) = self.model.as_mut() {
            model.evict(policy);
        }
    }

    fn push_audio(&mut self, t_ns: u64, samples: &[f32], rate_hz: u32) -> Result<(), String> {
        self.model
            .as_ref()
            .ok_or_else(|| "omni is not loaded".to_string())?
            .push_audio(t_ns, samples, rate_hz)
    }

    fn push_image(
        &mut self,
        t_ns: u64,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        self.model
            .as_ref()
            .ok_or_else(|| "omni is not loaded".to_string())?
            .push_image(t_ns, rgba, width, height)
    }

    fn push_text(&mut self, t_ns: u64, text: &str) -> Result<(), String> {
        self.model
            .as_ref()
            .ok_or_else(|| "omni is not loaded".to_string())?
            .push_text(t_ns, text)
    }

    fn ask_with(
        &mut self,
        question: &str,
        grammar: Option<&str>,
        lora_scale: f32,
        grounding: bool,
    ) -> Result<(String, lupa_omni::AskUsage), String> {
        let result = self
            .model
            .as_ref()
            .ok_or_else(|| "omni is not loaded".to_string())?
            .ask_with_usage(
                question,
                lupa_omni::AskOptions {
                    grammar: grammar.map(str::to_string),
                    max_new: 0,
                    lora_scale,
                    grounding,
                },
            )?;
        Ok((result.text, result.usage))
    }

    fn set_token_sink(&mut self, sink: Option<OmniSink>) {
        if let Some(model) = self.model.as_ref() {
            model.set_token_sink(sink);
        }
    }

    fn take_errors(&mut self) -> Vec<String> {
        self.model
            .as_ref()
            .map(|model| model.take_errors())
            .unwrap_or_default()
    }
}

pub struct RealProvider {
    ears: EarsConfig,
    ep: Ep,
    omni: lupa_omni::Config,
}

impl RealProvider {
    pub fn new(ep: Ep) -> Self {
        let omni = lupa_omni::Config {
            n_gpu_layers: 0,
            ..lupa_omni::Config::default()
        };
        Self {
            ears: EarsConfig::default(),
            ep,
            omni,
        }
    }
}

impl BackendProvider for RealProvider {
    fn ears(&self) -> Box<dyn EarsBackend> {
        Box::new(RealEars::new(self.ears.clone()))
    }

    fn eyes(&self) -> Box<dyn EyesBackend> {
        Box::new(RealEyes::new(self.ep))
    }

    fn omni(&self) -> Box<dyn OmniBackend> {
        Box::new(RealOmni::new(self.omni.clone()))
    }

    fn omni_vram_estimator(&self) -> Option<OmniVramEstimator> {
        Some(omni_config_estimator(self.omni.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ears_config_maps_each_model_to_its_own_ep() {
        let config = EarsConfig::default();
        let mixed = Placements {
            wake: Placement::Cpu,
            vad: Placement::Cpu,
            stt: Placement::Gpu,
            eot: Placement::Gpu,
            ..Placements::default()
        };
        let mixed = ears_config(&config, &mixed);
        assert_eq!(mixed.wake_ep, Ep::Cpu);
        assert_eq!(mixed.vad_ep, Ep::Cpu);
        assert_eq!(mixed.predictive_ep, Ep::Cuda);
        assert_eq!(mixed.eot_ep, Ep::Cuda);
        let flipped = Placements {
            wake: Placement::Gpu,
            vad: Placement::Cpu,
            stt: Placement::Cpu,
            eot: Placement::Gpu,
            ..Placements::default()
        };
        let flipped = ears_config(&config, &flipped);
        assert_eq!(flipped.wake_ep, Ep::Cuda);
        assert_eq!(flipped.vad_ep, Ep::Cpu);
        assert_eq!(flipped.predictive_ep, Ep::Cpu);
        assert_eq!(flipped.eot_ep, Ep::Cuda);
        let cpu = Placements {
            wake: Placement::Cpu,
            vad: Placement::Cpu,
            stt: Placement::Cpu,
            eot: Placement::Cpu,
            ..Placements::default()
        };
        let cpu = ears_config(&config, &cpu);
        assert_eq!(cpu.wake_ep, Ep::Cpu);
        assert_eq!(cpu.vad_ep, Ep::Cpu);
        assert_eq!(cpu.predictive_ep, Ep::Cpu);
        assert_eq!(cpu.eot_ep, Ep::Cpu);
    }

    #[test]
    fn actual_ep_mapping_reports_cpu_fallback() {
        assert_eq!(placement_from_ep(Ep::Cpu), Placement::Cpu);
        assert_eq!(placement_from_ep(Ep::Cuda), Placement::Gpu);
        assert_eq!(placement_from_ep(Ep::TensorRt), Placement::Gpu);
    }

    #[test]
    fn omni_placement_reports_partial_layers() {
        assert_eq!(omni_placement(0), Placement::Cpu);
        assert_eq!(omni_placement(12), Placement::Partial(12));
        assert_eq!(omni_placement(OMNI_FULL_LAYERS), Placement::Gpu);
    }

    #[test]
    fn assigns_best_matching_label_above_threshold() {
        let texts = vec![vec![1.0, 0.0], vec![0.0, 1.0]];
        let images = vec![vec![0.9, 0.1], vec![0.0, 1.0], vec![-1.0, 0.0]];
        assert_eq!(
            best_icon_labels(&texts, &images),
            vec![Some(0), Some(1), None]
        );
    }

    fn detected(rect: Rect, kind: ElementKind, text: Option<&str>) -> Detected {
        Detected {
            rect,
            kind,
            score: 0.3,
            text: text.map(str::to_owned),
            icon_label: None,
        }
    }

    #[test]
    fn icon_candidates_require_shape_contrast_and_edges() {
        let mut frame = Rgba::filled(400, 160, [30, 31, 34, 255]);
        for y in 20..70 {
            for x in 20..70 {
                if ((x - 20) / 4 + (y - 20) / 4) % 2 == 0 {
                    let offset = (y * 400 + x) * 4;
                    frame.data[offset..offset + 3].copy_from_slice(&[220, 210, 180]);
                }
            }
        }
        let frame_area = u64::from(frame.width) * u64::from(frame.height);
        let patterned = detected(Rect::new(20, 20, 50, 50), ElementKind::Button, None);
        assert!(icon_geometry(&patterned, frame_area));
        assert!(icon_visual(&patterned, &frame));
        let flat = detected(Rect::new(150, 20, 50, 50), ElementKind::Button, None);
        assert!(icon_geometry(&flat, frame_area));
        assert!(!icon_visual(&flat, &frame));
        let wide = detected(Rect::new(220, 20, 140, 60), ElementKind::Button, None);
        assert!(!icon_geometry(&wide, frame_area));
        let labeled = detected(Rect::new(20, 20, 50, 50), ElementKind::Button, Some("Save"));
        assert_eq!(labeled.text.as_deref(), Some("Save"));
    }
}
