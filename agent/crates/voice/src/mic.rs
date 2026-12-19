use anyhow::Result;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, Mutex, mpsc};

pub struct Mic { buf: Arc<Mutex<Vec<f32>>>, stop: mpsc::Sender<()> }

impl Mic {
    pub fn start() -> Result<Self> {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let (stop, rx) = mpsc::channel::<()>();
        let (ready_tx, ready) = mpsc::channel::<Result<()>>();
        let b = buf.clone();
        std::thread::spawn(move || {
            let run = || -> Result<cpal::Stream> {
                let dev = cpal::default_host().default_input_device().ok_or_else(|| anyhow::anyhow!("no microphone"))?;
                let cfg = dev.default_input_config()?;
                let (ch, rate) = (cfg.channels() as usize, cfg.sample_rate());
                let s = dev.build_input_stream(cfg.into(), move |d: &[f32], _: &cpal::InputCallbackInfo| {
                    b.lock().unwrap().extend(crate::resample(d, ch, rate));
                }, |e| eprintln!("mic: {e}"), None)?;
                s.play()?;
                Ok(s)
            };
            match run() {
                Ok(s) => { let _ = ready_tx.send(Ok(())); let _ = rx.recv(); drop(s) }
                Err(e) => { let _ = ready_tx.send(Err(e)); }
            }
        });
        ready.recv()??;
        Ok(Mic { buf, stop })
    }

    pub fn samples(&self) -> Vec<f32> { self.buf.lock().unwrap().clone() }

    pub fn tail(&self, n: usize) -> Vec<f32> { let b = self.buf.lock().unwrap(); b[b.len().saturating_sub(n)..].to_vec() }

    pub fn stop(self) -> Vec<f32> { let _ = self.stop.send(()); std::mem::take(&mut *self.buf.lock().unwrap()) }
}
