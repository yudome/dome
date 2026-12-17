use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lupa_voice::{Backend, Linnet, Sink, Tts, Voice, VoiceEvent};

use crate::recorder::Recorder;
use crate::runner::Bench;

const CUT_SAMPLES: usize = 20;
const TTFB_SAMPLES: usize = 8;
const NON_SILENT_RMS: f32 = 0.001;
const CHUNK: [f32; 240] = [0.25; 240];
const TEXT: &str = "Open settings.";
const LINNET_FILES: [&str; 3] = [
    "linnet-en-35m.fp16.safetensors",
    "tokenizer.model",
    "voices/linnet-en-f1.npy",
];

struct CutBackend;

impl Backend for CutBackend {
    fn sample_rate(&self) -> u32 {
        24_000
    }

    fn load(&mut self) -> lupa_voice::Result<()> {
        Ok(())
    }

    fn unload(&mut self) {}

    fn synthesize(
        &mut self,
        _text: &str,
        cancel: &dyn Fn() -> bool,
        on_pcm: &mut dyn FnMut(&[f32]) -> bool,
    ) -> lupa_voice::Result<()> {
        loop {
            if cancel() || !on_pcm(&CHUNK) {
                break;
            }
        }
        Ok(())
    }
}

struct CutSink {
    generation: AtomicU64,
    silent_at: Mutex<Option<Instant>>,
}

impl CutSink {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            generation: AtomicU64::new(0),
            silent_at: Mutex::new(None),
        })
    }

    fn reset(&self) {
        *self.silent_at.lock().unwrap() = None;
    }

    fn silence_ms(&self, started: Instant) -> f64 {
        self.silent_at
            .lock()
            .unwrap()
            .map(|at| at.saturating_duration_since(started).as_secs_f64() * 1e3)
            .unwrap_or(0.0)
    }
}

impl Sink for CutSink {
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn push(&self, _pcm: &[f32], _generation: u64) {}

    fn cut(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        *self.silent_at.lock().unwrap() = Some(Instant::now());
    }
}

fn wait_for(
    events: &Receiver<VoiceEvent>,
    timeout: Duration,
    mut accept: impl FnMut(VoiceEvent) -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return false;
        };
        match events.recv_timeout(remaining) {
            Ok(event) if accept(event) => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
}

pub struct VoiceCut;

impl Bench for VoiceCut {
    fn id(&self) -> &'static str {
        "voice.barge_in_cut"
    }

    fn run(&self, recorder: &mut Recorder) {
        let sink = CutSink::new();
        let voice = Voice::new(Box::new(CutBackend), sink.clone());
        if voice.warm().is_err() {
            return;
        }
        let events = voice.subscribe();
        for _ in 0..CUT_SAMPLES {
            sink.reset();
            let (tx, rx) = mpsc::channel();
            if tx.send("keep talking,".to_string()).is_err() {
                return;
            }
            if voice.speak(rx).is_err() {
                return;
            }
            let started = wait_for(&events, Duration::from_secs(2), |event| {
                matches!(event, VoiceEvent::SpeakingStarted { .. })
            });
            if !started {
                return;
            }
            let cut_started = Instant::now();
            voice.cut();
            let done = wait_for(&events, Duration::from_secs(2), |event| {
                matches!(event, VoiceEvent::SpeakingDone { cut: true, .. })
            });
            if !done {
                return;
            }
            let elapsed = cut_started.elapsed().as_secs_f64() * 1e3;
            let silence = sink.silence_ms(cut_started);
            recorder.record(elapsed.max(silence));
            drop(tx);
        }
    }
}

struct FirstPushSink {
    generation: AtomicU64,
    first: Mutex<Option<Instant>>,
}

impl FirstPushSink {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            generation: AtomicU64::new(0),
            first: Mutex::new(None),
        })
    }

    fn arm(&self) {
        *self.first.lock().unwrap() = None;
    }

    fn wait_first(&self, timeout: Duration) -> Option<Instant> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(at) = *self.first.lock().unwrap() {
                return Some(at);
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_micros(200));
        }
    }
}

impl Sink for FirstPushSink {
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn push(&self, pcm: &[f32], generation: u64) {
        if self.generation.load(Ordering::Acquire) != generation || chunk_rms(pcm) <= NON_SILENT_RMS {
            return;
        }
        let mut first = self.first.lock().unwrap();
        if first.is_none() {
            *first = Some(Instant::now());
        }
    }

    fn cut(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

fn chunk_rms(pcm: &[f32]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    (pcm.iter().map(|sample| sample * sample).sum::<f32>() / pcm.len() as f32).sqrt()
}

fn missing_linnet() -> Option<String> {
    let dir = Linnet::default_dir();
    for name in LINNET_FILES {
        let path = dir.join(name);
        if !path.is_file() {
            return Some(format!("missing linnet model: {}", path.display()));
        }
    }
    None
}

pub struct VoiceTtfb;

impl Bench for VoiceTtfb {
    fn id(&self) -> &'static str {
        "voice.stop_to_audio"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_linnet()
    }

    fn run(&self, recorder: &mut Recorder) {
        let sink = FirstPushSink::new();
        let backend = Linnet::new(Linnet::default_dir());
        let voice = Voice::new(Box::new(backend), sink.clone());
        if voice.warm().is_err() {
            return;
        }
        let events = voice.subscribe();
        for _ in 0..TTFB_SAMPLES {
            sink.arm();
            let (tx, rx) = mpsc::channel();
            let started = Instant::now();
            if tx.send(TEXT.to_string()).is_err() {
                return;
            }
            drop(tx);
            if voice.speak(rx).is_err() {
                return;
            }
            let Some(first) = sink.wait_first(Duration::from_secs(5)) else {
                return;
            };
            recorder.record(first.saturating_duration_since(started).as_secs_f64() * 1e3);
            let done = wait_for(&events, Duration::from_secs(10), |event| {
                matches!(event, VoiceEvent::SpeakingDone { .. })
            });
            if !done {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rms_floor_rejects_silence_and_accepts_speech() {
        assert_eq!(chunk_rms(&[]), 0.0);
        assert!(chunk_rms(&vec![0.0f32; 480]) <= NON_SILENT_RMS);
        assert!(chunk_rms(&vec![0.0001f32; 480]) <= NON_SILENT_RMS);
        let speech: Vec<f32> = (0..480)
            .map(|i| 0.2 * (i as f32 * 0.1).sin())
            .collect();
        assert!(chunk_rms(&speech) > NON_SILENT_RMS);
    }
}
