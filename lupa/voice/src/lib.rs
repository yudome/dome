mod levels;
mod linnet;
mod normalize;
mod phonon;
mod resample;
mod ring;
mod sink;
mod split;
mod voice;

use std::fmt;
use std::sync::mpsc::Receiver;

pub use linnet::Linnet;
pub use phonon::{Device, Phonon};
pub use sink::{CpalSink, Sink};
pub use voice::{Voice, VoiceEvent};

pub type TextStream = Receiver<String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self(e.to_string())
    }
}

impl From<ptts::Error> for Error {
    fn from(e: ptts::Error) -> Self {
        Self(e.to_string())
    }
}

impl From<linnet_tts::Error> for Error {
    fn from(e: linnet_tts::Error) -> Self {
        Self(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub trait Backend: Send {
    fn sample_rate(&self) -> u32;
    fn load(&mut self) -> Result<()>;
    fn unload(&mut self);
    fn synthesize(
        &mut self,
        text: &str,
        cancel: &dyn Fn() -> bool,
        on_pcm: &mut dyn FnMut(&[f32]) -> bool,
    ) -> Result<()>;
}

pub trait Tts: Send + Sync {
    fn speak(&self, text: TextStream) -> Result<()>;
    fn cut(&self);
    fn subscribe(&self) -> Receiver<VoiceEvent>;
    fn levels(&self) -> [f32; 5];
    fn warm(&self) -> Result<()>;
    fn unload(&self);
    fn error(&self) -> Option<Error>;
}

pub struct Pcm {
    pub sample_rate: u32,
    pub samples: Vec<f32>,
}

impl Pcm {
    pub fn duration_ms(&self) -> f32 {
        self.samples.len() as f32 * 1000.0 / self.sample_rate as f32
    }

    pub fn resample(&self, target_rate: u32) -> Vec<f32> {
        resample::resample(&self.samples, self.sample_rate, target_rate)
    }

    pub fn to_16k(&self) -> Vec<f32> {
        self.resample(16_000)
    }
}

pub fn synthesize(backend: &mut dyn Backend, text: &str) -> Result<Pcm> {
    backend.load()?;
    let mut samples = Vec::new();
    backend.synthesize(text, &|| false, &mut |pcm| {
        samples.extend_from_slice(pcm);
        true
    })?;
    Ok(Pcm {
        sample_rate: backend.sample_rate(),
        samples,
    })
}

pub fn synthesize_16k(backend: &mut dyn Backend, text: &str) -> Result<Vec<f32>> {
    Ok(synthesize(backend, text)?.to_16k())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModelKind {
    Phonon,
    PhononCuda,
    #[default]
    Linnet,
}

impl ModelKind {
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "phonon" => Some(Self::Phonon),
            "phonon-cuda" | "cuda" => Some(Self::PhononCuda),
            "linnet" => Some(Self::Linnet),
            _ => None,
        }
    }

    pub fn backend(self) -> Box<dyn Backend> {
        match self {
            Self::Phonon => Box::new(Phonon::new(Phonon::default_dir())),
            Self::PhononCuda => Box::new(Phonon::with_device(
                Phonon::default_dir(),
                Device::Cuda,
            )),
            Self::Linnet => Box::new(Linnet::new(Linnet::default_dir())),
        }
    }
}
