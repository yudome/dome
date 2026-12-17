use std::os::fd::IntoRawFd;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, StreamConfig};
use lupa_core::clock::now_ns;
use lupa_core::ring::{Consumer, Producer, Ring};
use rustix::io::dup;

use crate::error::EarsError;
use crate::resample::Resampler;

pub const SAMPLE_RATE: u32 = 16_000;
pub const CHUNK_SAMPLES: usize = 640;
pub const CHUNK_NS: u64 = 40_000_000;

#[derive(Clone, Copy)]
pub struct AudioChunk {
    pub t_ns: u64,
    pub samples: [f32; CHUNK_SAMPLES],
}

pub struct Capture {
    _stream: cpal::Stream,
}

impl Capture {
    pub fn start() -> Result<(Self, Consumer<AudioChunk>), EarsError> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| EarsError::Audio("no default input device".into()))?;
        let supported = device
            .default_input_config()
            .map_err(|e| EarsError::Audio(format!("default input config: {e}")))?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.config();

        let ring = Ring::<AudioChunk>::create(64)?;
        let shm = dup(ring.shm_fd())
            .map_err(|e| EarsError::Audio(format!("dup shm: {e}")))?
            .into_raw_fd();
        let event = dup(ring.event_fd())
            .map_err(|e| EarsError::Audio(format!("dup event: {e}")))?
            .into_raw_fd();
        let consumer = unsafe { Ring::<AudioChunk>::from_raw_fds(shm, event) }?.into_consumer();
        let producer = ring.into_producer();

        let stream = match format {
            SampleFormat::F32 => build_stream::<f32>(&device, &config, producer)?,
            SampleFormat::I16 => build_stream::<i16>(&device, &config, producer)?,
            SampleFormat::U16 => build_stream::<u16>(&device, &config, producer)?,
            SampleFormat::I32 => build_stream::<i32>(&device, &config, producer)?,
            SampleFormat::F64 => build_stream::<f64>(&device, &config, producer)?,
            other => {
                return Err(EarsError::Audio(format!(
                    "unsupported sample format: {other:?}"
                )));
            }
        };
        stream
            .play()
            .map_err(|e| EarsError::Audio(format!("play stream: {e}")))?;
        Ok((Self { _stream: stream }, consumer))
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut producer: Producer<AudioChunk>,
) -> Result<cpal::Stream, EarsError>
where
    T: SizedSample + Sample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels).max(1);
    let input_rate: u32 = config.sample_rate;
    let mut resampler = Resampler::new(input_rate, SAMPLE_RATE);
    let mut mono = vec![0.0f32; 4096];
    let mut resampled = Vec::with_capacity(16_384);
    let mut pending = [0.0f32; CHUNK_SAMPLES];
    let mut filled = 0usize;
    let start_ns = now_ns();
    let mut produced_samples = 0u64;
    let mut rt_done = false;

    device
        .build_input_stream::<T, _, _>(
            *config,
            move |data: &[T], _| {
                if !rt_done {
                    rt_done = true;
                    raise_rt_priority();
                }
                let block_samples = mono.len() * channels;
                for block in data.chunks(block_samples) {
                    let frames = block.len() / channels;
                    if frames == 0 {
                        continue;
                    }
                    let scale = 1.0 / channels as f32;
                    for (frame_index, frame) in block.chunks_exact(channels).enumerate() {
                        let mut sum = 0.0f32;
                        for &sample in frame {
                            sum += sample.to_sample::<f32>();
                        }
                        mono[frame_index] = sum * scale;
                    }
                    resampled.clear();
                    if resampler.process(&mono[..frames], &mut resampled).is_err() {
                        continue;
                    }
                    for &sample in &resampled {
                        pending[filled] = sample;
                        filled += 1;
                        if filled == CHUNK_SAMPLES {
                            let t_ns = start_ns + produced_samples * 1_000_000_000 / 16_000;
                            produced_samples += CHUNK_SAMPLES as u64;
                            let chunk = AudioChunk {
                                t_ns,
                                samples: pending,
                            };
                            if producer.push(chunk) {
                                producer.notify();
                            }
                            filled = 0;
                        }
                    }
                }
            },
            move |_error| {},
            None,
        )
        .map_err(|e| EarsError::Audio(format!("build input stream: {e}")))
}

#[cfg(target_os = "linux")]
fn raise_rt_priority() {
    let param = libc::sched_param { sched_priority: 80 };
    unsafe {
        libc::sched_setscheduler(0, libc::SCHED_FIFO, &param);
    }
}

#[cfg(not(target_os = "linux"))]
fn raise_rt_priority() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_is_copy_and_sized() {
        assert_eq!(std::mem::size_of::<AudioChunk>(), 8 + 640 * 4);
        let chunk = AudioChunk {
            t_ns: 5,
            samples: [0.5; CHUNK_SAMPLES],
        };
        let copy = chunk;
        assert_eq!(chunk.t_ns, copy.t_ns);
    }
}
