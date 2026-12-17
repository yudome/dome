use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use lupa_ears::EarsConfig;
use lupa_eyes::{
    Detected, DfineDetector, EmbedModel, EmbedPaths, Embedder, Ep, Ocr, Pipeline, Rect, Rgba,
};
use lupa_stream::{CancelFlag, DecodeStatus, KvPolicy, OmniModel, TokenGroupItem};
use lupa_voice::{
    Backend as TtsBackend, CpalSink, Device, Linnet, ModelKind, Phonon, Sink,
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
    Hit {
        keyword: String,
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
}

pub trait EarsBackend {
    fn load(&mut self, plan: &Placements) -> Result<Placements, String>;
    fn unload(&mut self);
    fn set_listening(&mut self, on: bool) -> Result<(), String>;
    fn toggle_listening(&mut self) -> Result<(), String>;
    fn push_to_talk(&mut self, down: bool) -> Result<(), String>;
    fn is_listening(&self) -> bool;
    fn set_vocabulary(&mut self, words: &[String]) -> Result<(), String>;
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
    fn ocr(&mut self, window: u64, frame: &Rgba) -> Result<Vec<Detected>, String>;
    fn embed(
        &mut self,
        frame: Option<&Rgba>,
        rects: &[Rect],
        texts: &[String],
    ) -> Result<EmbedVectors, String>;
}

pub trait VoiceEngine: Send {
    fn sample_rate(&self) -> u32;
    fn load(&mut self, placement: Placement) -> Result<Placement, String>;
    fn unload(&mut self);
    fn synthesize(
        &mut self,
        text: &str,
        cancel: &dyn Fn() -> bool,
        on_pcm: &mut dyn FnMut(&[f32]) -> bool,
    ) -> Result<(), String>;
}

pub struct VoiceParts {
    pub backend: Box<dyn VoiceEngine>,
    pub sink: Arc<dyn Sink>,
}

pub trait OmniBackend {
    fn load(&mut self, plan: &Placements) -> Result<Placements, String>;
    fn unload(&mut self);
    fn prefill(&mut self, group: &[TokenGroupItem]);
    fn decode(&mut self, cancel: &CancelFlag) -> DecodeStatus;
    fn evict(&mut self, policy: &KvPolicy);
    fn push_audio(&mut self, t_ns: u64, samples: &[f32], rate_hz: u32) -> Result<(), String>;
    fn push_image(
        &mut self,
        t_ns: u64,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), String>;
    fn push_text(&mut self, t_ns: u64, text: &str) -> Result<(), String>;
    fn ask(&mut self, question: &str) -> Result<String, String>;
    fn set_token_sink(&mut self, sink: Option<OmniSink>);
    fn take_errors(&mut self) -> Vec<String>;
}

pub trait BackendProvider: Send + Sync {
    fn ears(&self) -> Box<dyn EarsBackend>;
    fn eyes(&self) -> Box<dyn EyesBackend>;
    fn voice(&self) -> VoiceParts;
    fn omni(&self) -> Box<dyn OmniBackend>;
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
}

impl EarsBackend for RealEars {
    fn load(&mut self, _plan: &Placements) -> Result<Placements, String> {
        if self.ears.is_some() {
            return Ok(self.placements);
        }
        self.pending.lock().unwrap().clear();
        let pending = self.pending.clone();
        let mut ears = lupa_ears::Ears::new(self.config.clone(), move |event| {
            pending.lock().unwrap().push(map_ears_event(event));
        })
        .map_err(|e| e.to_string())?;
        ears.load_listen_only().map_err(|e| e.to_string())?;
        self.ears = Some(ears);
        let mut actual = Placements::default();
        actual.wake = Placement::Cpu;
        actual.stt = Placement::Cpu;
        self.placements = actual;
        Ok(actual)
    }

    fn unload(&mut self) {
        self.ears = None;
        self.placements = Placements::default();
        self.pending.lock().unwrap().clear();
        crate::trim_heap();
    }

    fn set_listening(&mut self, on: bool) -> Result<(), String> {
        if let Some(ears) = self.ears.as_mut() {
            if on {
                ears.load_full().map_err(|e| e.to_string())?;
            }
            ears.set_listening(on).map_err(|e| e.to_string())?;
            if !ears.is_listening() {
                ears.unload_heavy();
            }
        }
        Ok(())
    }

    fn toggle_listening(&mut self) -> Result<(), String> {
        let next = self
            .ears
            .as_ref()
            .is_some_and(|ears| !ears.is_listening());
        self.set_listening(next)
    }

    fn push_to_talk(&mut self, down: bool) -> Result<(), String> {
        if let Some(ears) = self.ears.as_mut() {
            if down {
                ears.load_full().map_err(|e| e.to_string())?;
            }
            ears.push_to_talk(down).map_err(|e| e.to_string())?;
            if !ears.is_listening() {
                ears.unload_heavy();
            }
        }
        Ok(())
    }

    fn is_listening(&self) -> bool {
        self.ears.as_ref().is_some_and(|ears| ears.is_listening())
    }

    fn set_vocabulary(&mut self, _words: &[String]) -> Result<(), String> {
        Ok(())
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

fn placement_from_ep(ep: Ep, planned: Placement) -> Placement {
    match ep {
        Ep::Cpu => Placement::Cpu,
        Ep::TensorRt | Ep::Cuda => Placement::Gpu,
        Ep::Auto => planned,
    }
}

pub struct RealEyes {
    ep: Ep,
    pipeline: Option<Pipeline>,
    embedder: Option<Embedder>,
    placements: Placements,
}

impl RealEyes {
    pub fn new(ep: Ep) -> Self {
        Self {
            ep,
            pipeline: None,
            embedder: None,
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
        let mut ocr = Ocr::for_model(&Ocr::model_from_env(), ep_for(plan.ocr))
            .map_err(|e| e.to_string())?;
        ocr.warmup().map_err(|e| e.to_string())?;
        let ocr_placement = placement_from_ep(ocr.ep(), plan.ocr);
        let det_ep = if plan.detector == Placement::Gpu && self.ep != Ep::Cpu {
            if self.ep == Ep::Auto && ocr.ep() != Ep::Cpu {
                ocr.ep()
            } else {
                self.ep
            }
        } else {
            Ep::Cpu
        };
        let detector = DfineDetector::from_default(det_ep).map_err(|e| e.to_string())?;
        let detector_placement = match &detector {
            Some(det) => placement_from_ep(det.ep(), plan.detector),
            None => Placement::Off,
        };
        let pipeline = match detector {
            Some(det) => Pipeline::with_detector(ocr, Box::new(det)),
            None => Pipeline::ocr_only(ocr),
        };
        let mut embedder = Embedder::new(
            &EmbedPaths::for_model(EmbedModel::from_env()),
            ep_for(plan.embed),
        )
        .map_err(|e| e.to_string())?;
        embedder.warmup().map_err(|e| e.to_string())?;
        let embed_placement = placement_from_ep(embedder.ep(), plan.embed);
        self.pipeline = Some(pipeline);
        self.embedder = Some(embedder);
        let mut actual = Placements::default();
        actual.ocr = ocr_placement;
        actual.embed = embed_placement;
        actual.detector = detector_placement;
        self.placements = actual;
        Ok(actual)
    }

    fn unload(&mut self) {
        self.pipeline = None;
        self.embedder = None;
        self.placements = Placements::default();
        crate::trim_heap();
    }

    fn ocr(&mut self, window: u64, frame: &Rgba) -> Result<Vec<Detected>, String> {
        let pipeline = self
            .pipeline
            .as_mut()
            .ok_or_else(|| "eyes is not loaded".to_string())?;
        let full = Rect::new(0, 0, frame.width as i32, frame.height as i32);
        pipeline
            .process_tiles_for(window, frame, &[full])
            .map_err(|e| e.to_string())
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

struct NullSink {
    generation: AtomicU64,
}

impl NullSink {
    fn new() -> Self {
        Self {
            generation: AtomicU64::new(0),
        }
    }
}

impl Sink for NullSink {
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn push(&self, _pcm: &[f32], _generation: u64) {}

    fn cut(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

pub struct RealVoice {
    kind: ModelKind,
    backend: Option<Box<dyn TtsBackend>>,
}

impl RealVoice {
    pub fn new(kind: ModelKind) -> Self {
        Self {
            kind,
            backend: None,
        }
    }
}

impl VoiceEngine for RealVoice {
    fn sample_rate(&self) -> u32 {
        self.backend
            .as_ref()
            .map_or(24_000, |backend| backend.sample_rate())
    }

    fn load(&mut self, placement: Placement) -> Result<Placement, String> {
        self.unload();
        match (placement, self.kind) {
            (Placement::Gpu, ModelKind::Phonon)
            | (Placement::Gpu, ModelKind::PhononCuda) => {
                let mut backend =
                    Phonon::with_device(Phonon::default_dir(), Device::Cuda).with_threads(2);
                backend.load().map_err(|e| e.to_string())?;
                let actual = match backend.device_name().as_deref() {
                    Some(name) if name.starts_with("cuda") => Placement::Gpu,
                    _ => Placement::Cpu,
                };
                self.backend = Some(Box::new(backend));
                Ok(actual)
            }
            (_, ModelKind::Linnet) => {
                let mut backend = Linnet::with_threads(Linnet::default_dir(), 2);
                backend.load().map_err(|e| e.to_string())?;
                self.backend = Some(Box::new(backend));
                Ok(Placement::Cpu)
            }
            _ => {
                let mut backend =
                    Phonon::with_device(Phonon::default_dir(), Device::Cpu).with_threads(2);
                backend.load().map_err(|e| e.to_string())?;
                self.backend = Some(Box::new(backend));
                Ok(Placement::Cpu)
            }
        }
    }

    fn unload(&mut self) {
        self.backend = None;
        crate::trim_heap();
    }

    fn synthesize(
        &mut self,
        text: &str,
        cancel: &dyn Fn() -> bool,
        on_pcm: &mut dyn FnMut(&[f32]) -> bool,
    ) -> Result<(), String> {
        let backend = self
            .backend
            .as_mut()
            .ok_or_else(|| "voice is not loaded".to_string())?;
        backend
            .synthesize(text, cancel, on_pcm)
            .map_err(|e| e.to_string())
    }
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
            None if plan.omni == Placement::Gpu => 999,
            None => 0,
        };
        let mut config = self.config.clone();
        config.n_gpu_layers = layers;
        if layers <= 0 {
            config.threads = config.threads.clamp(1, 2);
        }
        self.model = Some(lupa_omni::LlamaOmni::new(config)?);
        let mut actual = Placements::default();
        actual.omni = if layers > 0 {
            Placement::Gpu
        } else {
            Placement::Cpu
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

    fn ask(&mut self, question: &str) -> Result<String, String> {
        self.model
            .as_ref()
            .ok_or_else(|| "omni is not loaded".to_string())?
            .ask(question)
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
    voice_model: ModelKind,
    omni: lupa_omni::Config,
}

impl RealProvider {
    pub fn new(ep: Ep, voice_model: ModelKind) -> Self {
        let omni = lupa_omni::Config {
            n_gpu_layers: 0,
            ..lupa_omni::Config::default()
        };
        Self {
            ears: EarsConfig::default(),
            ep,
            voice_model,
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

    fn voice(&self) -> VoiceParts {
        let backend = Box::new(RealVoice::new(self.voice_model));
        let rate = 24_000;
        let sink: Arc<dyn Sink> = match CpalSink::open(rate) {
            Ok(sink) => Arc::new(sink),
            Err(_) => Arc::new(NullSink::new()),
        };
        VoiceParts { backend, sink }
    }

    fn omni(&self) -> Box<dyn OmniBackend> {
        Box::new(RealOmni::new(self.omni.clone()))
    }
}
