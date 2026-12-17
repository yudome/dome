use std::collections::{HashMap, VecDeque};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use lupa_core::clock::now_ns;
use lupa_core::pool::PoolView;
use lupa_core::proto::{MediaDesc, media};
use lupa_core::ring::{Consumer, Producer, Ring};
use lupa_eyes::{Detected, Ep, Rect, Rgba};
use lupa_voice::{ModelKind, Sink, Tts, Voice, VoiceEvent};
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::time::Timespec;

use crate::backends::{
    BackendProvider, EarsBackend, EarsEvent, EyesBackend, RealProvider, VoiceEngine, VoiceParts,
};
use crate::omni::{OmniBridge, OmniCmd, run_omni};
use crate::placement::{DEFAULT_VRAM_BUDGET_MB, GpuProbe, Model, NvidiaProbe, Planner};
use crate::protocol::{
    AudioFrame, Command, Control, EmbedVectors, FeedbackEvent, MEDIA_FLAG_OMNI, PROTO_VERSION,
    Placement, Placements, Residency, Response, fds_to_rings,
};
use crate::{Error, Result};

pub struct EngineConfig {
    pub socket: PathBuf,
    pub idle_timeout: Duration,
    pub ep: Ep,
    pub vram_budget_mb: u64,
    pub gpu_probe: Option<Arc<dyn GpuProbe>>,
}

impl EngineConfig {
    pub fn default_socket_path() -> PathBuf {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join("lupa-engine.sock")
    }
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            socket: Self::default_socket_path(),
            idle_timeout: Duration::from_secs(60),
            ep: Ep::Auto,
            vram_budget_mb: DEFAULT_VRAM_BUDGET_MB,
            gpu_probe: None,
        }
    }
}

pub(crate) struct PlacementConfig {
    pub budget_mb: u64,
    pub enabled: bool,
    pub probe: Arc<dyn GpuProbe>,
}

struct Stop {
    flag: AtomicBool,
    fd: OwnedFd,
}

impl Stop {
    fn new() -> io::Result<Self> {
        Ok(Self {
            flag: AtomicBool::new(false),
            fd: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?,
        })
    }

    fn signal(&self) {
        self.flag.store(true, Ordering::Release);
        let _ = rustix::io::write(&self.fd, &1u64.to_ne_bytes());
    }

    fn is_stopped(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

pub(crate) struct CommandQueue<T> {
    queue: Mutex<VecDeque<T>>,
    fd: OwnedFd,
}

impl<T> CommandQueue<T> {
    pub(crate) fn new() -> io::Result<Self> {
        Ok(Self {
            queue: Mutex::new(VecDeque::new()),
            fd: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?,
        })
    }

    pub(crate) fn push(&self, item: T) {
        self.queue.lock().unwrap().push_back(item);
        let _ = rustix::io::write(&self.fd, &1u64.to_ne_bytes());
    }

    pub(crate) fn drain(&self) -> Vec<T> {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.fd, &mut buf);
        let mut queue = self.queue.lock().unwrap();
        std::mem::take(&mut *queue).into_iter().collect()
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

pub(crate) struct EventEmitter {
    producer: Mutex<Producer<FeedbackEvent>>,
}

impl EventEmitter {
    pub(crate) fn new(producer: Producer<FeedbackEvent>) -> Self {
        Self {
            producer: Mutex::new(producer),
        }
    }

    pub(crate) fn emit(&self, event: FeedbackEvent) {
        let mut producer = self.producer.lock().unwrap();
        if producer.push(event) {
            producer.notify();
        }
    }
}

pub(crate) struct Activity {
    ears: AtomicU64,
    voice: AtomicU64,
    eyes: AtomicU64,
    omni: AtomicU64,
}

impl Activity {
    pub(crate) fn new(now: u64) -> Self {
        Self {
            ears: AtomicU64::new(now),
            voice: AtomicU64::new(now),
            eyes: AtomicU64::new(now),
            omni: AtomicU64::new(now),
        }
    }

    pub(crate) fn touch_ears(&self) {
        self.ears.store(now_ns(), Ordering::Release);
    }

    pub(crate) fn touch_voice(&self) {
        self.voice.store(now_ns(), Ordering::Release);
    }

    pub(crate) fn touch_eyes(&self) {
        self.eyes.store(now_ns(), Ordering::Release);
    }

    pub(crate) fn touch_omni(&self) {
        self.omni.store(now_ns(), Ordering::Release);
    }
}

struct Shared {
    listening: AtomicBool,
    ptt: AtomicBool,
}

impl Shared {
    fn new() -> Self {
        Self {
            listening: AtomicBool::new(false),
            ptt: AtomicBool::new(false),
        }
    }

    fn active(&self) -> bool {
        self.listening.load(Ordering::Acquire) || self.ptt.load(Ordering::Acquire)
    }
}

struct ScreenFeed {
    consumer: Consumer<MediaDesc>,
    view: PoolView,
    latest: HashMap<u64, MediaDesc>,
}

impl ScreenFeed {
    fn new(consumer: Consumer<MediaDesc>, view: PoolView) -> Self {
        Self {
            consumer,
            view,
            latest: HashMap::new(),
        }
    }

    fn poll(&mut self, omni: &OmniBridge) {
        while let Some(desc) = self.consumer.pop() {
            if desc.kind != media::kind::SCREEN_TILE {
                self.view.release(desc.slot, desc.seq);
                continue;
            }
            if desc.flags & (media::flags::THUMBNAIL | MEDIA_FLAG_OMNI) != 0 {
                if omni.is_loaded() {
                    let expected = (desc.width as usize)
                        .checked_mul(desc.height as usize)
                        .and_then(|value| value.checked_mul(4));
                    if expected == Some(desc.byte_len as usize)
                        && let Some(data) = self.view.data(desc.slot, desc.byte_len)
                    {
                        omni.push_image(desc.pts_ns, data.to_vec(), desc.width, desc.height);
                    }
                }
                self.view.release(desc.slot, desc.seq);
            } else if let Some(old) = self.latest.insert(u64::from(desc.stream_id), desc) {
                self.view.release(old.slot, old.seq);
            }
        }
        let _ = self.consumer.wait(Some(Duration::ZERO));
    }

    fn frame(&mut self, window: u64) -> std::result::Result<Option<Rgba>, String> {
        let Some(desc) = self.latest.remove(&window) else {
            return Ok(None);
        };
        let expected = (desc.width as usize)
            .checked_mul(desc.height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| "bad frame geometry".to_string())?;
        if desc.byte_len as usize != expected {
            self.view.release(desc.slot, desc.seq);
            return Err("frame length mismatch".to_string());
        }
        let data = {
            let slice = self
                .view
                .data(desc.slot, desc.byte_len)
                .ok_or_else(|| "bad pool slot".to_string())?;
            slice.to_vec()
        };
        self.view.release(desc.slot, desc.seq);
        Ok(Some(Rgba::new(desc.width, desc.height, data)))
    }
}

enum EarsCmd {
    Load(Placements, SyncSender<std::result::Result<Placements, String>>),
    Unload(SyncSender<()>),
    Listen(bool, SyncSender<std::result::Result<(), String>>),
    Ptt(bool, SyncSender<std::result::Result<(), String>>),
    SetVocabulary(Vec<String>, SyncSender<std::result::Result<(), String>>),
    Shutdown,
}

enum EyesCmd {
    Load(Placements, SyncSender<std::result::Result<Placements, String>>),
    Unload(SyncSender<()>),
    Ocr {
        window: u64,
        reply: SyncSender<std::result::Result<usize, String>>,
    },
    Embed {
        window: u64,
        rects: Vec<Rect>,
        texts: Vec<String>,
        reply: SyncSender<std::result::Result<EmbedVectors, String>>,
    },
    Shutdown,
}

struct VoicePlan {
    requested: Mutex<Placement>,
    actual: Mutex<Placement>,
}

impl VoicePlan {
    fn new() -> Self {
        Self {
            requested: Mutex::new(Placement::Off),
            actual: Mutex::new(Placement::Off),
        }
    }
}

struct VoiceAdapter {
    inner: Box<dyn VoiceEngine>,
    plan: Arc<VoicePlan>,
}

impl lupa_voice::Backend for VoiceAdapter {
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }

    fn load(&mut self) -> std::result::Result<(), lupa_voice::Error> {
        let requested = *self.plan.requested.lock().unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.inner.load(requested)
        }))
        .unwrap_or_else(|_| Err("voice load panicked".to_string()));
        match result {
            Ok(actual) => {
                *self.plan.actual.lock().unwrap() = actual;
                Ok(())
            }
            Err(error) => Err(lupa_voice::Error::new(error)),
        }
    }

    fn unload(&mut self) {
        self.inner.unload();
        *self.plan.actual.lock().unwrap() = Placement::Off;
    }

    fn synthesize(
        &mut self,
        text: &str,
        cancel: &dyn Fn() -> bool,
        on_pcm: &mut dyn FnMut(&[f32]) -> bool,
    ) -> std::result::Result<(), lupa_voice::Error> {
        self.inner
            .synthesize(text, cancel, on_pcm)
            .map_err(lupa_voice::Error::new)
    }
}

struct Speaking {
    active: AtomicBool,
}

impl Speaking {
    fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
        }
    }

    fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Release);
    }
}

struct LevelSink {
    inner: Arc<dyn Sink>,
    emitter: Arc<EventEmitter>,
    voice: Arc<OnceLock<Weak<Voice>>>,
    last_ns: AtomicU64,
}

impl Sink for LevelSink {
    fn generation(&self) -> u64 {
        self.inner.generation()
    }

    fn push(&self, pcm: &[f32], generation: u64) {
        self.inner.push(pcm, generation);
        let now = now_ns();
        let last = self.last_ns.load(Ordering::Relaxed);
        if now.saturating_sub(last) < 20_000_000 {
            return;
        }
        if self
            .last_ns
            .compare_exchange(last, now, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        let Some(voice) = self.voice.get().and_then(Weak::upgrade) else {
            return;
        };
        let levels = voice.levels();
        if levels.iter().any(|&v| v > 1e-4) {
            self.emitter.emit(FeedbackEvent::tts_levels(levels, now));
        }
    }

    fn cut(&self) {
        self.inner.cut();
    }

    fn on_drained(&self, generation: u64, done: Box<dyn FnOnce() + Send + 'static>) {
        self.inner.on_drained(generation, done);
    }
}

fn timespec_from_duration(duration: Duration) -> Timespec {
    Timespec {
        tv_sec: duration.as_secs() as i64,
        tv_nsec: duration.subsec_nanos() as i64,
    }
}

pub(crate) fn poll_retry(fds: &mut [PollFd<'_>], timeout: Option<Duration>) -> io::Result<usize> {
    let ts = timeout.map(timespec_from_duration);
    loop {
        match poll(fds, ts.as_ref()) {
            Err(rustix::io::Errno::INTR) => continue,
            Ok(n) => return Ok(n),
            Err(e) => return Err(e.into()),
        }
    }
}

fn map_ears_event(shared: &Shared, event: EarsEvent) -> FeedbackEvent {
    match event {
        EarsEvent::Partial {
            text,
            predicted,
            confidence,
            t_ns,
        } => FeedbackEvent::partial(&text, predicted, confidence, t_ns),
        EarsEvent::Final { text, t_ns } => FeedbackEvent::final_text(&text, t_ns),
        EarsEvent::Hit { keyword, t_ns } => FeedbackEvent::hit(&keyword, t_ns),
        EarsEvent::Wake { score, t_ns } => {
            shared.listening.store(true, Ordering::Release);
            FeedbackEvent::wake(score, t_ns)
        }
        EarsEvent::EotProb { prob, t_ns } => FeedbackEvent::eot_prob(prob, t_ns),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_ears(
    mut backend: Box<dyn EarsBackend>,
    mut consumer: Consumer<AudioFrame>,
    audio_event: OwnedFd,
    queue: Arc<CommandQueue<EarsCmd>>,
    emitter: Arc<EventEmitter>,
    shared: Arc<Shared>,
    activity: Arc<Activity>,
    omni: OmniBridge,
) {
    let mut loaded = false;
    loop {
        let queue_fd = queue.fd();
        let mut fds = [
            PollFd::new(&audio_event, PollFlags::IN),
            PollFd::new(&queue_fd, PollFlags::IN),
        ];
        if poll_retry(&mut fds, None).is_err() {
            break;
        }
        let audio_ready = !fds[0].revents().is_empty();
        let cmd_ready = !fds[1].revents().is_empty();
        if cmd_ready {
            let mut shutdown = false;
            for cmd in queue.drain() {
                match cmd {
                    EarsCmd::Load(plan, ack) => {
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                            || backend.load(&plan),
                        ))
                        .unwrap_or_else(|_| Err("ears load panicked".to_string()));
                        loaded = result.is_ok();
                        let _ = ack.send(result);
                    }
                    EarsCmd::Unload(ack) => {
                        backend.unload();
                        loaded = false;
                        let _ = ack.send(());
                    }
                    EarsCmd::Listen(on, ack) => {
                        let _ = ack.send(backend.set_listening(on));
                    }
                    EarsCmd::Ptt(down, ack) => {
                        let _ = ack.send(backend.push_to_talk(down));
                    }
                    EarsCmd::SetVocabulary(words, ack) => {
                        let _ = ack.send(backend.set_vocabulary(&words));
                    }
                    EarsCmd::Shutdown => {
                        backend.unload();
                        loaded = false;
                        shutdown = true;
                    }
                }
            }
            if shutdown {
                break;
            }
        }
        if audio_ready {
            let _ = consumer.wait(Some(Duration::ZERO));
            while let Some(frame) = consumer.pop() {
                omni.push_audio(frame);
                if !loaded {
                    continue;
                }
                let mut emit = |event: EarsEvent| {
                    activity.touch_ears();
                    let wire = map_ears_event(&shared, event);
                    emitter.emit(wire);
                };
                let _ = backend.feed(&frame.samples, frame.t_ns, &mut emit);
                activity.touch_ears();
            }
        }
    }
}

fn run_eyes(
    mut backend: Box<dyn EyesBackend>,
    mut feed: ScreenFeed,
    screen_event: OwnedFd,
    queue: Arc<CommandQueue<EyesCmd>>,
    emitter: Arc<EventEmitter>,
    activity: Arc<Activity>,
    omni: OmniBridge,
) {
    let mut frames: HashMap<u64, Rgba> = HashMap::new();
    let refresh = |feed: &mut ScreenFeed,
                   frames: &mut HashMap<u64, Rgba>,
                   window: u64|
     -> std::result::Result<(), String> {
        if let Some(frame) = feed.frame(window)? {
            if frames.len() >= 4 && !frames.contains_key(&window) {
                frames.clear();
            }
            frames.insert(window, frame);
        }
        Ok(())
    };
    loop {
        let queue_fd = queue.fd();
        let mut fds = [
            PollFd::new(&queue_fd, PollFlags::IN),
            PollFd::new(&screen_event, PollFlags::IN),
        ];
        if poll_retry(&mut fds, None).is_err() {
            break;
        }
        let cmd_ready = !fds[0].revents().is_empty();
        let screen_ready = !fds[1].revents().is_empty();
        if screen_ready {
            feed.poll(&omni);
        }
        if !cmd_ready {
            continue;
        }
        let mut shutdown = false;
        for cmd in queue.drain() {
            match cmd {
                EyesCmd::Load(plan, ack) => {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                        || backend.load(&plan),
                    ))
                    .unwrap_or_else(|_| Err("eyes load panicked".to_string()));
                    let _ = ack.send(result);
                }
                EyesCmd::Unload(ack) => {
                    backend.unload();
                    frames.clear();
                    let _ = ack.send(());
                }
                EyesCmd::Ocr { window, reply } => {
                    let result = (|| -> std::result::Result<usize, String> {
                        feed.poll(&omni);
                        refresh(&mut feed, &mut frames, window)?;
                        let frame = frames
                            .get(&window)
                            .ok_or_else(|| "no frame for window".to_string())?;
                        let detected: Vec<Detected> = backend.ocr(window, frame)?;
                        let t_ns = now_ns();
                        for det in &detected {
                            let text = det.text.as_deref().or(det.icon_label.as_deref());
                            emitter.emit(FeedbackEvent::detection(
                                window, det.rect, det.kind, det.score, text, t_ns,
                            ));
                        }
                        activity.touch_eyes();
                        Ok(detected.len())
                    })();
                    let _ = reply.send(result);
                }
                EyesCmd::Embed {
                    window,
                    rects,
                    texts,
                    reply,
                } => {
                    let result = (|| -> std::result::Result<EmbedVectors, String> {
                        if !rects.is_empty() {
                            feed.poll(&omni);
                            refresh(&mut feed, &mut frames, window)?;
                        }
                        let frame = frames.get(&window);
                        let vectors = backend.embed(frame, &rects, &texts)?;
                        activity.touch_eyes();
                        Ok(vectors)
                    })();
                    let _ = reply.send(result);
                }
                EyesCmd::Shutdown => {
                    backend.unload();
                    frames.clear();
                    shutdown = true;
                }
            }
        }
        if shutdown {
            break;
        }
    }
}

pub struct EngineServer {
    config: EngineConfig,
    provider: Arc<dyn BackendProvider>,
    listener: UnixListener,
    stop: Arc<Stop>,
    socket: PathBuf,
}

pub struct ServerHandle {
    socket: PathBuf,
    stop: Arc<Stop>,
    join: Option<JoinHandle<()>>,
}

impl ServerHandle {
    pub fn socket_path(&self) -> &Path {
        &self.socket
    }

    pub fn stop(mut self) {
        self.stop.signal();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop.signal();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl EngineServer {
    pub fn bind(config: EngineConfig, provider: Box<dyn BackendProvider>) -> Result<Self> {
        let socket = config.socket.clone();
        if socket.exists() {
            if UnixStream::connect(&socket).is_ok() {
                return Err(Error::new("lupa-engine is already listening"));
            }
            let _ = std::fs::remove_file(&socket);
        }
        if let Some(parent) = socket.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let listener = UnixListener::bind(&socket)?;
        listener.set_nonblocking(true)?;
        let stop = Arc::new(Stop::new()?);
        Ok(Self {
            config,
            provider: Arc::from(provider),
            listener,
            stop,
            socket,
        })
    }

    pub fn run(self) -> Result<()> {
        self.run_inner()
    }

    pub fn spawn(self) -> ServerHandle {
        let socket = self.socket.clone();
        let stop = self.stop.clone();
        let join = thread::spawn(move || {
            if let Err(error) = self.run_inner() {
                eprintln!("lupa-engine: {error}");
            }
        });
        ServerHandle {
            socket,
            stop,
            join: Some(join),
        }
    }

    fn run_inner(self) -> Result<()> {
        loop {
            let mut fds = [
                PollFd::new(&self.listener, PollFlags::IN),
                PollFd::new(&self.stop.fd, PollFlags::IN),
            ];
            poll_retry(&mut fds, None)?;
            if self.stop.is_stopped() || !fds[1].revents().is_empty() {
                break;
            }
            if fds[0].revents().is_empty() {
                continue;
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false)?;
                    if let Err(error) = self.handle_client(stream) {
                        eprintln!("lupa-engine client: {error}");
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
            }
        }
        let _ = std::fs::remove_file(&self.socket);
        Ok(())
    }

    fn handle_client(&self, stream: UnixStream) -> Result<()> {
        let (hello, fds, leftover) = protocol_recv(&stream)?;
        if !matches!(hello, Command::Hello { proto } if proto == PROTO_VERSION) {
            return Err(Error::new("bad handshake"));
        }
        let (audio_ring, feedback_ring, screen_ring, pool) = fds_to_rings(fds)?;
        let mut control = Control::new(stream, &leftover);
        let mut hello_reply = Response::ok();
        hello_reply.proto = Some(PROTO_VERSION);
        control.write_line(&hello_reply)?;
        let probe = self
            .config
            .gpu_probe
            .clone()
            .unwrap_or_else(|| Arc::new(NvidiaProbe));
        let placement = PlacementConfig {
            budget_mb: self.config.vram_budget_mb,
            enabled: self.config.ep != Ep::Cpu,
            probe,
        };
        let mut runtime = Runtime::start(
            self.provider.clone(),
            audio_ring,
            feedback_ring,
            screen_ring,
            pool,
            self.config.idle_timeout,
            placement,
        )?;
        let run_result = run_control(&mut control, &self.stop, &mut runtime.session);
        runtime.shutdown();
        run_result.map_err(Error::from)
    }
}

pub(crate) struct Runtime {
    session: Session,
    ears_queue: Arc<CommandQueue<EarsCmd>>,
    eyes_queue: Arc<CommandQueue<EyesCmd>>,
    omni_queue: Arc<CommandQueue<OmniCmd>>,
    speaking: Arc<Speaking>,
    ears_thread: JoinHandle<()>,
    eyes_thread: JoinHandle<()>,
    omni_thread: JoinHandle<()>,
    voice_event_thread: JoinHandle<()>,
    voice: Arc<Voice>,
}

impl Runtime {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start(
        provider: Arc<dyn BackendProvider>,
        audio_ring: Ring<AudioFrame>,
        feedback_ring: Ring<FeedbackEvent>,
        screen_ring: Ring<MediaDesc>,
        pool: PoolView,
        idle_timeout: Duration,
        placement: PlacementConfig,
    ) -> Result<Self> {
        let audio_event = rustix::io::dup(audio_ring.event_fd())?;
        let audio_consumer = audio_ring.into_consumer();
        let screen_event = rustix::io::dup(screen_ring.event_fd())?;
        let emitter = Arc::new(EventEmitter::new(feedback_ring.into_producer()));
        let screen_feed = ScreenFeed::new(screen_ring.into_consumer(), pool);
        let ears_queue = Arc::new(CommandQueue::<EarsCmd>::new()?);
        let eyes_queue = Arc::new(CommandQueue::<EyesCmd>::new()?);
        let omni_queue = Arc::new(CommandQueue::<OmniCmd>::new()?);
        let VoiceParts { backend, sink } = provider.voice();
        let voice_plan = Arc::new(VoicePlan::new());
        let adapter: Box<dyn lupa_voice::Backend> = Box::new(VoiceAdapter {
            inner: backend,
            plan: voice_plan.clone(),
        });
        let voice_slot: Arc<OnceLock<Weak<Voice>>> = Arc::new(OnceLock::new());
        let level_sink: Arc<dyn Sink> = Arc::new(LevelSink {
            inner: sink,
            emitter: emitter.clone(),
            voice: voice_slot.clone(),
            last_ns: AtomicU64::new(0),
        });
        let voice = Arc::new(Voice::new(adapter, level_sink));
        let _ = voice_slot.set(Arc::downgrade(&voice));
        let speaking = Arc::new(Speaking::new());
        let activity = Arc::new(Activity::new(now_ns()));
        let shared = Arc::new(Shared::new());
        let omni_loaded_flag = Arc::new(AtomicBool::new(false));
        let omni_busy = Arc::new(AtomicBool::new(false));
        let omni_bridge = OmniBridge::new(
            omni_queue.clone(),
            omni_loaded_flag.clone(),
            activity.clone(),
        );
        let omni_thread = {
            let provider = provider.clone();
            let queue = omni_queue.clone();
            let emitter = emitter.clone();
            let activity = activity.clone();
            let loaded = omni_loaded_flag.clone();
            let busy = omni_busy.clone();
            thread::spawn(move || {
                let backend = provider.omni();
                run_omni(backend, queue, emitter, activity, loaded, busy);
            })
        };
        let ears_thread = {
            let provider = provider.clone();
            let queue = ears_queue.clone();
            let emitter = emitter.clone();
            let shared = shared.clone();
            let activity = activity.clone();
            let omni = omni_bridge.clone();
            thread::spawn(move || {
                let backend = provider.ears();
                run_ears(
                    backend,
                    audio_consumer,
                    audio_event,
                    queue,
                    emitter,
                    shared,
                    activity,
                    omni,
                );
            })
        };
        let eyes_thread = {
            let provider = provider.clone();
            let queue = eyes_queue.clone();
            let emitter = emitter.clone();
            let activity = activity.clone();
            let omni = omni_bridge.clone();
            thread::spawn(move || {
                let backend = provider.eyes();
                run_eyes(
                    backend,
                    screen_feed,
                    screen_event,
                    queue,
                    emitter,
                    activity,
                    omni,
                );
            })
        };
        let voice_events = voice.subscribe();
        let voice_event_thread = {
            let emitter = emitter.clone();
            let activity = activity.clone();
            let speaking = speaking.clone();
            thread::spawn(move || {
                while let Ok(event) = voice_events.recv() {
                    match event {
                        VoiceEvent::SpeakingStarted { .. } => {
                            speaking.set_active(true);
                            activity.touch_voice();
                            emitter.emit(FeedbackEvent::speaking_started(now_ns()));
                        }
                        VoiceEvent::SpeakingDone { .. } => {
                            speaking.set_active(false);
                            emitter.emit(FeedbackEvent::speaking_done(now_ns()));
                        }
                    }
                }
            })
        };
        let session = Session {
            idle_timeout,
            activity,
            shared,
            ears_queue: ears_queue.clone(),
            eyes_queue: eyes_queue.clone(),
            omni_queue: omni_queue.clone(),
            omni_loaded_flag,
            omni_busy,
            loaded: Residency::default(),
            voice: voice.clone(),
            voice_plan,
            planner: Planner::new(placement.budget_mb, placement.enabled, placement.probe),
            speaking: speaking.clone(),
            speak_streams: HashMap::new(),
            vocabulary: Vec::new(),
        };
        Ok(Self {
            session,
            ears_queue,
            eyes_queue,
            omni_queue,
            speaking,
            ears_thread,
            eyes_thread,
            omni_thread,
            voice_event_thread,
            voice,
        })
    }

    pub(crate) fn handle(&mut self, command: Command) -> Response {
        self.session.handle(command)
    }

    pub(crate) fn idle_wait(&self) -> Option<Duration> {
        self.session.idle_wait()
    }

    pub(crate) fn unload_expired(&mut self) {
        self.session.unload_expired();
    }

    pub(crate) fn all_unloaded(&self) -> bool {
        self.session.loaded == Residency::default()
    }

    pub(crate) fn shutdown(self) {
        let Runtime {
            mut session,
            ears_queue,
            eyes_queue,
            omni_queue,
            speaking,
            ears_thread,
            eyes_thread,
            omni_thread,
            voice_event_thread,
            voice,
        } = self;
        session.unload_ears();
        session.unload_voice();
        session.unload_eyes();
        session.unload_omni();
        ears_queue.push(EarsCmd::Shutdown);
        eyes_queue.push(EyesCmd::Shutdown);
        omni_queue.push(OmniCmd::Shutdown);
        let _ = ears_thread.join();
        let _ = eyes_thread.join();
        let _ = omni_thread.join();
        drop(session);
        drop(voice);
        drop(speaking);
        let _ = voice_event_thread.join();
    }
}

fn take_line(buf: &mut Vec<u8>) -> Option<Vec<u8>> {
    let pos = buf.iter().position(|&b| b == b'\n')?;
    let line = buf[..pos].to_vec();
    buf.drain(..=pos);
    Some(line)
}

fn read_some_fd(fd: RawFd, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        match unsafe { rustix::io::read(BorrowedFd::borrow_raw(fd), &mut *buf) } {
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
            Ok(n) => return Ok(n),
        }
    }
}

fn write_all_fd(fd: RawFd, mut data: &[u8]) -> io::Result<()> {
    while !data.is_empty() {
        match unsafe { rustix::io::write(BorrowedFd::borrow_raw(fd), data) } {
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "failed to write worker response",
                ));
            }
            Ok(n) => data = &data[n..],
        }
    }
    Ok(())
}

fn write_line_fd(fd: RawFd, value: &impl serde::Serialize) -> io::Result<()> {
    let bytes = crate::protocol::encode_line(value)?;
    write_all_fd(fd, &bytes)
}

pub fn worker_run(idle_timeout: Duration, fds: Vec<RawFd>) -> Result<()> {
    let owned: Vec<OwnedFd> = fds
        .into_iter()
        .map(|fd| unsafe { OwnedFd::from_raw_fd(fd) })
        .collect();
    let (audio_ring, feedback_ring, screen_ring, pool) = fds_to_rings(owned)?;
    let voice_model = std::env::var("LUPA_VOICE_MODEL")
        .ok()
        .and_then(|name| ModelKind::parse(&name))
        .unwrap_or_default();
    let ep = Ep::from_env();
    let provider: Arc<dyn BackendProvider> = Arc::new(RealProvider::new(ep, voice_model));
    let budget_mb = std::env::var("LUPA_VRAM_BUDGET_MB")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_VRAM_BUDGET_MB);
    let placement = PlacementConfig {
        budget_mb,
        enabled: ep != Ep::Cpu,
        probe: Arc::new(NvidiaProbe),
    };
    let mut runtime = Runtime::start(
        provider,
        audio_ring,
        feedback_ring,
        screen_ring,
        pool,
        idle_timeout,
        placement,
    )?;
    let mut buf: Vec<u8> = Vec::new();
    let stdin = unsafe { BorrowedFd::borrow_raw(0) };
    loop {
        while let Some(line) = take_line(&mut buf) {
            let (response, keep) = match serde_json::from_slice::<Command>(&line) {
                Ok(command) => {
                    let keep = matches!(command, Command::SetVocabulary { .. });
                    (runtime.handle(command), keep)
                }
                Err(error) => (Response::error(format!("bad command: {error}")), true),
            };
            write_line_fd(1, &response)?;
            if runtime.all_unloaded() && !keep {
                runtime.shutdown();
                return Ok(());
            }
        }
        let timeout = runtime.idle_wait();
        let mut fds = [PollFd::new(&stdin, PollFlags::IN)];
        poll_retry(&mut fds, timeout)?;
        if fds[0].revents().is_empty() {
            runtime.unload_expired();
            if runtime.all_unloaded() {
                runtime.shutdown();
                return Ok(());
            }
            continue;
        }
        let mut tmp = [0u8; 4096];
        match read_some_fd(0, &mut tmp)? {
            0 => break,
            n => buf.extend_from_slice(&tmp[..n]),
        }
    }
    runtime.shutdown();
    Ok(())
}

fn protocol_recv(stream: &UnixStream) -> Result<(Command, Vec<OwnedFd>, Vec<u8>)> {
    crate::protocol::recv_hello(stream).map_err(Error::from)
}

fn run_control(control: &mut Control, stop: &Stop, session: &mut Session) -> io::Result<()> {
    loop {
        while let Some(line) = control.take_line() {
            let response = match serde_json::from_slice::<Command>(&line) {
                Ok(command) => session.handle(command),
                Err(error) => Response::error(format!("bad command: {error}")),
            };
            control.write_line(&response)?;
        }
        let timeout = session.idle_wait();
        let mut fds = [
            PollFd::new(control.stream(), PollFlags::IN),
            PollFd::new(&stop.fd, PollFlags::IN),
        ];
        poll_retry(&mut fds, timeout)?;
        if stop.is_stopped() || !fds[1].revents().is_empty() {
            return Ok(());
        }
        session.unload_expired();
        if !fds[0].revents().is_empty() && !control.read_more()? {
            return Ok(());
        }
    }
}

fn parse_decode_reason(reason: &str) -> std::result::Result<lupa_stream::DecodeReason, String> {
    let key = reason.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    match key.as_str() {
        "reflex" => Ok(lupa_stream::DecodeReason::Reflex),
        "voice_request" | "voicerequest" | "voice" => Ok(lupa_stream::DecodeReason::VoiceRequest),
        "proactive_check" | "proactivecheck" | "proactive" => {
            Ok(lupa_stream::DecodeReason::ProactiveCheck)
        }
        _ => Err(format!("unknown decode reason {reason}")),
    }
}

struct Session {
    idle_timeout: Duration,
    activity: Arc<Activity>,
    shared: Arc<Shared>,
    ears_queue: Arc<CommandQueue<EarsCmd>>,
    eyes_queue: Arc<CommandQueue<EyesCmd>>,
    omni_queue: Arc<CommandQueue<OmniCmd>>,
    omni_loaded_flag: Arc<AtomicBool>,
    omni_busy: Arc<AtomicBool>,
    loaded: Residency,
    voice: Arc<Voice>,
    voice_plan: Arc<VoicePlan>,
    planner: Planner,
    speaking: Arc<Speaking>,
    speak_streams: HashMap<u64, Sender<String>>,
    vocabulary: Vec<String>,
}

impl Session {
    fn idle_ns(&self) -> u64 {
        self.idle_timeout.as_nanos().min(u128::from(u64::MAX)) as u64
    }

    fn deadline(&self) -> Option<u64> {
        let idle = self.idle_ns();
        let mut earliest: Option<u64> = None;
        let mut consider = |loaded: bool, pinned: bool, last: u64| {
            if loaded && !pinned {
                let deadline = last.saturating_add(idle);
                earliest = Some(earliest.map_or(deadline, |current| current.min(deadline)));
            }
        };
        consider(self.loaded.ears, self.shared.active(), self.activity.ears.load(Ordering::Acquire));
        consider(self.loaded.voice, self.speaking.is_active(), self.activity.voice.load(Ordering::Acquire));
        consider(self.loaded.eyes, false, self.activity.eyes.load(Ordering::Acquire));
        consider(
            self.loaded.omni,
            self.omni_busy.load(Ordering::Acquire),
            self.activity.omni.load(Ordering::Acquire),
        );
        earliest
    }

    fn idle_wait(&self) -> Option<Duration> {
        self.deadline().map(|deadline| {
            Duration::from_nanos(deadline.saturating_sub(now_ns()).max(1))
        })
    }

    fn unload_expired(&mut self) {
        let Some(deadline) = self.deadline() else {
            return;
        };
        if now_ns() < deadline {
            return;
        }
        let now = now_ns();
        let idle = self.idle_ns();
        if self.loaded.ears
            && !self.shared.active()
            && now >= self.activity.ears.load(Ordering::Acquire).saturating_add(idle)
        {
            self.unload_ears();
        }
        if self.loaded.voice
            && !self.speaking.is_active()
            && now >= self.activity.voice.load(Ordering::Acquire).saturating_add(idle)
        {
            self.unload_voice();
        }
        if self.loaded.eyes
            && now >= self.activity.eyes.load(Ordering::Acquire).saturating_add(idle)
        {
            self.unload_eyes();
        }
        if self.loaded.omni
            && !self.omni_busy.load(Ordering::Acquire)
            && now >= self.activity.omni.load(Ordering::Acquire).saturating_add(idle)
        {
            self.unload_omni();
        }
    }

    fn sync_placements(&mut self) {
        self.loaded.placements = self.planner.placements();
    }

    fn clear_models(&mut self, models: &[Model]) {
        self.planner.clear(models);
        self.sync_placements();
    }

    fn commit_models(&mut self, models: &[Model], actual: Placements) {
        for &model in models {
            self.planner.set(model, actual.get(model));
        }
        self.sync_placements();
    }

    fn demote(&mut self, models: &[Model]) {
        if models.is_empty() {
            return;
        }
        let mut ears = false;
        let mut voice = false;
        let mut eyes = false;
        let mut omni = false;
        for &model in models {
            match model {
                Model::Wake | Model::Stt => ears = true,
                Model::Tts => voice = true,
                Model::Ocr | Model::Embed | Model::Detector => eyes = true,
                Model::Omni => omni = true,
            }
        }
        if ears {
            self.unload_ears();
        }
        if voice {
            self.unload_voice();
        }
        if eyes {
            self.unload_eyes();
        }
        if omni {
            self.unload_omni();
        }
    }

    fn admit_models(&mut self, models: &[Model]) -> Placements {
        let mut plan = Placements::default();
        for &model in models {
            let admission = self.planner.admit(model);
            self.demote(&admission.demote);
            plan.set(model, admission.placement);
        }
        plan
    }

    fn ears_load(&self, plan: &Placements) -> std::result::Result<Placements, String> {
        let (ack, reply) = mpsc::sync_channel(1);
        self.ears_queue.push(EarsCmd::Load(*plan, ack));
        reply
            .recv()
            .map_err(|_| "ears thread closed".to_string())?
    }

    fn eyes_load(&self, plan: &Placements) -> std::result::Result<Placements, String> {
        let (ack, reply) = mpsc::sync_channel(1);
        self.eyes_queue.push(EyesCmd::Load(*plan, ack));
        reply
            .recv()
            .map_err(|_| "eyes thread closed".to_string())?
    }

    fn omni_load(&self, plan: &Placements) -> std::result::Result<Placements, String> {
        let (ack, reply) = mpsc::sync_channel(1);
        self.omni_queue.push(OmniCmd::Load(*plan, ack));
        reply
            .recv()
            .map_err(|_| "omni thread closed".to_string())?
    }

    fn load_ears(&mut self) -> std::result::Result<(), String> {
        if self.loaded.ears {
            return Ok(());
        }
        let models = [Model::Wake, Model::Stt];
        let plan = self.admit_models(&models);
        let mut result = self.ears_load(&plan);
        if result.is_err() && plan.any_gpu() {
            result = self.ears_load(&plan.cpu_fallback());
        }
        match result {
            Ok(actual) => {
                self.commit_models(&models, actual);
                self.loaded.ears = true;
                self.activity.touch_ears();
                Ok(())
            }
            Err(error) => {
                self.clear_models(&models);
                Err(error)
            }
        }
    }

    fn unload_ears(&mut self) {
        self.shared.listening.store(false, Ordering::Release);
        self.shared.ptt.store(false, Ordering::Release);
        if self.loaded.ears {
            let (ack, reply) = mpsc::sync_channel(1);
            self.ears_queue.push(EarsCmd::Unload(ack));
            let _ = reply.recv();
            crate::trim_heap();
            self.loaded.ears = false;
        }
        self.clear_models(&[Model::Wake, Model::Stt]);
    }

    fn load_eyes(&mut self) -> std::result::Result<(), String> {
        if self.loaded.eyes {
            return Ok(());
        }
        let models = [Model::Ocr, Model::Embed, Model::Detector];
        let plan = self.admit_models(&models);
        let mut result = self.eyes_load(&plan);
        if result.is_err() && plan.any_gpu() {
            result = self.eyes_load(&plan.cpu_fallback());
        }
        match result {
            Ok(actual) => {
                self.commit_models(&models, actual);
                self.loaded.eyes = true;
                self.activity.touch_eyes();
                Ok(())
            }
            Err(error) => {
                self.clear_models(&models);
                Err(error)
            }
        }
    }

    fn unload_eyes(&mut self) {
        if self.loaded.eyes {
            let (ack, reply) = mpsc::sync_channel(1);
            self.eyes_queue.push(EyesCmd::Unload(ack));
            let _ = reply.recv();
            crate::trim_heap();
            self.loaded.eyes = false;
        }
        self.clear_models(&[Model::Ocr, Model::Embed, Model::Detector]);
    }

    fn load_omni(&mut self) -> std::result::Result<(), String> {
        if self.loaded.omni {
            return Ok(());
        }
        let models = [Model::Omni];
        let plan = self.admit_models(&models);
        let mut result = self.omni_load(&plan);
        if result.is_err() && plan.any_gpu() {
            result = self.omni_load(&plan.cpu_fallback());
        }
        match result {
            Ok(actual) => {
                self.commit_models(&models, actual);
                self.loaded.omni = true;
                self.activity.touch_omni();
                Ok(())
            }
            Err(error) => {
                self.clear_models(&models);
                Err(error)
            }
        }
    }

    fn unload_omni(&mut self) {
        if self.loaded.omni {
            self.omni_loaded_flag.store(false, Ordering::Release);
            let (ack, reply) = mpsc::sync_channel(1);
            self.omni_queue.push(OmniCmd::Unload(ack));
            let _ = reply.recv();
            crate::trim_heap();
            self.loaded.omni = false;
        }
        self.omni_busy.store(false, Ordering::Release);
        self.clear_models(&[Model::Omni]);
    }

    fn try_voice(&self, placement: Placement) -> std::result::Result<Placement, String> {
        *self.voice_plan.requested.lock().unwrap() = placement;
        *self.voice_plan.actual.lock().unwrap() = Placement::Off;
        match self.voice.warm() {
            Ok(()) => {
                let actual = *self.voice_plan.actual.lock().unwrap();
                Ok(if actual == Placement::Off { placement } else { actual })
            }
            Err(error) => {
                self.voice.unload();
                Err(error.to_string())
            }
        }
    }

    fn load_voice(&mut self) -> std::result::Result<(), String> {
        if self.loaded.voice {
            return Ok(());
        }
        let admission = self.planner.admit(Model::Tts);
        self.demote(&admission.demote);
        let result = match self.try_voice(admission.placement) {
            Ok(actual) => Ok(actual),
            Err(_) if admission.placement == Placement::Gpu => self.try_voice(Placement::Cpu),
            Err(error) => Err(error),
        };
        match result {
            Ok(actual) => {
                self.planner.set(Model::Tts, actual);
                self.sync_placements();
                self.loaded.voice = true;
                self.activity.touch_voice();
                Ok(())
            }
            Err(error) => {
                self.clear_models(&[Model::Tts]);
                Err(error)
            }
        }
    }

    fn unload_voice(&mut self) {
        if self.loaded.voice {
            self.speak_streams.clear();
            self.voice.cut();
            self.speaking.set_active(false);
            self.voice.unload();
            crate::trim_heap();
            self.loaded.voice = false;
        }
        self.clear_models(&[Model::Tts]);
    }

    fn ears_command(
        &mut self,
        cmd: impl FnOnce(SyncSender<std::result::Result<(), String>>) -> EarsCmd,
    ) -> std::result::Result<(), String> {
        let (ack, reply) = mpsc::sync_channel(1);
        self.ears_queue.push(cmd(ack));
        reply.recv().map_err(|_| "ears thread closed".to_string())?
    }

    fn handle(&mut self, command: Command) -> Response {
        match command {
            Command::Hello { .. } => Response::error("already greeted"),
            Command::Warm {
                ears,
                voice,
                eyes,
                omni,
            } => {
                if ears && let Err(error) = self.load_ears() {
                    return Response::error(error);
                }
                if voice && let Err(error) = self.load_voice() {
                    return Response::error(error);
                }
                if eyes && let Err(error) = self.load_eyes() {
                    return Response::error(error);
                }
                if omni && let Err(error) = self.load_omni() {
                    return Response::error(error);
                }
                Response::ok()
                    .with_residency(self.loaded)
                    .with_vram(self.planner.status())
            }
            Command::Unload => {
                self.unload_ears();
                self.unload_voice();
                self.unload_eyes();
                self.unload_omni();
                Response::ok()
                    .with_residency(self.loaded)
                    .with_vram(self.planner.status())
            }
            Command::Listen { mode, down } => self.handle_listen(&mode, down),
            Command::SetVocabulary { words } => {
                self.vocabulary = words.clone();
                let (ack, reply) = mpsc::sync_channel(1);
                self.ears_queue.push(EarsCmd::SetVocabulary(words, ack));
                match reply.recv() {
                    Ok(Ok(())) => Response::ok(),
                    Ok(Err(error)) => Response::error(error),
                    Err(_) => Response::error("ears thread closed"),
                }
            }
            Command::Speak { id, text, end } => self.handle_speak(id, &text, end.unwrap_or(true)),
            Command::Cut => {
                self.speak_streams.clear();
                self.voice.cut();
                self.speaking.set_active(false);
                self.activity.touch_voice();
                if self.loaded.omni {
                    self.omni_queue.push(OmniCmd::Cancel);
                    self.activity.touch_omni();
                }
                Response::ok()
            }
            Command::Ocr { window } => {
                if !self.loaded.eyes {
                    return Response::error("eyes is not loaded");
                }
                let (reply_tx, reply_rx) = mpsc::sync_channel(1);
                self.eyes_queue.push(EyesCmd::Ocr {
                    window,
                    reply: reply_tx,
                });
                match reply_rx.recv() {
                    Ok(Ok(count)) => {
                        let mut response = Response::ok();
                        response.count = Some(count);
                        response
                    }
                    Ok(Err(error)) => Response::error(error),
                    Err(_) => Response::error("eyes thread closed"),
                }
            }
            Command::Embed {
                window,
                rects,
                texts,
            } => {
                if !self.loaded.eyes {
                    return Response::error("eyes is not loaded");
                }
                let rects: Vec<Rect> = rects
                    .into_iter()
                    .map(|r| Rect::new(r[0], r[1], r[2], r[3]))
                    .collect();
                let (reply_tx, reply_rx) = mpsc::sync_channel(1);
                self.eyes_queue.push(EyesCmd::Embed {
                    window,
                    rects,
                    texts,
                    reply: reply_tx,
                });
                match reply_rx.recv() {
                    Ok(Ok(vectors)) => {
                        let mut response = Response::ok();
                        response.vectors = Some(vectors);
                        response
                    }
                    Ok(Err(error)) => Response::error(error),
                    Err(_) => Response::error("eyes thread closed"),
                }
            }
            Command::OmniText { t_ns, text } => {
                if !self.loaded.omni {
                    return Response::error("omni is not loaded");
                }
                self.omni_queue.push(OmniCmd::Text { t_ns, text });
                self.activity.touch_omni();
                Response::ok()
            }
            Command::OmniAsk { id, question } => {
                if !self.loaded.omni {
                    return Response::error("omni is not loaded");
                }
                self.omni_busy.store(true, Ordering::Release);
                self.omni_queue.push(OmniCmd::Ask { id, question });
                self.activity.touch_omni();
                Response::ok()
            }
            Command::OmniDecode { reason } => {
                if !self.loaded.omni {
                    return Response::error("omni is not loaded");
                }
                let reason = match parse_decode_reason(&reason) {
                    Ok(reason) => reason,
                    Err(error) => return Response::error(error),
                };
                self.omni_busy.store(true, Ordering::Release);
                self.omni_queue.push(OmniCmd::Decode(reason));
                self.activity.touch_omni();
                Response::ok()
            }
            Command::Status => {
                let mut response = Response::ok()
                    .with_residency(self.loaded)
                    .with_vram(self.planner.status());
                response.listening = Some(self.shared.active());
                response
            }
        }
    }

    fn handle_listen(&mut self, mode: &str, down: bool) -> Response {
        match mode {
            "on" => {
                if let Err(error) = self.load_ears() {
                    return Response::error(error);
                }
                if let Err(error) = self.ears_command(|ack| EarsCmd::Listen(true, ack)) {
                    return Response::error(error);
                }
                self.shared.listening.store(true, Ordering::Release);
                self.activity.touch_ears();
                Response::ok()
            }
            "off" => {
                if self.loaded.ears
                    && let Err(error) = self.ears_command(|ack| EarsCmd::Listen(false, ack))
                {
                    return Response::error(error);
                }
                self.shared.listening.store(false, Ordering::Release);
                self.activity.touch_ears();
                Response::ok()
            }
            "toggle" => {
                if let Err(error) = self.load_ears() {
                    return Response::error(error);
                }
                let next = !self.shared.listening.load(Ordering::Acquire);
                if let Err(error) = self.ears_command(|ack| EarsCmd::Listen(next, ack)) {
                    return Response::error(error);
                }
                self.shared.listening.store(next, Ordering::Release);
                self.activity.touch_ears();
                Response::ok()
            }
            "ptt" => {
                if down {
                    if let Err(error) = self.load_ears() {
                        return Response::error(error);
                    }
                    if let Err(error) = self.ears_command(|ack| EarsCmd::Ptt(true, ack)) {
                        return Response::error(error);
                    }
                    self.shared.ptt.store(true, Ordering::Release);
                } else {
                    if self.loaded.ears
                        && let Err(error) = self.ears_command(|ack| EarsCmd::Ptt(false, ack))
                    {
                        return Response::error(error);
                    }
                    self.shared.ptt.store(false, Ordering::Release);
                }
                self.activity.touch_ears();
                Response::ok()
            }
            _ => Response::error(format!("unknown listen mode {mode}")),
        }
    }

    fn handle_speak(&mut self, id: u64, text: &str, end: bool) -> Response {
        if !self.loaded.voice {
            return Response::error("voice is not loaded");
        }
        if !self.speak_streams.contains_key(&id) {
            let (tx, rx) = mpsc::channel();
            if let Err(error) = self.voice.speak(rx) {
                return Response::error(error.to_string());
            }
            self.speak_streams.insert(id, tx);
        }
        let sent = self
            .speak_streams
            .get(&id)
            .is_some_and(|tx| tx.send(text.to_string()).is_ok());
        if !sent {
            self.speak_streams.remove(&id);
            return Response::error("speak stream closed");
        }
        if end {
            self.speak_streams.remove(&id);
        }
        self.activity.touch_voice();
        Response::ok()
    }
}

