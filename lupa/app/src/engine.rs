use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lupa_agent::Orchestrator;
use lupa_ears::capture::Capture;
use lupa_engine::{EngineClient, EngineConfig, EngineEvent, EngineStatus, Listen, Residency};
use lupa_eyes::{ElementKind, Rect, Rgba};
use lupa_mind::Action;

use crate::diag;
use crate::omni::DirectActions;
use crate::shared::Shared;
use crate::util::{Shutdown, truncate_bytes};

#[derive(Clone, Debug)]
pub struct EngineDetection {
    pub rect: Rect,
    pub kind: ElementKind,
    pub score: f32,
    pub text: Option<String>,
}

struct PendingOcr {
    window: u64,
    detections: Mutex<Vec<EngineDetection>>,
    cv: Condvar,
}

enum AskKind {
    Triage {
        request: String,
        window: u64,
    },
    Completion {
        reply: SyncSender<Result<String, String>>,
    },
}

struct PendingAsk {
    kind: AskKind,
    deadline: Instant,
}

enum OmniDecision {
    Act(String),
    Say(String),
    Pass,
}

const OMNI_TRIAGE_GRAMMAR: &str = "root ::= \"ACT: \" line | \"SAY: \" line | \"PASS\"\nline ::= [^\\n]+\n";

fn omni_ask_prompt(request: &str, context: Option<&str>) -> String {
    let mut prompt = format!(
        "User request: {}\n\nReply with exactly one of:\nACT: <action>\nSAY: <text>\nPASS\nUse ACT only for one action in this grammar: click #N, type #N \"...\", key chord, scroll #N direction amount, wait text \"...\", delegate \"...\", say \"...\", point \"target\", tool ID on|off, done. Use SAY for a short spoken reply to a question. Use PASS if the request should go to the slower planner.",
        request.trim()
    );
    if let Some(context) = context
        && !context.trim().is_empty()
    {
        prompt.push_str("\n\n");
        prompt.push_str(context);
    }
    prompt
}

fn parse_omni_answer(text: &str) -> OmniDecision {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix("ACT:") {
        return OmniDecision::Act(rest.trim().to_owned());
    }
    if let Some(rest) = trimmed.strip_prefix("SAY:") {
        return OmniDecision::Say(rest.trim().to_owned());
    }
    OmniDecision::Pass
}

enum EngineJob {
    Listen {
        mode: Listen,
        shared: Arc<Shared>,
        fallback: bool,
    },
    OmniCancel,
}

struct EngineInner {
    client: EngineClient,
    windows: Mutex<HashMap<u64, u32>>,
    next_stream: AtomicU32,
    pending_ocr: Mutex<Option<Arc<PendingOcr>>>,
    loaded: Mutex<Residency>,
    pending_asks: Mutex<HashMap<u64, PendingAsk>>,
    next_ask: AtomicU64,
    ask_timeout: Duration,
    omni_enabled: bool,
    direct_actions: Arc<DirectActions>,
    shutdown: Shutdown,
    job_tx: Sender<EngineJob>,
    log_dir: PathBuf,
}

#[derive(Clone)]
pub struct EngineHandle {
    inner: Arc<EngineInner>,
}

fn engine_socket(socket: Option<PathBuf>) -> PathBuf {
    if let Some(path) = socket {
        return path;
    }
    if let Some(path) = env::var_os("LUPA_ENGINE_SOCKET").filter(|value| !value.is_empty()) {
        return PathBuf::from(path);
    }
    EngineConfig::default_socket_path()
}

fn connect_engine(
    path: &Path,
    bin: Option<PathBuf>,
    timeout: Duration,
    shutdown: &Shutdown,
    log_dir: &Path,
) -> Option<EngineClient> {
    if let Ok(client) = EngineClient::connect_to(path) {
        return Some(client);
    }
    let bin = bin
        .or_else(|| env::var_os("LUPA_ENGINE_BIN").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("lupa-engine"));
    let mut command = Command::new(&bin);
    command
        .env("LUPA_ENGINE_SOCKET", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            diag::line(log_dir, "lupa.log", &format!("engine unavailable: {error}"));
            return None;
        }
    };
    let log_path = diag::engine_log(log_dir);
    if let Some(stdout) = child.stdout.take() {
        diag::spawn_pump(stdout, log_path.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        diag::spawn_pump(stderr, log_path);
    }
    thread::Builder::new()
        .name("lupa-engine-reap".to_owned())
        .spawn(move || {
            let _ = child.wait();
        })
        .ok();
    let deadline = Instant::now() + timeout;
    loop {
        if shutdown.is_set() {
            return None;
        }
        match EngineClient::connect_to(path) {
            Ok(client) => return Some(client),
            Err(_) => {
                if Instant::now() >= deadline {
                    diag::line(log_dir, "lupa.log", "engine spawn timed out");
                    return None;
                }
                thread::yield_now();
            }
        }
    }
}

impl EngineInner {
    fn ensure_loaded(&self, ears: bool, eyes: bool, omni: bool) -> Result<(), String> {
        let loaded = *self.loaded.lock().unwrap();
        let need_ears = ears && !loaded.ears;
        let need_eyes = eyes && !loaded.eyes;
        let need_omni = omni && !loaded.omni;
        if !need_ears && !need_eyes && !need_omni {
            return Ok(());
        }
        let residency = self
            .client
            .warm_with(need_ears, need_eyes, need_omni)
            .map_err(|error| error.to_string())?;
        *self.loaded.lock().unwrap() = residency;
        Ok(())
    }

    fn omni_loaded(&self) -> bool {
        self.loaded.lock().unwrap().omni
    }

    fn omni_ready(&self) -> bool {
        self.omni_enabled && self.omni_loaded()
    }

    fn listen_now(&self, mode: Listen) -> Result<EngineStatus, String> {
        let activating = match mode {
            Listen::Off => false,
            Listen::Ptt(down) => down,
            Listen::On | Listen::Toggle => true,
        };
        if activating
            && self.omni_enabled
            && let Err(error) = self.ensure_loaded(true, false, true)
        {
            diag::line(
                &self.log_dir,
                "lupa.log",
                &format!("omni warm failed: {error}"),
            );
        }
        self.client
            .listen(mode)
            .map_err(|error| error.to_string())?;
        let status = self.client.status().map_err(|error| error.to_string())?;
        *self.loaded.lock().unwrap() = status.residency;
        Ok(status)
    }

    fn push_text(&self, t_ns: u64, text: &str) {
        if !self.omni_ready() {
            return;
        }
        if let Err(error) = self.client.omni_text(t_ns, text) {
            diag::line(&self.log_dir, "lupa.log", &format!("omni text: {error}"));
        }
    }

    fn ask_omni(&self, request: &str, window: u64, context: Option<&str>) -> Result<u64, String> {
        let id = self.next_ask.fetch_add(1, Ordering::Relaxed);
        let mut pending = self.pending_asks.lock().unwrap();
        pending.retain(|_, ask| !matches!(ask.kind, AskKind::Triage { .. }));
        pending.insert(
            id,
            PendingAsk {
                kind: AskKind::Triage {
                    request: request.to_owned(),
                    window,
                },
                deadline: Instant::now() + self.ask_timeout,
            },
        );
        drop(pending);
        match self.client.omni_ask_with(
            id,
            &omni_ask_prompt(request, context),
            Some(OMNI_TRIAGE_GRAMMAR),
        ) {
            Ok(()) => Ok(id),
            Err(error) => {
                self.pending_asks.lock().unwrap().remove(&id);
                Err(error.to_string())
            }
        }
    }

    fn ask_completion(
        &self,
        question: &str,
        grammar: Option<&str>,
        timeout: Duration,
    ) -> Result<String, String> {
        if !self.omni_loaded() {
            self.ensure_loaded(false, false, true)?;
        }
        let id = self.next_ask.fetch_add(1, Ordering::Relaxed);
        let (reply, receiver) = mpsc::sync_channel(1);
        let deadline = Instant::now() + timeout;
        self.pending_asks.lock().unwrap().insert(
            id,
            PendingAsk {
                kind: AskKind::Completion { reply },
                deadline,
            },
        );
        if let Err(error) = self.client.omni_ask_with(id, question, grammar) {
            self.pending_asks.lock().unwrap().remove(&id);
            return Err(error.to_string());
        }
        match receiver.recv_timeout(timeout) {
            Ok(result) => result,
            Err(_) => {
                self.pending_asks.lock().unwrap().remove(&id);
                Err("omni timeout".to_owned())
            }
        }
    }

    fn take_pending_ask(&self, id: u64) -> Option<PendingAsk> {
        self.pending_asks.lock().unwrap().remove(&id)
    }

    fn expire_asks(&self) -> Vec<PendingAsk> {
        let now = Instant::now();
        let mut pending = self.pending_asks.lock().unwrap();
        let ids: Vec<u64> = pending
            .iter()
            .filter(|(_, ask)| now >= ask.deadline)
            .map(|(id, _)| *id)
            .collect();
        ids.into_iter()
            .filter_map(|id| pending.remove(&id))
            .collect()
    }

    fn stream_id(&self, window: u64) -> u32 {
        let mut windows = self.windows.lock().unwrap();
        if let Some(id) = windows.get(&window) {
            return *id;
        }
        let id = loop {
            let candidate = self.next_stream.fetch_add(1, Ordering::Relaxed);
            if candidate != 0 {
                break candidate;
            }
        };
        windows.insert(window, id);
        id
    }

    fn ocr_frame(&self, window: u64, frame: &Rgba) -> Result<Vec<EngineDetection>, String> {
        self.ensure_loaded(false, true, false)?;
        let stream = self.stream_id(window);
        let pending = Arc::new(PendingOcr {
            window: u64::from(stream),
            detections: Mutex::new(Vec::new()),
            cv: Condvar::new(),
        });
        {
            let mut slot = self.pending_ocr.lock().unwrap();
            *slot = Some(pending.clone());
        }
        let result = (|| -> Result<Vec<EngineDetection>, String> {
            self.client
                .send_frame(u64::from(stream), frame)
                .map_err(|error| error.to_string())?;
            let count = self
                .client
                .ocr(u64::from(stream))
                .map_err(|error| error.to_string())?;
            if count == 0 {
                return Ok(Vec::new());
            }
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut detections = pending.detections.lock().unwrap();
            while detections.len() < count {
                if self.shutdown.is_set() {
                    break;
                }
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                let remaining = deadline - now;
                let (guard, _) = pending.cv.wait_timeout(detections, remaining).unwrap();
                detections = guard;
            }
            Ok(std::mem::take(&mut *detections))
        })();
        {
            let mut slot = self.pending_ocr.lock().unwrap();
            if slot
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &pending))
            {
                *slot = None;
            }
        }
        result
    }
}

impl EngineHandle {
    pub fn listen_async(
        &self,
        mode: Listen,
        shared: Arc<Shared>,
        fallback: bool,
    ) -> Result<(), String> {
        self.inner
            .job_tx
            .send(EngineJob::Listen {
                mode,
                shared,
                fallback,
            })
            .map_err(|error| error.to_string())
    }

    pub fn omni_loaded(&self) -> bool {
        self.inner.omni_loaded()
    }

    pub fn omni_available(&self) -> bool {
        self.inner.omni_enabled || self.inner.omni_loaded()
    }

    pub fn ensure_omni_loaded(&self) -> Result<(), String> {
        self.inner.ensure_loaded(false, false, true)
    }

    pub fn omni_text(&self, t_ns: u64, text: &str) -> Result<(), String> {
        if !self.inner.omni_ready() {
            return Ok(());
        }
        self.inner
            .client
            .omni_text(t_ns, text)
            .map_err(|error| error.to_string())
    }

    pub fn send_omni_frame(&self, t_ns: u64, frame: &Rgba) -> Result<(), String> {
        self.inner
            .client
            .send_omni_frame(t_ns, frame)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    pub fn omni_cancel(&self) -> Result<(), String> {
        self.inner
            .job_tx
            .send(EngineJob::OmniCancel)
            .map_err(|error| error.to_string())
    }

    pub fn ask_gemma(
        &self,
        question: &str,
        grammar: Option<&str>,
        timeout: Duration,
    ) -> Result<String, String> {
        self.inner.ask_completion(question, grammar, timeout)
    }

    pub fn ocr_frame(
        &self,
        window: u64,
        frame: &Rgba,
    ) -> Result<Vec<EngineDetection>, String> {
        self.inner.ocr_frame(window, frame)
    }
}

pub struct EngineSetup {
    pub omni: bool,
    pub audio_capture: bool,
    pub timeout: Duration,
    pub ask_timeout: Duration,
    pub direct_actions: Arc<DirectActions>,
}

pub fn start(
    socket: Option<PathBuf>,
    bin: Option<PathBuf>,
    setup: EngineSetup,
    shared: Arc<Shared>,
    orchestrator: Arc<Orchestrator>,
    shutdown: Shutdown,
) -> (Option<EngineHandle>, Vec<JoinHandle<()>>) {
    let EngineSetup {
        omni: omni_enabled,
        audio_capture,
        timeout,
        ask_timeout,
        direct_actions,
    } = setup;
    let path = engine_socket(socket);
    let log_dir = shared.log_dir().to_path_buf();
    let Some(client) = connect_engine(&path, bin, timeout, &shutdown, &log_dir) else {
        return (None, Vec::new());
    };
    let initial_status = client.status().ok();
    let loaded = initial_status
        .as_ref()
        .map(|status| status.residency)
        .unwrap_or_default();
    if let Some(status) = &initial_status {
        let loaded = status.residency;
        let vram = status.vram;
        shared.update_state(move |state| {
            state.omni_loaded = loaded.omni;
            state.placements = loaded.placements;
            state.vram = vram;
        });
    }
    let (job_tx, job_rx) = mpsc::channel();
    let inner = Arc::new(EngineInner {
        client,
        windows: Mutex::new(HashMap::new()),
        next_stream: AtomicU32::new(1),
        pending_ocr: Mutex::new(None),
        loaded: Mutex::new(loaded),
        pending_asks: Mutex::new(HashMap::new()),
        next_ask: AtomicU64::new(1),
        ask_timeout,
        omni_enabled,
        direct_actions,
        shutdown: shutdown.clone(),
        job_tx,
        log_dir,
    });
    let handle = EngineHandle {
        inner: inner.clone(),
    };
    let mut handles = Vec::new();
    {
        let inner = inner.clone();
        let shared = shared.clone();
        let orchestrator = orchestrator.clone();
        let shutdown = shutdown.clone();
        let handle = thread::Builder::new()
            .name("lupa-engine-events".to_owned())
            .spawn(move || engine_event_loop(inner, shared, orchestrator, shutdown))
            .ok();
        if let Some(handle) = handle {
            handles.push(handle);
        }
    }
    {
        let inner = inner.clone();
        let shutdown = shutdown.clone();
        let handle = thread::Builder::new()
            .name("lupa-engine-jobs".to_owned())
            .spawn(move || command_loop(inner, job_rx, shutdown))
            .ok();
        if let Some(handle) = handle {
            handles.push(handle);
        }
    }
    if audio_capture {
        let inner = inner.clone();
        let shared = shared.clone();
        let shutdown = shutdown.clone();
        let handle = thread::Builder::new()
            .name("lupa-engine-audio".to_owned())
            .spawn(move || audio_loop(inner, shared, shutdown))
            .ok();
        if let Some(handle) = handle {
            handles.push(handle);
        }
    }
    (Some(handle), handles)
}

fn command_loop(
    inner: Arc<EngineInner>,
    receiver: mpsc::Receiver<EngineJob>,
    shutdown: Shutdown,
) {
    loop {
        if shutdown.is_set() {
            break;
        }
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(EngineJob::Listen {
                mode,
                shared,
                fallback,
            }) => match inner.listen_now(mode) {
                Ok(status) => {
                    let omni = status.residency.omni;
                    let placements = status.residency.placements;
                    let vram = status.vram;
                    let listening = status.listening;
                    shared.update_state(move |state| {
                        state.listening = listening;
                        state.omni_loaded = omni;
                        state.placements = placements;
                        state.vram = vram;
                    });
                }
                Err(error) => {
                    diag::line(shared.log_dir(), "lupa.log", &format!("engine listen: {error}"));
                    let omni = inner.omni_loaded();
                    let loaded = *inner.loaded.lock().unwrap();
                    shared.update_state(move |state| {
                        state.listening = fallback;
                        state.omni_loaded = omni;
                        state.placements = loaded.placements;
                    });
                }
            },
            Ok(EngineJob::OmniCancel) => {
                if let Err(error) = inner.client.omni_cancel() {
                    diag::line(
                        &inner.log_dir,
                        "lupa.log",
                        &format!("engine omni cancel: {error}"),
                    );
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn mic_levels(samples: &[f32]) -> [f64; 5] {
    let mut levels = [0.0f64; 5];
    if samples.is_empty() {
        return levels;
    }
    let segment = (samples.len() / 5).max(1);
    for (index, level) in levels.iter_mut().enumerate() {
        let start = index * segment;
        let end = (start + segment).min(samples.len());
        if start >= end {
            continue;
        }
        let energy = samples[start..end]
            .iter()
            .map(|value| {
                let value = f64::from(*value);
                value * value
            })
            .sum::<f64>()
            / (end - start) as f64;
        *level = energy.sqrt().clamp(0.0, 1.0);
    }
    levels
}

fn audio_loop(inner: Arc<EngineInner>, shared: Arc<Shared>, shutdown: Shutdown) {
    let (capture, mut consumer) = match Capture::start() {
        Ok(capture) => capture,
        Err(error) => {
            shared.log_app(&format!("microphone unavailable: {error}"));
            return;
        }
    };
    let _stream = capture;
    loop {
        if shutdown.is_set() {
            break;
        }
        while let Some(chunk) = consumer.pop() {
            let samples: &[f32] = &chunk.samples;
            let _ = inner.client.push_audio(chunk.t_ns, samples);
            let levels = mic_levels(samples);
            shared.update_state(|state| {
                state.levels = levels;
            });
        }
        if shutdown.is_set() {
            break;
        }
        match consumer.wait(Some(Duration::from_millis(100))) {
            Ok(true) => {}
            Ok(false) => {}
            Err(_) => break,
        }
    }
}

fn submit_slow(shared: &Arc<Shared>, orchestrator: &Arc<Orchestrator>, text: String) {
    let windows = shared.plan_windows();
    let orchestrator = orchestrator.clone();
    let _ = thread::Builder::new()
        .name("lupa-plan".to_owned())
        .spawn(move || {
            let _ = orchestrator.submit(&text, &windows);
        });
}

#[allow(unreachable_patterns)]
fn engine_event_loop(
    inner: Arc<EngineInner>,
    shared: Arc<Shared>,
    orchestrator: Arc<Orchestrator>,
    shutdown: Shutdown,
) {
    let events = inner.client.events();
    loop {
        if shutdown.is_set() {
            break;
        }
        let event = events.recv_timeout(Duration::from_millis(100));
        for ask in inner.expire_asks() {
            match ask.kind {
                AskKind::Triage { request, .. } => {
                    diag::line(&inner.log_dir, "lupa.log", "omni ask timed out");
                    submit_slow(&shared, &orchestrator, request);
                }
                AskKind::Completion { reply } => {
                    let _ = reply.send(Err("omni timeout".to_owned()));
                }
            }
        }
        let Some(event) = event else {
            continue;
        };
        match event {
            EngineEvent::Partial {
                text,
                predicted,
                confidence,
                ..
            } => {
                if !text.trim().is_empty() {
                    shared.clear_lupa_strokes();
                }
                shared.update_state(|state| {
                    state.partial = truncate_bytes(&text, 1000).to_owned();
                });
                if predicted && confidence >= 0.9 {
                    let target = shared.target_window();
                    let _ = orchestrator.fast_path_in(&text, target);
                }
            }
            EngineEvent::Final { text, t_ns } => {
                shared.clear_lupa_strokes();
                shared.update_state(|state| {
                    state.transcript = truncate_bytes(&text, 4000).to_owned();
                    state.partial.clear();
                });
                inner.push_text(t_ns, &format!("user: {text}"));
                if !orchestrator.is_locked() && !text.trim().is_empty() {
                    if shared.toggle_tool_intent(&text) {
                        continue;
                    }
                    let target = shared.target_window();
                    let window = if target != 0 {
                        target
                    } else {
                        shared.plan_windows().into_iter().next().unwrap_or(0)
                    };
                    shared.prepare_request_ink(window);
                    if let Some(element) = shared.click_this_target(&text, window) {
                        inner.direct_actions.submit(
                            &orchestrator,
                            format!("click #{}", element.0),
                            window,
                            &text,
                        );
                        shared.clear_active_ink();
                        continue;
                    }
                    let handled = orchestrator.fast_path_final(&text, target);
                    orchestrator.reset_fast_path();
                    if handled {
                        shared.clear_active_ink();
                        continue;
                    }
                    if inner.omni_ready() {
                        if let Some(frame) = shared.composite_ink_frame(window) {
                            let _ = inner
                                .client
                                .send_omni_frame(lupa_core::clock::now_ns(), &frame);
                        }
                        let context = shared.gemma_context_text();
                        match inner.ask_omni(&text, window, context.as_deref()) {
                            Ok(_) => continue,
                            Err(error) => {
                                diag::line(
                                    &inner.log_dir,
                                    "lupa.log",
                                    &format!("omni ask: {error}"),
                                );
                            }
                        }
                    }
                    submit_slow(&shared, &orchestrator, text);
                }
            }
            EngineEvent::Wake { .. } => {
                shared.update_state(|state| {
                    state.listening = true;
                });
            }
            EngineEvent::EotProb { .. } => {}
            EngineEvent::Detections {
                window,
                rect,
                kind,
                score,
                text,
            } => {
                let pending = inner.pending_ocr.lock().unwrap().clone();
                if let Some(pending) = pending
                    && pending.window == window
                {
                    pending.detections.lock().unwrap().push(EngineDetection {
                        rect: Rect::new(rect[0], rect[1], rect[2], rect[3]),
                        kind,
                        score,
                        text,
                    });
                    pending.cv.notify_all();
                }
            }
            EngineEvent::OmniAnswer { id, text } => {
                let Some(pending) = inner.take_pending_ask(id) else {
                    continue;
                };
                match pending.kind {
                    AskKind::Completion { reply } => {
                        let _ = reply.send(Ok(text));
                    }
                    AskKind::Triage { request, window } => {
                        match parse_omni_answer(&text) {
                            OmniDecision::Act(action) if Action::parse(&action).is_ok() => {
                                let window = if window != 0 {
                                    window
                                } else {
                                    shared.target_window()
                                };
                                inner.direct_actions.submit(
                                    &orchestrator,
                                    action,
                                    window,
                                    &request,
                                );
                            }
                            OmniDecision::Say(reply) if !reply.is_empty() => {
                                shared.say(0, &reply);
                            }
                            _ => submit_slow(&shared, &orchestrator, request),
                        }
                    }
                }
            }
            EngineEvent::OmniToken { .. } | EngineEvent::OmniDone { .. } => {}
            _ => {}
        }
    }
}
