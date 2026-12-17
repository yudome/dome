use std::path::PathBuf;

use linnet_tts::{Linnet as Model, Session, SynthParams, VoiceLatents, VoiceState};

use crate::normalize::normalize;
use crate::{Backend, Error, Result};

const WEIGHTS: &str = "linnet-en-35m.fp16.safetensors";
const TOKENIZER: &str = "tokenizer.model";
const VOICE: &str = "voices/linnet-en-f1.npy";

struct Loaded {
    model: Model,
    voice: VoiceState,
    params: SynthParams,
}

pub struct Linnet {
    dir: PathBuf,
    threads: usize,
    loaded: Option<Loaded>,
}

impl Linnet {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self::with_threads(dir, 0)
    }

    pub fn with_threads(dir: impl Into<PathBuf>, threads: usize) -> Self {
        Self {
            dir: dir.into(),
            threads,
            loaded: None,
        }
    }

    pub fn default_dir() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".local/share/lupa/models/tts/linnet-35m")
    }
}

impl Backend for Linnet {
    fn sample_rate(&self) -> u32 {
        self.loaded
            .as_ref()
            .map_or(24_000, |l| l.model.sample_rate())
    }

    fn load(&mut self) -> Result<()> {
        if self.loaded.is_some() {
            return Ok(());
        }
        let model = Model::load(self.dir.join(WEIGHTS), self.dir.join(TOKENIZER))?;
        let voice = VoiceLatents::load(self.dir.join(VOICE))?;
        let state = model.voice_state(&voice)?;
        let params = SynthParams {
            threads: self.threads,
            ..SynthParams::default()
        };
        self.loaded = Some(Loaded {
            model,
            voice: state,
            params,
        });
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
        let text = normalize(text);
        let l = self
            .loaded
            .as_ref()
            .ok_or_else(|| Error::new("linnet model not loaded, call warm first"))?;
        let mut session = Session::with_voice_state(&l.model, &l.voice, l.params)?;
        session.prime(&text)?;
        loop {
            if cancel() {
                break;
            }
            let Some(chunk) = session.step() else {
                break;
            };
            if cancel() || !on_pcm(chunk) {
                break;
            }
        }
        Ok(())
    }
}
