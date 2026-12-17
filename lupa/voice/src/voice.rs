use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::levels::{Bands, Levels};
use crate::split::Splitter;
use crate::{Backend, Error, Result, Sink, TextStream, Tts};

const TEXT_POLL: Duration = Duration::from_millis(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceEvent {
    SpeakingStarted { id: u64 },
    SpeakingDone { id: u64, cut: bool },
}

struct Active {
    id: u64,
    started: bool,
}

struct HubInner {
    subscribers: Vec<SyncSender<VoiceEvent>>,
    next_id: u64,
    active: Option<Active>,
}

struct Hub {
    inner: Mutex<HubInner>,
    cond: Condvar,
}

impl Hub {
    fn new() -> Self {
        Self {
            inner: Mutex::new(HubInner {
                subscribers: Vec::new(),
                next_id: 1,
                active: None,
            }),
            cond: Condvar::new(),
        }
    }

    fn subscribe(&self) -> Receiver<VoiceEvent> {
        let (tx, rx) = mpsc::sync_channel(64);
        self.inner.lock().unwrap().subscribers.push(tx);
        rx
    }

    fn next_id(&self) -> u64 {
        let mut g = self.inner.lock().unwrap();
        let id = g.next_id;
        g.next_id = id.wrapping_add(1);
        id
    }

    fn begin(&self, id: u64) {
        self.inner.lock().unwrap().active = Some(Active {
            id,
            started: false,
        });
    }

    fn started(&self, id: u64) -> bool {
        let mut g = self.inner.lock().unwrap();
        let Some(active) = g.active.as_mut().filter(|a| a.id == id) else {
            return false;
        };
        if !active.started {
            active.started = true;
            Self::emit(&mut g, VoiceEvent::SpeakingStarted { id });
        }
        true
    }

    fn is_active(&self, id: u64) -> bool {
        self.inner
            .lock()
            .unwrap()
            .active
            .as_ref()
            .is_some_and(|a| a.id == id)
    }

    fn finish(&self, id: u64, cut: bool) {
        let mut g = self.inner.lock().unwrap();
        if g.active.as_ref().is_some_and(|a| a.id == id) {
            g.active = None;
            Self::emit(&mut g, VoiceEvent::SpeakingDone { id, cut });
            self.cond.notify_all();
        }
    }

    fn cancel_pending(&self, id: u64) {
        let mut g = self.inner.lock().unwrap();
        Self::emit(&mut g, VoiceEvent::SpeakingDone { id, cut: true });
    }

    fn cut(&self) {
        let mut g = self.inner.lock().unwrap();
        if let Some(active) = g.active.take() {
            Self::emit(&mut g, VoiceEvent::SpeakingDone { id: active.id, cut: true });
        }
        self.cond.notify_all();
    }

    fn wait_done(&self, id: u64) {
        let mut g = self.inner.lock().unwrap();
        while g.active.as_ref().is_some_and(|a| a.id == id) {
            g = self.cond.wait(g).unwrap();
        }
    }

    fn emit(g: &mut HubInner, event: VoiceEvent) {
        g.subscribers.retain(|tx| match tx.try_send(event) {
            Ok(()) | Err(mpsc::TrySendError::Full(_)) => true,
            Err(mpsc::TrySendError::Disconnected(_)) => false,
        });
    }
}

enum Cmd {
    Speak(TextStream, u64, u64),
    Warm(SyncSender<Result<()>>),
    Unload(SyncSender<()>),
}

pub struct Voice {
    tx: Option<Sender<Cmd>>,
    epoch: Arc<AtomicU64>,
    levels: Arc<Levels>,
    loaded: Arc<AtomicBool>,
    error: Arc<Mutex<Option<Error>>>,
    sink: Arc<dyn Sink>,
    hub: Arc<Hub>,
    join: Option<JoinHandle<()>>,
}

struct Worker {
    backend: Box<dyn Backend>,
    sink: Arc<dyn Sink>,
    levels: Arc<Levels>,
    epoch: Arc<AtomicU64>,
    loaded: Arc<AtomicBool>,
    error: Arc<Mutex<Option<Error>>>,
    hub: Arc<Hub>,
}

impl Voice {
    pub fn new(backend: Box<dyn Backend>, sink: Arc<dyn Sink>) -> Self {
        let epoch = Arc::new(AtomicU64::new(0));
        let levels = Arc::new(Levels::new());
        let loaded = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let hub = Arc::new(Hub::new());
        let (tx, rx) = mpsc::channel::<Cmd>();
        let mut worker = Worker {
            backend,
            sink: sink.clone(),
            levels: levels.clone(),
            epoch: epoch.clone(),
            loaded: loaded.clone(),
            error: error.clone(),
            hub: hub.clone(),
        };
        let join = thread::spawn(move || {
            while let Ok(cmd) = rx.recv() {
                match cmd {
                    Cmd::Speak(stream, epoch, id) => worker.speak(stream, epoch, id),
                    Cmd::Warm(ack) => {
                        let res = worker.backend.load();
                        worker.loaded.store(res.is_ok(), Ordering::Release);
                        let _ = ack.send(res);
                    }
                    Cmd::Unload(ack) => {
                        worker.backend.unload();
                        worker.loaded.store(false, Ordering::Release);
                        let _ = ack.send(());
                    }
                }
            }
            worker.backend.unload();
        });
        Self {
            tx: Some(tx),
            epoch,
            levels,
            loaded,
            error,
            sink,
            hub,
            join: Some(join),
        }
    }
}

impl Tts for Voice {
    fn speak(&self, text: TextStream) -> Result<()> {
        if !self.loaded.load(Ordering::Acquire) {
            return Err(Error::new("voice is not loaded, call warm first"));
        }
        let id = self.hub.next_id();
        let epoch = self.epoch.load(Ordering::Acquire);
        self.tx
            .as_ref()
            .ok_or_else(|| Error::new("voice is closed"))?
            .send(Cmd::Speak(text, epoch, id))
            .map_err(|_| Error::new("voice is closed"))
    }

    fn cut(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.sink.cut();
        self.levels.zero();
        self.hub.cut();
    }

    fn subscribe(&self) -> Receiver<VoiceEvent> {
        self.hub.subscribe()
    }

    fn levels(&self) -> [f32; 5] {
        self.levels.load()
    }

    fn warm(&self) -> Result<()> {
        if self.loaded.load(Ordering::Acquire) {
            return Ok(());
        }
        let (ack, rx) = mpsc::sync_channel(1);
        self.tx
            .as_ref()
            .ok_or_else(|| Error::new("voice is closed"))?
            .send(Cmd::Warm(ack))
            .map_err(|_| Error::new("voice is closed"))?;
        rx.recv()
            .map_err(|_| Error::new("voice closed while warming"))?
    }

    fn unload(&self) {
        self.cut();
        let (ack, rx) = mpsc::sync_channel(1);
        if let Some(tx) = &self.tx
            && tx.send(Cmd::Unload(ack)).is_ok()
        {
            let _ = rx.recv();
        }
    }

    fn error(&self) -> Option<Error> {
        self.error.lock().unwrap().clone()
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.cut();
        self.tx.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Worker {
    fn speak(&mut self, stream: TextStream, epoch: u64, id: u64) {
        *self.error.lock().unwrap() = None;
        if self.epoch.load(Ordering::Acquire) != epoch {
            self.hub.cancel_pending(id);
            return;
        }
        self.hub.begin(id);
        if self.epoch.load(Ordering::Acquire) != epoch {
            self.hub.finish(id, true);
            return;
        }
        let mut splitter = Splitter::new();
        loop {
            if self.epoch.load(Ordering::Acquire) != epoch {
                break;
            }
            match stream.recv_timeout(TEXT_POLL) {
                Ok(chunk) => {
                    let mut aborted = false;
                    for phrase in splitter.push(&chunk) {
                        if !self.phrase(&phrase, epoch, id) {
                            aborted = true;
                            break;
                        }
                    }
                    if aborted {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    if let Some(phrase) = splitter.finish() {
                        self.phrase(&phrase, epoch, id);
                    }
                    break;
                }
            }
        }
        self.levels.zero();
        if self.error.lock().unwrap().is_some() {
            self.hub.finish(id, true);
            return;
        }
        if self.hub.is_active(id) {
            let generation = self.sink.generation();
            let hub = self.hub.clone();
            self.sink
                .on_drained(generation, Box::new(move || hub.finish(id, false)));
        }
        self.hub.wait_done(id);
    }

    fn phrase(&mut self, text: &str, epoch: u64, id: u64) -> bool {
        let sink = self.sink.clone();
        let levels = self.levels.clone();
        let epoch_arc = self.epoch.clone();
        let hub = self.hub.clone();
        let mut bands = Bands::new(self.backend.sample_rate());
        let generation = sink.generation();
        let cancel = || epoch_arc.load(Ordering::Acquire) != epoch;
        let mut started = false;
        let mut on_pcm = |pcm: &[f32]| -> bool {
            if cancel() {
                return false;
            }
            if !started {
                if !hub.started(id) {
                    return false;
                }
                started = true;
            }
            sink.push(pcm, generation);
            if cancel() {
                return false;
            }
            levels.publish(bands.process(pcm));
            true
        };
        if let Err(e) = self.backend.synthesize(text, &cancel, &mut on_pcm) {
            *self.error.lock().unwrap() = Some(e);
            sink.cut();
            levels.zero();
            return false;
        }
        !cancel()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::Ring;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;

    struct FakeBackend {
        chunks: usize,
        chunk_len: usize,
        rate: u32,
        texts: Arc<Mutex<Vec<String>>>,
        loads: Arc<AtomicUsize>,
        running: Arc<AtomicBool>,
        fail: bool,
    }

    impl FakeBackend {
        fn new(chunks: usize, chunk_len: usize) -> Self {
            Self {
                chunks,
                chunk_len,
                rate: 24_000,
                texts: Arc::new(Mutex::new(Vec::new())),
                loads: Arc::new(AtomicUsize::new(0)),
                running: Arc::new(AtomicBool::new(false)),
                fail: false,
            }
        }
    }

    impl Backend for FakeBackend {
        fn sample_rate(&self) -> u32 {
            self.rate
        }

        fn load(&mut self) -> Result<()> {
            self.loads.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }

        fn unload(&mut self) {}

        fn synthesize(
            &mut self,
            text: &str,
            cancel: &dyn Fn() -> bool,
            on_pcm: &mut dyn FnMut(&[f32]) -> bool,
        ) -> Result<()> {
            self.texts.lock().unwrap().push(text.to_string());
            if self.fail {
                return Err(Error::new("synthetic failure"));
            }
            self.running.store(true, Ordering::Release);
            let mut phase = 0.0f32;
            let step = 2.0 * std::f32::consts::PI * 440.0 / self.rate as f32;
            let mut n = 0;
            while n < self.chunks {
                if cancel() {
                    break;
                }
                let pcm: Vec<f32> = (0..self.chunk_len)
                    .map(|_| {
                        phase += step;
                        0.5 * phase.sin()
                    })
                    .collect();
                if !on_pcm(&pcm) {
                    break;
                }
                n += 1;
            }
            self.running.store(false, Ordering::Release);
            Ok(())
        }
    }

    struct CaptureSink {
        pcm: Mutex<Vec<f32>>,
        generation: AtomicU64,
        cuts: AtomicUsize,
    }

    impl CaptureSink {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                pcm: Mutex::new(Vec::new()),
                generation: AtomicU64::new(0),
                cuts: AtomicUsize::new(0),
            })
        }

        fn len(&self) -> usize {
            self.pcm.lock().unwrap().len()
        }
    }

    impl Sink for CaptureSink {
        fn generation(&self) -> u64 {
            self.generation.load(Ordering::Acquire)
        }

        fn push(&self, pcm: &[f32], generation: u64) {
            if self.generation.load(Ordering::Acquire) == generation {
                self.pcm.lock().unwrap().extend_from_slice(pcm);
            }
        }

        fn cut(&self) {
            self.generation.fetch_add(1, Ordering::AcqRel);
            self.cuts.fetch_add(1, Ordering::AcqRel);
        }
    }

    struct DrainSink {
        pushed: AtomicUsize,
        generation: AtomicU64,
        pending: Mutex<Vec<Box<dyn FnOnce() + Send + 'static>>>,
    }

    impl DrainSink {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                pushed: AtomicUsize::new(0),
                generation: AtomicU64::new(0),
                pending: Mutex::new(Vec::new()),
            })
        }

        fn pending(&self) -> usize {
            self.pending.lock().unwrap().len()
        }

        fn drain(&self) {
            let callbacks = std::mem::take(&mut *self.pending.lock().unwrap());
            for callback in callbacks {
                callback();
            }
        }
    }

    impl Sink for DrainSink {
        fn generation(&self) -> u64 {
            self.generation.load(Ordering::Acquire)
        }

        fn push(&self, pcm: &[f32], generation: u64) {
            if self.generation.load(Ordering::Acquire) == generation {
                self.pushed.fetch_add(pcm.len(), Ordering::AcqRel);
            }
        }

        fn cut(&self) {
            self.generation.fetch_add(1, Ordering::AcqRel);
            self.pending.lock().unwrap().clear();
        }

        fn on_drained(&self, generation: u64, done: Box<dyn FnOnce() + Send + 'static>) {
            if self.generation.load(Ordering::Acquire) == generation {
                self.pending.lock().unwrap().push(done);
            }
        }
    }

    fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !cond() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn warm_and_unload_switch_residency() {
        let backend = FakeBackend::new(0, 0);
        let loads = backend.loads.clone();
        let sink = CaptureSink::new();
        let voice = Voice::new(Box::new(backend), sink);
        assert!(voice.speak(mpsc::channel().1).is_err());
        voice.warm().unwrap();
        voice.warm().unwrap();
        assert_eq!(loads.load(Ordering::Acquire), 1);
        let (_tx, rx) = mpsc::channel();
        voice.speak(rx).unwrap();
        voice.unload();
        assert!(voice.speak(mpsc::channel().1).is_err());
        voice.warm().unwrap();
        assert_eq!(loads.load(Ordering::Acquire), 2);
    }

    #[test]
    fn speaks_phrases_incrementally_before_stream_end() {
        let backend = FakeBackend::new(3, 240);
        let texts = backend.texts.clone();
        let sink = CaptureSink::new();
        let voice = Voice::new(Box::new(backend), sink.clone());
        voice.warm().unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send("hello, ".to_string()).unwrap();
        voice.speak(rx).unwrap();
        wait_for("first phrase audio", || sink.len() == 720);
        assert_eq!(texts.lock().unwrap().as_slice(), ["hello,"]);
        tx.send("again, and".to_string()).unwrap();
        wait_for("second phrase audio", || sink.len() == 1440);
        drop(tx);
        wait_for("final phrase audio", || sink.len() == 2160);
        assert_eq!(texts.lock().unwrap().as_slice(), ["hello,", "again,", "and"]);
    }

    #[test]
    fn offline_synthesize_collects_phrases_and_resamples_to_16k() {
        let mut backend: Box<dyn Backend> = Box::new(FakeBackend::new(50, 240));
        let pcm = crate::synthesize(&mut *backend, "hello,").unwrap();
        assert_eq!(pcm.sample_rate, 24_000);
        assert_eq!(pcm.samples.len(), 12_000);
        assert!((pcm.duration_ms() - 500.0).abs() < 0.01);
        assert!(pcm.samples.iter().any(|&s| s.abs() > 0.1));
        let p16 = crate::synthesize_16k(&mut *backend, "hello,").unwrap();
        assert!((p16.len() as i64 - 8000).abs() <= 2);
        let resampled = pcm.to_16k();
        assert_eq!(resampled.len(), p16.len());
    }

    #[test]
    fn levels_track_speech_and_zero_after_cut() {
        let backend = FakeBackend::new(usize::MAX, 240);
        let running = backend.running.clone();
        let sink = CaptureSink::new();
        let voice = Voice::new(Box::new(backend), sink.clone());
        voice.warm().unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send("talk,".to_string()).unwrap();
        voice.speak(rx).unwrap();
        wait_for("some audio", || sink.len() >= 2400);
        wait_for("nonzero levels", || voice.levels().iter().any(|&v| v > 0.05));
        voice.cut();
        wait_for("backend cancel", || !running.load(Ordering::Acquire));
        thread::sleep(Duration::from_millis(10));
        assert_eq!(voice.levels(), [0.0; 5]);
        let after_cut = sink.len();
        thread::sleep(Duration::from_millis(20));
        assert_eq!(sink.len(), after_cut, "audio kept flowing after cut");
        drop(tx);
    }

    struct DeviceLog {
        audio_buffers: usize,
        silent_at: Option<Instant>,
    }

    struct RingSink {
        ring: Arc<Ring>,
        log: Arc<Mutex<DeviceLog>>,
    }

    impl Sink for RingSink {
        fn generation(&self) -> u64 {
            self.ring.generation()
        }

        fn push(&self, pcm: &[f32], generation: u64) {
            self.ring.push(pcm, generation);
        }

        fn cut(&self) {
            self.ring.cut();
            let mut log = self.log.lock().unwrap();
            log.silent_at = None;
        }
    }

    fn spawn_device(
        ring: Arc<Ring>,
        buffer: usize,
        rate: u32,
        stop: Arc<AtomicBool>,
        log: Arc<Mutex<DeviceLog>>,
    ) -> JoinHandle<()> {
        thread::spawn(move || {
            let mut seen = ring.generation();
            let mut buf = vec![0.0f32; buffer];
            let period = Duration::from_secs_f64(buffer as f64 / rate as f64);
            let mut next = Instant::now();
            while !stop.load(Ordering::Relaxed) {
                let has = ring.pull(&mut buf, &mut seen);
                let peak = buf.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
                let mut l = log.lock().unwrap();
                if has && peak > 1e-3 {
                    l.audio_buffers += 1;
                    l.silent_at = None;
                } else if l.audio_buffers > 0 && l.silent_at.is_none() {
                    l.silent_at = Some(Instant::now());
                }
                drop(l);
                next += period;
                let now = Instant::now();
                if next > now {
                    let wait = next - now;
                    if wait > Duration::from_micros(300) {
                        thread::sleep(wait - Duration::from_micros(300));
                    }
                    while Instant::now() < next {
                        std::hint::spin_loop();
                    }
                } else {
                    next = now;
                }
            }
        })
    }

    #[test]
    fn cut_silences_output_within_one_small_buffer() {
        let rate = 24_000;
        let buffer = 120;
        let ring = Arc::new(Ring::new(rate as usize));
        let log = Arc::new(Mutex::new(DeviceLog {
            audio_buffers: 0,
            silent_at: None,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let sink = Arc::new(RingSink {
            ring: ring.clone(),
            log: log.clone(),
        });
        let device = spawn_device(ring.clone(), buffer, rate, stop.clone(), log.clone());
        let backend = FakeBackend::new(usize::MAX, 240);
        let running = backend.running.clone();
        let voice = Voice::new(Box::new(backend), sink);
        voice.warm().unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send("keep talking,".to_string()).unwrap();
        voice.speak(rx).unwrap();
        wait_for("audio flowing", || log.lock().unwrap().audio_buffers >= 10);
        assert!(running.load(Ordering::Acquire));
        let t0 = Instant::now();
        voice.cut();
        let silent = loop {
            if let Some(t) = log.lock().unwrap().silent_at {
                break t;
            }
            assert!(
                t0.elapsed() < Duration::from_millis(500),
                "no silence after cut"
            );
            thread::sleep(Duration::from_micros(200));
        };
        let cut_ms = silent.duration_since(t0).as_secs_f64() * 1000.0;
        wait_for("backend cancel", || !running.load(Ordering::Acquire));
        thread::sleep(Duration::from_millis(40));
        assert!(
            log.lock().unwrap().silent_at.is_some(),
            "audio resumed after cut"
        );
        drop(tx);
        stop.store(true, Ordering::Relaxed);
        device.join().unwrap();
        println!("barge-in cut latency: {cut_ms:.2} ms (5 ms device buffers)");
        assert!(cut_ms < 30.0, "cut latency {cut_ms:.2} ms exceeds 30 ms");
    }

    #[test]
    fn synth_error_is_surfaced_and_mutes_levels() {
        let mut backend = FakeBackend::new(1, 240);
        backend.fail = true;
        let sink = CaptureSink::new();
        let voice = Voice::new(Box::new(backend), sink.clone());
        voice.warm().unwrap();
        let events = voice.subscribe();
        let (tx, rx) = mpsc::channel();
        tx.send("boom,".to_string()).unwrap();
        drop(tx);
        voice.speak(rx).unwrap();
        wait_for("error recorded", || voice.error().is_some());
        assert!(voice.error().unwrap().to_string().contains("synthetic failure"));
        assert_eq!(voice.levels(), [0.0; 5]);
        let done = events.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(done, VoiceEvent::SpeakingDone { id: 1, cut: true });
    }

    #[test]
    fn speaking_events_pair_started_with_deferred_sink_drain() {
        let backend = FakeBackend::new(2, 240);
        let sink = DrainSink::new();
        let voice = Voice::new(Box::new(backend), sink.clone());
        voice.warm().unwrap();
        let events = voice.subscribe();
        let (tx, rx) = mpsc::channel();
        tx.send("hello,".to_string()).unwrap();
        drop(tx);
        voice.speak(rx).unwrap();
        assert_eq!(
            events.recv_timeout(Duration::from_secs(2)).unwrap(),
            VoiceEvent::SpeakingStarted { id: 1 }
        );
        wait_for("drain callback registered", || sink.pending() == 1);
        assert!(events.try_recv().is_err(), "Done fired before sink drained");
        sink.drain();
        assert_eq!(
            events.recv_timeout(Duration::from_secs(2)).unwrap(),
            VoiceEvent::SpeakingDone { id: 1, cut: false }
        );
        assert!(events.try_recv().is_err());

        let (tx, rx) = mpsc::channel();
        tx.send("again,".to_string()).unwrap();
        drop(tx);
        voice.speak(rx).unwrap();
        assert_eq!(
            events.recv_timeout(Duration::from_secs(2)).unwrap(),
            VoiceEvent::SpeakingStarted { id: 2 }
        );
        wait_for("second drain callback registered", || sink.pending() == 1);
        sink.drain();
        assert_eq!(
            events.recv_timeout(Duration::from_secs(2)).unwrap(),
            VoiceEvent::SpeakingDone { id: 2, cut: false }
        );
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn cut_emits_done_immediately_and_once() {
        let backend = FakeBackend::new(usize::MAX, 240);
        let running = backend.running.clone();
        let sink = DrainSink::new();
        let voice = Voice::new(Box::new(backend), sink.clone());
        voice.warm().unwrap();
        let events = voice.subscribe();
        let (tx, rx) = mpsc::channel();
        tx.send("keep talking,".to_string()).unwrap();
        voice.speak(rx).unwrap();
        assert_eq!(
            events.recv_timeout(Duration::from_secs(2)).unwrap(),
            VoiceEvent::SpeakingStarted { id: 1 }
        );
        wait_for("samples in sink", || sink.pushed.load(Ordering::Acquire) > 0);
        voice.cut();
        assert_eq!(
            events.try_recv().unwrap(),
            VoiceEvent::SpeakingDone { id: 1, cut: true }
        );
        wait_for("backend cancelled", || !running.load(Ordering::Acquire));
        thread::sleep(Duration::from_millis(20));
        assert!(events.try_recv().is_err(), "unexpected event after cut");
        assert_eq!(sink.pending(), 0);
        drop(tx);
    }

    #[test]
    fn voice_and_events_are_send() {
        fn assert_send<T: Send>() {}
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Voice>();
        assert_send::<VoiceEvent>();
        assert_send::<Receiver<VoiceEvent>>();
    }
}
