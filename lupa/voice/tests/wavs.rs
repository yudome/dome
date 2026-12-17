mod common;

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use common::build;
use lupa_voice::synthesize;

const SENTENCES: [&str; 15] = [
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

fn write_wav(path: &Path, samples: &[f32], rate: u32) -> std::io::Result<()> {
    let data_len = (samples.len() * 2) as u32;
    let mut buf = Vec::with_capacity(44 + samples.len() * 2);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_len).to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&rate.to_le_bytes());
    buf.extend_from_slice(&(rate * 2).to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        buf.extend_from_slice(&v.to_le_bytes());
    }
    File::create(path)?.write_all(&buf)
}

#[test]
#[ignore = "needs TTS models; writes 16 kHz wavs for roundtrip WER"]
fn write_tts_wavs() {
    let specs = std::env::var("LUPA_TTS_BACKENDS").unwrap_or_else(|_| "phonon,linnet".into());
    let out = std::env::var("LUPA_TTS_WAV_DIR")
        .unwrap_or_else(|_| "/tmp/opencode/tts-wavs".to_string());
    let out = Path::new(&out);
    for spec in specs.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let dir = out.join(spec);
        fs::create_dir_all(&dir).unwrap();
        let mut backend = build(spec);
        let mut refs = Vec::new();
        for (i, sentence) in SENTENCES.iter().enumerate() {
            let pcm = synthesize(backend.as_mut(), sentence).unwrap();
            let p16 = pcm.to_16k();
            let path = dir.join(format!("{i:02}.wav"));
            write_wav(&path, &p16, 16_000).unwrap();
            refs.push(format!("{i:02}\t{sentence}"));
            println!(
                "[{spec}] {i:02} dur_ms={:.0} samples_16k={}",
                p16.len() as f64 * 1000.0 / 16_000.0,
                p16.len()
            );
        }
        fs::write(dir.join("refs.tsv"), refs.join("\n") + "\n").unwrap();
        println!("[{spec}] wrote {} wavs to {}", SENTENCES.len(), dir.display());
    }
}
