use crate::{Hint, RATE, Spans, Stt};
use anyhow::{Context, Result, anyhow};
use std::path::Path;
use tinyasr::{DEFAULT_BEAM, DEFAULT_CONTEXT_SCORE, Models, Transcription, lid};

const THREADS: usize = 4;
const PADDED: usize = RATE / 5;

pub struct Ears { models: Models, tongue: lid::Model }

impl Ears {
    pub fn load(model: &str) -> Result<Self> {
        let beside = |name| Path::new(model).with_file_name(name);
        let vad = beside("silero_vad.onnx");
        let mut models = Models::load_file(model, &vad).map_err(|e| anyhow!("{model}: {e}"))?;
        models.set_threads(THREADS);
        let mut tongue = lid::Model::from_file(beside("tinylid.bin")).map_err(|e| anyhow!("tinylid.bin: {e}"))?;
        tongue.set_vad(&std::fs::read(vad)?).map_err(|e| anyhow!("silero_vad.onnx: {e}"))?;
        tongue.set_threads(THREADS);
        Ok(Ears { models, tongue })
    }

    fn lang(&self, pcm: &[f32], h: &Hint) -> String {
        if !matches!(h.lang.as_str(), "" | "auto") { return h.lang.clone() }
        let may = allowed(self.models.langs(), &h.langs);
        if let [one] = may[..] { return one.into() }
        self.tongue.detect(pcm, &may).map_or(may[0].into(), |d| d.0)
    }
}

fn allowed<'a>(known: Vec<&'a str>, want: &'a [String]) -> Vec<&'a str> {
    let may: Vec<&str> = want.iter().map(String::as_str).filter(|l| known.contains(l)).collect();
    if may.is_empty() { known } else { may }
}

fn tight(padded: Vec<(usize, usize)>, len: usize) -> Spans {
    let secs = |n: usize| n as f32 / RATE as f32;
    padded.into_iter().map(|(a, b)| (secs(if a > 0 { a + PADDED } else { 0 }), secs(if b < len { b - PADDED } else { len }))).collect()
}

impl Stt for Ears {
    fn spans(&mut self, pcm: &[f32]) -> Result<Spans> {
        Ok(tight(self.tongue.speech_ranges(pcm).context("no voice detection")?, pcm.len()))
    }

    fn text(&mut self, pcm: &[f32], h: &Hint) -> Result<(String, String)> {
        let lang = self.lang(pcm, h);
        let mut t = Transcription::new(&self.models, &lang, DEFAULT_BEAM).map_err(|e| anyhow!(e))?;
        t.set_context_phrases(&h.words.split(", ").filter(|w| !w.is_empty()).collect::<Vec<_>>(), DEFAULT_CONTEXT_SCORE);
        t.push(pcm);
        t.finish();
        let mut text = String::new();
        for w in t.flatten() {
            if !w.join && !text.is_empty() { text.push(' ') }
            text.push_str(&w.text);
        }
        Ok((text, lang))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_picks_among_the_wanted_languages_the_model_has() {
        let known = || vec!["en", "es", "it"];
        assert_eq!(allowed(known(), &["es".into(), "ja".into()]), ["es"]);
        assert_eq!(allowed(known(), &["ja".into()]), known());
    }

    #[test]
    fn speech_ends_where_the_voice_does_not_where_its_padding_does() {
        assert_eq!(tight(vec![(0, RATE), (RATE * 2, RATE * 3)], RATE * 4), [(0.0, 0.8), (2.2, 2.8)]);
        assert_eq!(tight(vec![(0, RATE)], RATE), [(0.0, 1.0)]);
    }

    #[test]
    fn a_missing_model_is_an_error() {
        assert!(Ears::load("/nope/model.tzf").is_err());
    }
}
