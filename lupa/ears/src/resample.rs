use resampler::{Attenuation, Latency, ResamplerFir, SampleRate};

use crate::error::EarsError;

const OUT_RATE: u32 = 16_000;

enum Inner {
    Passthrough,
    Fir {
        fir: ResamplerFir,
        buf: Vec<f32>,
    },
    Nearest {
        ratio: f64,
        acc: f64,
    },
}

pub struct Resampler {
    inner: Inner,
}

impl Resampler {
    pub fn new(input_rate: u32, output_rate: u32) -> Self {
        if input_rate == output_rate {
            return Self {
                inner: Inner::Passthrough,
            };
        }
        if let (Some(from), Some(to)) = (sample_rate(input_rate), sample_rate(output_rate)) {
            let fir = ResamplerFir::new(1, from, to, Latency::Sample64, Attenuation::Db90);
            let buf = vec![0.0f32; fir.buffer_size_output()];
            return Self {
                inner: Inner::Fir { fir, buf },
            };
        }
        Self {
            inner: Inner::Nearest {
                ratio: f64::from(input_rate) / f64::from(output_rate),
                acc: 0.0,
            },
        }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) -> Result<(), EarsError> {
        match &mut self.inner {
            Inner::Passthrough => out.extend_from_slice(input),
            Inner::Fir { fir, buf } => {
                let mut pos = 0usize;
                while pos < input.len() {
                    let (consumed, produced) = fir
                        .resample(&input[pos..], buf)
                        .map_err(|e| EarsError::Audio(format!("resample: {e:?}")))?;
                    out.extend_from_slice(&buf[..produced]);
                    pos += consumed;
                    if consumed == 0 && produced == 0 {
                        break;
                    }
                }
            }
            Inner::Nearest { ratio, acc } => {
                for &sample in input {
                    *acc += 1.0;
                    while *acc >= *ratio {
                        *acc -= *ratio;
                        out.push(sample);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn output_rate(&self) -> u32 {
        OUT_RATE
    }
}

fn sample_rate(hz: u32) -> Option<SampleRate> {
    Some(match hz {
        16_000 => SampleRate::Hz16000,
        22_050 => SampleRate::Hz22050,
        32_000 => SampleRate::Hz32000,
        44_100 => SampleRate::Hz44100,
        48_000 => SampleRate::Hz48000,
        88_200 => SampleRate::Hz88200,
        96_000 => SampleRate::Hz96000,
        176_400 => SampleRate::Hz176400,
        192_000 => SampleRate::Hz192000,
        384_000 => SampleRate::Hz384000,
        _ => return None,
    })
}

pub fn to_16k(input: &[f32], rate: u32) -> Result<Vec<f32>, EarsError> {
    if rate == OUT_RATE {
        return Ok(input.to_vec());
    }
    let mut resampler = Resampler::new(rate, OUT_RATE);
    let mut out = Vec::new();
    resampler.process(input, &mut out)?;
    let expected = (input.len() as u64 * u64::from(OUT_RATE) / u64::from(rate)) as usize;
    let zeros = vec![0.0f32; 2048];
    resampler.process(&zeros, &mut out)?;
    out.truncate(expected);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downsamples_48k_to_16k() {
        let input: Vec<f32> = (0..4800)
            .map(|i| (i as f32 * 0.05).sin())
            .collect();
        let out = to_16k(&input, 48_000).unwrap();
        assert_eq!(out.len(), 1600);
        assert!(out.iter().any(|v| v.abs() > 0.2));
    }

    #[test]
    fn passthrough_at_16k() {
        let input = vec![0.1, -0.2, 0.3];
        assert_eq!(to_16k(&input, 16_000).unwrap(), input);
    }

    #[test]
    fn nearest_fallback_for_unusual_rate() {
        let input: Vec<f32> = (0..8000).map(|i| i as f32).collect();
        let out = to_16k(&input, 8000).unwrap();
        assert_eq!(out.len(), 16_000);
        assert!(out[0] == 0.0);
    }
}
