use std::env;

use lupa_voice::ModelKind;

use super::ears_suites;
use super::{Skip, SuiteOutput, SuiteResult};
use crate::metrics;

const SENTENCES: &[&str] = &[
    "Click the save button",
    "Open the settings menu",
    "Show me the weather forecast for tomorrow",
    "Remind me to call the office at six",
    "What time is it right now",
    "Search the web for recent news",
    "Close the current window",
    "Type a short message to the team",
    "Scroll down the page",
    "Press control and s to save the file",
    "Play some music",
    "Set a timer for ten minutes",
    "Read the last email aloud",
    "Turn the volume up",
    "Go back to the previous page",
];

pub fn run() -> SuiteResult {
    if !super::models_enabled() {
        return Err(super::model_skip());
    }
    let kind = match env::var("LUPA_EVAL_TTS") {
        Ok(value) => ModelKind::parse(&value)
            .ok_or_else(|| Skip::new(format!("invalid LUPA_EVAL_TTS: {value}")))?,
        Err(_) => ModelKind::default(),
    };
    let tts_label = match kind {
        ModelKind::Phonon => "phonon",
        ModelKind::PhononCuda => "phonon-cuda",
        ModelKind::Linnet => "linnet",
    };
    let (mut stt, stt_label) = ears_suites::tts_stt_engine()?;
    let mut backend = kind.backend();
    backend
        .load()
        .map_err(|e| Skip::new(format!("load {tts_label} TTS: {e}")))?;
    let mut pairs: Vec<(String, String)> = Vec::with_capacity(SENTENCES.len());
    for sentence in SENTENCES {
        let audio = lupa_voice::synthesize_16k(backend.as_mut(), sentence)
            .map_err(|e| Skip::new(format!("synthesize {sentence:?}: {e}")))?;
        let hypothesis = stt
            .transcribe(&audio)
            .map_err(|e| Skip::new(format!("transcribe {sentence:?}: {e}")))?;
        pairs.push(((*sentence).to_string(), hypothesis));
    }
    let refs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(reference, hypothesis)| (reference.as_str(), hypothesis.as_str()))
        .collect();
    let wer = metrics::corpus_wer(&refs) * 100.0;
    let mut out = SuiteOutput::new(SENTENCES.len());
    out.push(
        "tts.roundtrip_wer",
        wer,
        SENTENCES.len(),
        Some(format!("tts={tts_label} stt={stt_label}")),
    );
    Ok(out)
}
