pub mod api;
pub mod capture;
pub mod eot;
pub mod ep;
pub mod error;
pub mod gate;
pub mod mel;
pub mod models;
pub mod predictive;
pub mod resample;
pub mod vad;
pub mod wake;

#[cfg(test)]
mod test_audio;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;

use capture::{CHUNK_NS, CHUNK_SAMPLES};
use eot::{EotModel, EndOfTurn};
pub use ep::Ep;
use error::EarsError;
use gate::EnergyGate;
use models::{ensure_files, EOT_FILES, ModelPaths, VAD_FILES, WAKE_FILES};
use predictive::PredictiveStt;
use vad::Vad;
use wake::WakeWord;

#[derive(Clone, Debug)]
pub struct EarsConfig {
    pub models: ModelPaths,
    pub wake_ep: Ep,
    pub vad_ep: Ep,
    pub predictive_ep: Ep,
    pub eot_ep: Ep,
    pub wake_threshold: f32,
    pub wake_activates: bool,
    pub eot_model: Option<EotModel>,
}

impl Default for EarsConfig {
    fn default() -> Self {
        Self {
            models: ModelPaths::default(),
            wake_ep: Ep::Cpu,
            vad_ep: Ep::Cpu,
            predictive_ep: Ep::Cuda,
            eot_ep: Ep::Cuda,
            wake_threshold: 0.5,
            wake_activates: true,
            eot_model: Some(EotModel::SmartTurn),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Partial {
        text: String,
        t_ns: u64,
        predicted: bool,
        confidence: f32,
    },
    Final { text: String, t_ns: u64 },
    Wake { score: f32, t_ns: u64 },
    EotProb { p: f32, t_ns: u64 },
    Levels { levels: [f32; 5], t_ns: u64 },
}

pub struct Ears {
    config: EarsConfig,
    wake: WakeWord,
    vad: Vad,
    gate: EnergyGate,
    gate_active: bool,
    gate_pending: VecDeque<[f32; CHUNK_SAMPLES]>,
    predictive: Option<PredictiveStt>,
    predictive_start_ns: u64,
    predictive_started: bool,
    last_predicted: String,
    heavy_loaded: bool,
    wake_activates: bool,
    toggle: bool,
    ptt: bool,
    stt_in_utterance: bool,
    last_t_ns: u64,
    emit: Box<dyn FnMut(Event) + Send>,
    pending: [f32; CHUNK_SAMPLES],
    pending_len: usize,
    pending_t_ns: u64,
    preroll: VecDeque<([f32; CHUNK_SAMPLES], u64)>,
    eot: Option<EndOfTurn>,
    eot_audio: Vec<f32>,
    eot_complete: bool,
    silence_chunks: usize,
}

fn resolve_wake_threshold(config: &EarsConfig) -> Result<f32, EarsError> {
    if (config.wake_threshold - EarsConfig::default().wake_threshold).abs() > f32::EPSILON {
        return Ok(config.wake_threshold);
    }
    let sidecar = config.models.wake.with_extension("json");
    if !sidecar.is_file() {
        return Ok(config.wake_threshold);
    }
    let text = std::fs::read_to_string(&sidecar)?;
    let json: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| EarsError::Model(format!("wake threshold {}: {error}", sidecar.display())))?;
    let raw = json.get("threshold").ok_or_else(|| {
        EarsError::Model(format!("wake threshold {}: missing threshold", sidecar.display()))
    })?;
    let value = raw
        .as_f64()
        .or_else(|| raw.as_str().and_then(|text| text.trim().parse::<f64>().ok()))
        .ok_or_else(|| {
            EarsError::Model(format!("wake threshold {}: invalid value", sidecar.display()))
        })?;
    if !value.is_finite() || value <= 0.0 || value > 1.0 {
        return Err(EarsError::Model(format!(
            "wake threshold {}: out of range {value}",
            sidecar.display()
        )));
    }
    Ok(value as f32)
}

impl Ears {
    pub fn new(
        config: EarsConfig,
        emit: impl FnMut(Event) + Send + 'static,
    ) -> Result<Self, EarsError> {
        if !config.models.wake.is_file() {
            ensure_files(&config.models.root, WAKE_FILES)?;
        }
        ensure_files(&config.models.root, VAD_FILES)?;
        let wake_threshold = resolve_wake_threshold(&config)?;
        let wake = WakeWord::new_with_ep(&config.models.wake, wake_threshold, config.wake_ep)?;
        let vad = Vad::new_with_ep(&config.models.vad, config.vad_ep)?;
        let wake_activates = config.wake_activates;
        Ok(Self {
            config,
            wake,
            vad,
            gate: EnergyGate::new(),
            gate_active: false,
            gate_pending: VecDeque::with_capacity(5),
            predictive: None,
            predictive_start_ns: 0,
            predictive_started: false,
            last_predicted: String::new(),
            heavy_loaded: false,
            wake_activates,
            toggle: false,
            ptt: false,
            stt_in_utterance: false,
            last_t_ns: 0,
            emit: Box::new(emit),
            pending: [0.0; CHUNK_SAMPLES],
            pending_len: 0,
            pending_t_ns: 0,
            preroll: VecDeque::with_capacity(8),
            eot: None,
            eot_audio: Vec::new(),
            eot_complete: false,
            silence_chunks: 0,
        })
    }

    pub fn load_listen_only(&mut self) -> Result<(), EarsError> {
        self.unload_heavy();
        Ok(())
    }

    pub fn load_full(&mut self) -> Result<(), EarsError> {
        self.ensure_heavy()
    }

    pub fn unload_heavy(&mut self) {
        self.predictive = None;
        self.eot = None;
        self.heavy_loaded = false;
        self.toggle = false;
        self.ptt = false;
        self.stt_in_utterance = false;
        self.last_predicted.clear();
        self.predictive_start_ns = 0;
        self.predictive_started = false;
        self.eot_audio.clear();
        self.eot_complete = false;
        self.silence_chunks = 0;
        self.preroll.clear();
        self.pending_len = 0;
    }

    fn ensure_heavy(&mut self) -> Result<(), EarsError> {
        if self.heavy_loaded {
            return Ok(());
        }
        let config = self.config.clone();
        let predictive =
            PredictiveStt::new_with_ep(&config.models.foreword, config.predictive_ep)?;
        let eot = if let Some(model) = config.eot_model {
            ensure_files(&config.models.root, EOT_FILES)?;
            Some(EndOfTurn::new_with_ep(
                model,
                &config.models.smart_turn,
                config.eot_ep,
            )?)
        } else {
            None
        };
        self.predictive = Some(predictive);
        self.eot = eot;
        self.heavy_loaded = true;
        Ok(())
    }

    pub fn set_listening(&mut self, on: bool) -> Result<(), EarsError> {
        if on && !self.toggle {
            self.ensure_heavy()?;
            self.toggle = true;
            self.reset_predictive();
            self.stt_in_utterance = false;
        } else if !on && self.toggle {
            self.toggle = false;
            if !self.ptt {
                self.end_utterance(self.last_t_ns)?;
            }
        }
        Ok(())
    }

    pub fn toggle_listening(&mut self) -> Result<(), EarsError> {
        self.set_listening(!self.toggle)
    }

    pub fn is_listening(&self) -> bool {
        self.toggle || self.ptt
    }

    pub fn wake_ep(&self) -> Ep {
        self.wake.ep()
    }

    pub fn vad_ep(&self) -> Ep {
        self.vad.ep()
    }

    pub fn predictive_ep(&self) -> Option<Ep> {
        self.predictive.as_ref().map(PredictiveStt::ep)
    }

    pub fn eot_ep(&self) -> Option<Ep> {
        self.eot.as_ref().map(EndOfTurn::ep)
    }

    pub fn push_to_talk(&mut self, down: bool) -> Result<(), EarsError> {
        if down && !self.ptt {
            self.ensure_heavy()?;
            self.ptt = true;
            self.reset_predictive();
            self.stt_in_utterance = true;
        } else if !down && self.ptt {
            self.ptt = false;
            self.end_utterance(self.last_t_ns)?;
        }
        Ok(())
    }

    pub fn feed(&mut self, samples: &[f32], t_ns: u64) -> Result<(), EarsError> {
        if samples.is_empty() {
            return Ok(());
        }
        if self.pending_len == 0 {
            self.pending_t_ns = t_ns;
        }
        let mut offset = 0usize;
        while offset < samples.len() {
            let room = CHUNK_SAMPLES - self.pending_len;
            let take = room.min(samples.len() - offset);
            self.pending[self.pending_len..self.pending_len + take]
                .copy_from_slice(&samples[offset..offset + take]);
            self.pending_len += take;
            offset += take;
            if self.pending_len == CHUNK_SAMPLES {
                let chunk = self.pending;
                let t_start = self.pending_t_ns;
                self.pending_len = 0;
                self.pending_t_ns = t_start + CHUNK_NS;
                self.process_chunk(&chunk, t_start)?;
            }
        }
        Ok(())
    }

    pub fn feed_chunk(&mut self, chunk: &capture::AudioChunk) -> Result<(), EarsError> {
        self.feed(&chunk.samples, chunk.t_ns)
    }

    fn process_chunk(
        &mut self,
        chunk: &[f32; CHUNK_SAMPLES],
        t_start: u64,
    ) -> Result<(), EarsError> {
        let t_ns = t_start + CHUNK_NS;
        self.last_t_ns = t_ns;
        let was_active = self.is_listening();
        let mut wake_hit = None;
        let gate_open = self.gate.accept(chunk);
        if let Some(levels) = self.gate.take_levels() {
            (self.emit)(Event::Levels { levels, t_ns });
        }
        let speech_now = if gate_open {
            if !self.gate_active {
                self.gate_active = true;
                while let Some(prev) = self.gate_pending.pop_front() {
                    self.vad.accept(&prev);
                    if !was_active && wake_hit.is_none() {
                        wake_hit = self.wake.accept(&prev)?;
                    }
                }
            }
            let speech = self.vad.accept(chunk);
            if !was_active && wake_hit.is_none() {
                wake_hit = self.wake.accept(chunk)?;
            }
            speech
        } else {
            if self.gate_active {
                self.gate_active = false;
                self.vad.reset();
                self.wake.reset()?;
            }
            if self.gate_pending.len() >= 5 {
                self.gate_pending.pop_front();
            }
            self.gate_pending.push_back(*chunk);
            false
        };
        if let Some(score) = wake_hit {
            (self.emit)(Event::Wake { score, t_ns });
            if self.wake_activates {
                self.ensure_heavy()?;
                self.toggle = true;
                self.reset_predictive();
                self.stt_in_utterance = false;
            }
        }
        if self.eot.is_some() {
            self.eot_audio.extend_from_slice(chunk);
            if self.eot_audio.len() > 128_000 {
                let drop = self.eot_audio.len() - 128_000;
                self.eot_audio.drain(..drop);
            }
        }
        if self.is_listening() {
            if self.ptt {
                self.silence_chunks = 0;
                self.feed_stt(chunk, t_ns)?;
            } else if speech_now {
                self.silence_chunks = 0;
                if !self.stt_in_utterance {
                    self.reset_predictive();
                    self.stt_in_utterance = true;
                    while let Some((prev, prev_t)) = self.preroll.pop_front() {
                        self.feed_stt(&prev, prev_t)?;
                    }
                }
                self.feed_stt(chunk, t_ns)?;
            } else if self.stt_in_utterance {
                self.silence_chunks += 1;
                let prob = match self.eot.as_mut() {
                    Some(eot) => {
                        if self.silence_chunks == 1 || self.silence_chunks.is_multiple_of(10) {
                            let p = eot.probability(&self.eot_audio)?;
                            self.eot_complete = p >= 0.5;
                            Some(p)
                        } else {
                            None
                        }
                    }
                    None => None,
                };
                if let Some(p) = prob {
                    (self.emit)(Event::EotProb { p, t_ns });
                }
                let finish = if self.eot.is_some() {
                    self.eot_complete || self.silence_chunks > 30
                } else {
                    true
                };
                if finish {
                    self.end_utterance(t_ns)?;
                }
            }
        }
        if !self.stt_in_utterance {
            if self.preroll.len() >= 8 {
                self.preroll.pop_front();
            }
            self.preroll.push_back((*chunk, t_ns));
        }
        Ok(())
    }

    fn reset_predictive(&mut self) {
        if let Some(predictive) = self.predictive.as_mut() {
            predictive.reset();
        }
        self.predictive_start_ns = 0;
        self.predictive_started = false;
        self.last_predicted.clear();
    }

    fn feed_stt(
        &mut self,
        chunk: &[f32; CHUNK_SAMPLES],
        t_ns: u64,
    ) -> Result<(), EarsError> {
        if let Some(predictive) = self.predictive.as_mut() {
            if !self.predictive_started {
                self.predictive_start_ns = t_ns.saturating_sub(CHUNK_NS);
                self.predictive_started = true;
            }
            for update in predictive.feed(chunk)? {
                if !update.text.is_empty() && update.text != self.last_predicted {
                    self.last_predicted = update.text.clone();
                    (self.emit)(update.partial_event(self.predictive_start_ns));
                }
            }
        }
        Ok(())
    }

    fn end_utterance(&mut self, t_ns: u64) -> Result<(), EarsError> {
        if self.stt_in_utterance || !self.last_predicted.is_empty() {
            let text = match self.predictive.as_mut() {
                Some(predictive) => predictive.finish()?.text,
                None => String::new(),
            };
            if !text.is_empty() {
                (self.emit)(Event::Final { text, t_ns });
            }
        }
        self.stt_in_utterance = false;
        self.silence_chunks = 0;
        self.eot_complete = false;
        self.reset_predictive();
        Ok(())
    }
}
