use anyhow::Result;
use std::sync::Mutex;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperVadContext,
    WhisperVadContextParams, WhisperVadParams};

pub struct Ears { ctx: WhisperContext, vad: Mutex<WhisperVadContext>, lang: String }

impl crate::Stt for Ears {
    fn transcribe(&self, pcm: &[f32]) -> Result<String> { Ears::transcribe(self, pcm) }
    fn done(&self, pcm: &[f32], silence: f32) -> bool { Ears::done(self, pcm, silence) }
}

impl Ears {
    pub fn load(model: &str, vad_model: &str, lang: &str) -> Result<Self> {
        let ctx = WhisperContext::new_with_params(model, WhisperContextParameters::default())?;
        let vad = WhisperVadContext::new(vad_model, WhisperVadContextParams::new())?;
        Ok(Ears { ctx, vad: Mutex::new(vad), lang: lang.into() })
    }

    pub fn transcribe(&self, pcm: &[f32]) -> Result<String> {
        let mut st = self.ctx.create_state()?;
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        p.set_language(Some(&self.lang));
        for f in [FullParams::set_print_progress, FullParams::set_print_realtime, FullParams::set_print_special, FullParams::set_print_timestamps] { f(&mut p, false) }
        p.set_no_context(true);
        p.set_single_segment(true);
        st.full(p, pcm)?;
        Ok(st.as_iter().filter_map(|s| s.to_str_lossy().ok().map(|t| t.to_string())).collect::<String>().trim().to_string())
    }

    pub fn speech(&self, pcm: &[f32]) -> Result<Vec<(f32, f32)>> {
        let segs = self.vad.lock().unwrap().segments_from_samples(WhisperVadParams::new(), pcm)?;
        Ok((0..segs.num_segments()).filter_map(|i| segs.get_segment(i)).map(|s| (s.start / 100.0, s.end / 100.0)).collect())
    }

    pub fn done(&self, pcm: &[f32], silence: f32) -> bool {
        self.speech(pcm).is_ok_and(|s| crate::ended(&s, pcm.len() as f32 / crate::RATE as f32, silence))
    }
}
