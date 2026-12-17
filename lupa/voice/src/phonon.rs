use std::path::PathBuf;

use ptts::checkpoint::{Checkpoint, ResolveOptions};
use ptts::preprocess::Lang;
use ptts::synth::{DeviceKind, Quant, Session, SpeechOptions, Synth};

use crate::normalize::normalize;
use crate::{Backend, Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Cpu,
    Cuda,
}

pub struct Phonon {
    dir: PathBuf,
    device: Device,
    threads: Option<usize>,
    loaded: Option<(Synth, Session)>,
}

impl Phonon {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self::with_device(dir, Device::Cpu)
    }

    pub fn with_device(dir: impl Into<PathBuf>, device: Device) -> Self {
        Self {
            dir: dir.into(),
            device,
            threads: None,
            loaded: None,
        }
    }

    pub fn with_threads(mut self, threads: usize) -> Self {
        self.threads = Some(threads);
        self
    }

    pub fn default_dir() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".local/share/lupa/models/tts/phonon-31m-en")
    }

    pub fn device_name(&self) -> Option<String> {
        self.loaded.as_ref().map(|(s, _)| s.device_name())
    }
}

impl Backend for Phonon {
    fn sample_rate(&self) -> u32 {
        self.loaded
            .as_ref()
            .map_or(24_000, |(_, s)| s.sample_rate())
    }

    fn load(&mut self) -> Result<()> {
        if self.loaded.is_some() {
            return Ok(());
        }
        if let Some(threads) = self.threads {
            xn::set_num_threads(threads);
        }
        let checkpoint = Checkpoint::resolve(
            &self.dir,
            ResolveOptions {
                quant: Quant::Q80,
                weights: None,
            },
        )?;
        let kind = match self.device {
            Device::Cpu => DeviceKind::Cpu,
            Device::Cuda => DeviceKind::Cuda,
        };
        let mut synth = checkpoint.builder(Lang::En).device(kind).build()?;
        checkpoint.register_voices(&mut synth);
        let session = synth.session_default(&SpeechOptions::default())?;
        self.loaded = Some((synth, session));
        Ok(())
    }

    fn unload(&mut self) {
        self.loaded = None;
    }

    fn synthesize(
        &mut self,
        text: &str,
        cancel: &dyn Fn() -> bool,
        on_pcm: &mut dyn FnMut(&[f32]) -> bool,
    ) -> Result<()> {
        let (_, session) = self
            .loaded
            .as_ref()
            .ok_or_else(|| Error::new("phonon model not loaded, call warm first"))?;
        let text = normalize(text);
        let stream = session.stream(&text)?;
        for chunk in stream {
            if cancel() {
                break;
            }
            let pcm = chunk?;
            if pcm.is_empty() {
                continue;
            }
            if !on_pcm(&pcm) {
                break;
            }
        }
        Ok(())
    }
}
