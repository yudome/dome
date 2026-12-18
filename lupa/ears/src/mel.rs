use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

const SAMPLE_RATE: f32 = 16_000.0;
const N_FFT: usize = 400;
const HOP: usize = 160;
const N_MELS: usize = 80;
const N_FREQ: usize = N_FFT / 2 + 1;
const N_SAMPLES: usize = 8 * 16_000;
const N_FRAMES: usize = N_SAMPLES / HOP;
const PAD: usize = N_FFT / 2;

pub struct WhisperMel {
    window: Vec<f32>,
    filters: Vec<Vec<(usize, f32)>>,
    fft: Arc<dyn Fft<f32>>,
}

impl WhisperMel {
    pub fn new() -> Self {
        let step = (2.0 * std::f64::consts::PI / N_FFT as f64) as f32;
        let window: Vec<f32> = (0..N_FFT)
            .map(|n| 0.5 - 0.5 * (step * n as f32).cos())
            .collect();
        let filters = mel_filters();
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(N_FFT);
        Self {
            window,
            filters,
            fft,
        }
    }

    pub fn features(&self, samples: &[f32]) -> Vec<f32> {
        let audio = normalized_audio(samples);
        let mut padded = vec![0.0f32; N_SAMPLES + 2 * PAD];
        for i in 0..PAD {
            padded[i] = audio[PAD - i];
            padded[PAD + N_SAMPLES + i] = audio[N_SAMPLES - 2 - i];
        }
        padded[PAD..PAD + N_SAMPLES].copy_from_slice(&audio);

        let mut power = vec![0.0f32; N_MELS * N_FRAMES];
        let mut buffer = vec![Complex32::new(0.0, 0.0); N_FFT];
        let mut frame_power = vec![0.0f32; N_FREQ];
        for frame in 0..N_FRAMES {
            let start = frame * HOP;
            for n in 0..N_FFT {
                buffer[n] = Complex32::new(padded[start + n] * self.window[n], 0.0);
            }
            self.fft.process(&mut buffer);
            for k in 0..N_FREQ {
                let c = buffer[k];
                frame_power[k] = c.re * c.re + c.im * c.im;
            }
            for m in 0..N_MELS {
                let mut sum = 0.0f32;
                for &(k, weight) in &self.filters[m] {
                    sum += weight * frame_power[k];
                }
                power[m * N_FRAMES + frame] = sum;
            }
        }

        let mut max_log = f32::NEG_INFINITY;
        for value in &mut power {
            *value = value.max(1e-10).log10();
            if *value > max_log {
                max_log = *value;
            }
        }
        let floor = max_log - 8.0;
        for value in &mut power {
            *value = (value.max(floor) + 4.0) / 4.0;
        }
        power
    }
}

impl Default for WhisperMel {
    fn default() -> Self {
        Self::new()
    }
}

fn normalized_audio(samples: &[f32]) -> Vec<f32> {
    let mut audio = vec![0.0f32; N_SAMPLES];
    if samples.len() >= N_SAMPLES {
        audio.copy_from_slice(&samples[samples.len() - N_SAMPLES..]);
    } else {
        audio[N_SAMPLES - samples.len()..].copy_from_slice(samples);
    }
    let mean64 = audio.iter().map(|&value| f64::from(value)).sum::<f64>() / N_SAMPLES as f64;
    let mean = mean64 as f32;
    let variance = (audio
        .iter()
        .map(|&value| {
            let delta = f64::from(value) - mean64;
            delta * delta
        })
        .sum::<f64>()
        / N_SAMPLES as f64) as f32;
    let denom = (variance + 1e-7f32).sqrt();
    for value in &mut audio {
        *value = (*value - mean) / denom;
    }
    audio
}

fn hz_to_mel(hz: f64) -> f64 {
    if hz < 1000.0 {
        hz * 3.0 / 200.0
    } else {
        15.0 + (hz / 1000.0).ln() / (6.4f64.ln() / 27.0)
    }
}

fn mel_to_hz(mel: f64) -> f64 {
    if mel < 15.0 {
        mel * 200.0 / 3.0
    } else {
        1000.0 * ((mel - 15.0) * (6.4f64.ln() / 27.0)).exp()
    }
}

fn mel_filters() -> Vec<Vec<(usize, f32)>> {
    let max_mel = hz_to_mel(8000.0);
    let points: Vec<f64> = (0..=N_MELS + 1)
        .map(|i| max_mel * i as f64 / (N_MELS + 1) as f64)
        .collect();
    let freqs: Vec<f64> = points.iter().map(|&m| mel_to_hz(m)).collect();
    let mut filters = Vec::with_capacity(N_MELS);
    let bin_hz = SAMPLE_RATE as f64 / N_FFT as f64;
    for m in 0..N_MELS {
        let left = freqs[m];
        let center = freqs[m + 1];
        let right = freqs[m + 2];
        let norm = 2.0 / (right - left);
        let mut row = Vec::new();
        for k in 0..N_FREQ {
            let freq = k as f64 * bin_hz;
            let weight = if freq > left && freq <= center {
                (freq - left) / (center - left)
            } else if freq > center && freq < right {
                (right - freq) / (right - center)
            } else {
                0.0
            };
            if weight > 0.0 {
                row.push((k, (weight * norm) as f32));
            }
        }
        filters.push(row);
    }
    filters
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_padded_eight_second_window() {
        let samples = vec![1.0f32; 16_000];
        let audio = normalized_audio(&samples);
        assert_eq!(audio.len(), N_SAMPLES);
        let mean = audio.iter().map(|&value| f64::from(value)).sum::<f64>() / N_SAMPLES as f64;
        let variance = audio
            .iter()
            .map(|&value| {
                let delta = f64::from(value) - mean;
                delta * delta
            })
            .sum::<f64>()
            / N_SAMPLES as f64;
        assert!(mean.abs() < 1e-5, "mean={mean}");
        assert!((variance - 1.0).abs() < 1e-4, "variance={variance}");
        let active = 1.0f64 / 8.0;
        let std = (active * (1.0 - active) + 1e-7).sqrt();
        let padded_value = -active / std;
        let loud_value = (1.0 - active) / std;
        assert!((f64::from(audio[0]) - padded_value).abs() < 1e-4, "padded={}", audio[0]);
        assert!((f64::from(audio[N_SAMPLES - 1]) - loud_value).abs() < 1e-4, "loud={}", audio[N_SAMPLES - 1]);
    }
}
