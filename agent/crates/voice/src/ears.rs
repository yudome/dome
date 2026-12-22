use crate::{Hint, RATE, Spans, Stt};
use anyhow::Result;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState, WhisperVadContext, WhisperVadContextParams, WhisperVadParams, get_lang_id, get_lang_str, install_logging_hooks};

pub struct Ears { state: WhisperState, vad: WhisperVadContext, threads: i32 }

impl Ears {
    pub fn load(model: &str, vad: &str) -> Result<Self> {
        install_logging_hooks();
        let ctx = WhisperContext::new_with_params(model, WhisperContextParameters::default())?;
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8) as i32;
        Ok(Ears { state: ctx.create_state()?, vad: WhisperVadContext::new(vad, WhisperVadContextParams::new())?, threads })
    }

    fn language(&mut self, pcm: &[f32], h: &Hint) -> Result<String> {
        if !h.lang.is_empty() && h.lang != "auto" { return Ok(h.lang.clone()) }
        self.state.pcm_to_mel(pcm, self.threads as usize)?;
        let (best, odds) = self.state.lang_detect(0, self.threads as usize)?;
        let known = h.langs.iter().filter_map(|l| get_lang_id(l).map(|i| (l, odds.get(i as usize).copied().unwrap_or(0.0)))).max_by(|a, b| a.1.total_cmp(&b.1));
        Ok(known.map(|k| k.0.clone()).or_else(|| get_lang_str(best).map(String::from)).unwrap_or_else(|| "en".into()))
    }
}

impl Stt for Ears {
    fn spans(&mut self, pcm: &[f32]) -> Result<Spans> {
        if pcm.len() < RATE / 20 { return Ok(vec![]) }
        let segs = self.vad.segments_from_samples(WhisperVadParams::new(), pcm)?;
        Ok((0..segs.num_segments()).filter_map(|i| segs.get_segment(i)).map(|s| (s.start / 100.0, s.end / 100.0)).collect())
    }

    fn text(&mut self, pcm: &[f32], h: &Hint) -> Result<(String, String)> {
        let mut pcm = pcm.to_vec();
        if pcm.len() < RATE * 6 / 5 { pcm.resize(RATE * 6 / 5, 0.0) }
        let lang = self.language(&pcm, h)?;
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        p.set_n_threads(self.threads);
        p.set_language(Some(&lang));
        if !h.words.is_empty() { p.set_initial_prompt(&h.words) }
        for f in [FullParams::set_print_progress, FullParams::set_print_realtime, FullParams::set_print_special, FullParams::set_print_timestamps] { f(&mut p, false) }
        p.set_no_context(true);
        p.set_suppress_nst(true);
        self.state.full(p, &pcm)?;
        let text: String = self.state.as_iter().filter(|s| s.no_speech_probability() < 0.7).filter_map(|s| s.to_str_lossy().ok().map(|t| t.to_string())).collect();
        Ok((text.split_whitespace().collect::<Vec<_>>().join(" "), lang))
    }
}
