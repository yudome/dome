use std::io::Cursor;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use hound::{SampleFormat, WavReader, WavSpec, WavWriter};

pub const RATE: u32 = 16_000;
pub const CHUNK: usize = 640;

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }

    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[(self.next_u64() as usize) % items.len()]
    }
}

pub fn read_wav_bytes(bytes: &[u8]) -> Result<Vec<f32>, String> {
    let mut reader = WavReader::new(Cursor::new(bytes)).map_err(|e| format!("wav: {e}"))?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    let samples: Vec<f32> = match spec.sample_format {
        SampleFormat::Float => reader
            .samples::<f32>()
            .map(|sample| sample.map_err(|e| format!("wav sample: {e}")))
            .collect::<Result<_, _>>()?,
        SampleFormat::Int => match spec.bits_per_sample {
            8 => {
                let scale = 1.0 / 128.0;
                reader
                    .samples::<i8>()
                    .map(|sample| sample.map(|s| s as f32 * scale).map_err(|e| format!("wav sample: {e}")))
                    .collect::<Result<_, _>>()?
            }
            16 => {
                let scale = 1.0 / 32768.0;
                reader
                    .samples::<i16>()
                    .map(|sample| sample.map(|s| s as f32 * scale).map_err(|e| format!("wav sample: {e}")))
                    .collect::<Result<_, _>>()?
            }
            bits => {
                let scale = 1.0 / (1i64 << (bits - 1)) as f32;
                reader
                    .samples::<i32>()
                    .map(|sample| sample.map(|s| s as f32 * scale).map_err(|e| format!("wav sample: {e}")))
                    .collect::<Result<_, _>>()?
            }
        },
    };
    let mono: Vec<f32> = if channels > 1 {
        samples
            .chunks(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect()
    } else {
        samples
    };
    if spec.sample_rate == RATE {
        Ok(mono)
    } else {
        lupa_ears::resample::to_16k(&mono, spec.sample_rate).map_err(|e| e.to_string())
    }
}

pub fn read_wav(path: &Path) -> Result<Vec<f32>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    read_wav_bytes(&bytes)
}

pub fn write_wav(path: &Path, samples: &[f32]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let spec = WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(path, spec).map_err(|e| format!("{}: {e}", path.display()))?;
    for &sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
        writer.write_sample(value).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    writer.finalize().map_err(|e| format!("{}: {e}", path.display()))
}

pub fn decode_file(path: &Path) -> Result<Vec<f32>, String> {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "f32le", "-ac", "1", "-ar", "16000", "-"])
        .output()
        .map_err(|e| format!("ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "ffmpeg {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect())
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn espeak(text: &str, voice: &str, speed: u32, pitch: u32) -> Result<Vec<f32>, String> {
    let path = std::env::temp_dir().join(format!(
        "lupa-eval-espeak-{}-{}.wav",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let output = Command::new("espeak-ng")
        .args([
            "-v",
            voice,
            "-s",
            &speed.to_string(),
            "-p",
            &pitch.to_string(),
            "-w",
        ])
        .arg(&path)
        .arg(text)
        .output()
        .map_err(|e| format!("espeak-ng: {e}"))?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&path);
        return Err(format!(
            "espeak-ng failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let samples = read_wav(&path);
    let _ = std::fs::remove_file(&path);
    samples
}

pub fn silence(seconds: f64) -> Vec<f32> {
    vec![0.0; (seconds * RATE as f64).round() as usize]
}

pub fn rms(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum / samples.len() as f64).sqrt()
}

pub fn mix_noise(speech: &[f32], noise: &[f32], snr_db: f64) -> Vec<f32> {
    if noise.is_empty() {
        return speech.to_vec();
    }
    let speech_rms = rms(speech);
    let noise_rms = rms(noise);
    if speech_rms == 0.0 || noise_rms == 0.0 {
        return speech.to_vec();
    }
    let scale = speech_rms / (10f64.powf(snr_db / 20.0) * noise_rms);
    speech
        .iter()
        .enumerate()
        .map(|(index, &sample)| {
            let background = noise[index % noise.len()] as f64 * scale;
            (sample as f64 + background).clamp(-1.0, 1.0) as f32
        })
        .collect()
}

pub fn concat(parts: &[&[f32]]) -> Vec<f32> {
    let total: usize = parts.iter().map(|part| part.len()).sum();
    let mut out = Vec::with_capacity(total);
    for part in parts {
        out.extend_from_slice(part);
    }
    out
}
