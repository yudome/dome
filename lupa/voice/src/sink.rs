use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, FromSample, SampleFormat, SizedSample, StreamConfig, SupportedBufferSize};

use crate::resample::Linear;
use crate::ring::Ring;
use crate::{Error, Result};

pub trait Sink: Send + Sync {
    fn generation(&self) -> u64;
    fn push(&self, pcm: &[f32], generation: u64);
    fn cut(&self);
    fn on_drained(&self, _generation: u64, done: Box<dyn FnOnce() + Send + 'static>) {
        done();
    }
}

struct Resample {
    linear: Linear,
    channels: usize,
    out: Vec<f32>,
}

pub struct CpalSink {
    ring: Arc<Ring>,
    resample: Mutex<Resample>,
    _stream: cpal::Stream,
}

impl CpalSink {
    pub fn open(src_rate: u32) -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| Error::new("no default audio output device"))?;
        let supported = device
            .default_output_config()
            .map_err(|e| Error::new(e.to_string()))?;
        let format = supported.sample_format();
        let mut config = supported.config();
        config.buffer_size = buffer_size(&config, supported.buffer_size());
        let rate = config.sample_rate;
        let channels = config.channels as usize;
        let ring = Arc::new(Ring::new(rate as usize * channels * 500 / 1000));
        let seen = ring.generation();
        let stream = match format {
            SampleFormat::F32 => build_stream::<f32>(&device, &config, ring.clone(), seen)?,
            SampleFormat::I16 => build_stream::<i16>(&device, &config, ring.clone(), seen)?,
            SampleFormat::U16 => build_stream::<u16>(&device, &config, ring.clone(), seen)?,
            other => {
                return Err(Error::new(format!(
                    "unsupported output sample format {other:?}"
                )));
            }
        };
        Ok(Self {
            ring,
            resample: Mutex::new(Resample {
                linear: Linear::new(src_rate, rate),
                channels,
                out: Vec::new(),
            }),
            _stream: stream,
        })
    }
}

impl Sink for CpalSink {
    fn generation(&self) -> u64 {
        self.ring.generation()
    }

    fn push(&self, pcm: &[f32], generation: u64) {
        if self.ring.generation() != generation {
            return;
        }
        let out = {
            let mut rs = self.resample.lock().unwrap();
            let channels = rs.channels;
            let mut out = std::mem::take(&mut rs.out);
            out.clear();
            for &cur in pcm {
                rs.linear.feed(cur, |v| {
                    for _ in 0..channels {
                        out.push(v);
                    }
                });
            }
            out
        };
        self.ring.push(&out, generation);
        self.resample.lock().unwrap().out = out;
    }

    fn cut(&self) {
        self.ring.cut();
    }

    fn on_drained(&self, generation: u64, done: Box<dyn FnOnce() + Send + 'static>) {
        self.ring.on_drained(generation, done);
    }
}

fn buffer_size(config: &StreamConfig, supported: &SupportedBufferSize) -> BufferSize {
    let target = (config.sample_rate / 100).max(64);
    match supported {
        SupportedBufferSize::Range { min, max } => BufferSize::Fixed(target.clamp(*min, *max)),
        SupportedBufferSize::Unknown => BufferSize::Default,
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    ring: Arc<Ring>,
    seen: u64,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let mut seen = seen;
    let mut scratch: Vec<f32> = Vec::new();
    let stream = device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                if scratch.len() < data.len() {
                    scratch.resize(data.len(), 0.0);
                }
                let buf = &mut scratch[..data.len()];
                ring.pull(buf, &mut seen);
                for (slot, &s) in data.iter_mut().zip(buf.iter()) {
                    *slot = T::from_sample(s);
                }
            },
            |e| eprintln!("lupa-voice output stream error: {e}"),
            None,
        )
        .map_err(|e| Error::new(e.to_string()))?;
    stream.play().map_err(|e| Error::new(e.to_string()))?;
    Ok(stream)
}
