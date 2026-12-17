use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::resample::to_16k;

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub const RATE: u32 = 16_000;

pub fn silence(seconds: f32) -> Vec<f32> {
    vec![0.0f32; (seconds * RATE as f32) as usize]
}

pub fn espeak(text: &str) -> Vec<f32> {
    espeak_rate(text, 145)
}

pub fn espeak_rate(text: &str, speed: u32) -> Vec<f32> {
    let path = temp_wav();
    let status = Command::new("espeak-ng")
        .args(["-v", "en-us", "-s", &speed.to_string(), "-w"])
        .arg(&path)
        .arg(text)
        .status()
        .expect("espeak-ng binary");
    assert!(status.success(), "espeak-ng failed");
    let wave = read_wav_16k(&path);
    let _ = fs::remove_file(&path);
    wave
}

pub fn read_wav_16k(path: &Path) -> Vec<f32> {
    let mut reader = hound::WavReader::open(path).expect("open wav");
    let spec = reader.spec();
    let channels = spec.channels as usize;
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .map(|s| s.expect("sample"))
            .collect(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1i32 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.expect("sample") as f32 * scale)
                .collect()
        }
    };
    let mono: Vec<f32> = if channels > 1 {
        samples
            .chunks(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect()
    } else {
        samples
    };
    to_16k(&mono, spec.sample_rate).expect("resample")
}

pub fn temp_wav() -> std::path::PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("lupa-ears-{}-{id}.wav", std::process::id()))
}

pub fn concat(parts: &[&[f32]]) -> Vec<f32> {
    let mut out = Vec::new();
    for part in parts {
        out.extend_from_slice(part);
    }
    out
}

pub fn read_audio_16k(path: &Path) -> Vec<f32> {
    if path.extension().and_then(|e| e.to_str()) == Some("wav") {
        return read_wav_16k(path);
    }
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "f32le", "-ar", "16000", "-ac", "1", "-"])
        .output()
        .expect("ffmpeg");
    assert!(output.status.success(), "ffmpeg failed for {}", path.display());
    output
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}
