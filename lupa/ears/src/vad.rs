use std::path::Path;

use sherpa_onnx::{SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};

use crate::error::EarsError;

pub struct Vad {
    vad: VoiceActivityDetector,
}

impl Vad {
    pub fn new(model_path: &Path) -> Result<Self, EarsError> {
        let config = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(model_path.to_string_lossy().into_owned()),
                threshold: 0.5,
                min_silence_duration: 0.25,
                min_speech_duration: 0.25,
                window_size: 512,
                max_speech_duration: 20.0,
            },
            sample_rate: 16_000,
            num_threads: 1,
            provider: Some("cpu".to_string()),
            debug: false,
            ..Default::default()
        };
        let vad = VoiceActivityDetector::create(&config, 30.0)
            .ok_or_else(|| EarsError::Sherpa("create silero vad".into()))?;
        Ok(Self { vad })
    }

    pub fn accept(&self, chunk: &[f32]) -> bool {
        self.vad.accept_waveform(chunk);
        self.vad.detected()
    }

    pub fn reset(&self) {
        self.vad.reset();
    }
}
