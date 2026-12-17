pub mod a11y;
pub mod brain;
pub mod capture;
pub mod control;
pub mod cursor;
pub mod daemon;
pub mod delegates;
pub mod diag;
pub mod engine;
pub mod omni;
pub mod plugin;
pub mod shared;
pub mod ui;
pub mod util;

use std::fs;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use lupa_agent::{Config as OrchestratorConfig, FastCommand, InputOpSink, Orchestrator, StateSink};
use lupa_eyes::{Detection, Rect};
use lupa_hands::{ctrl, fb};
use lupa_intents::{ArgSpec, CommandId, LanguagePack};
use lupa_mcp::{ShutdownHandle, UnixServer};
use lupa_mind::{Backend, Client, OpencodeBackend, default_model_path};
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use serde_json::{Value, json};

use crate::control::ControlImpl;
use crate::cursor::CursorPump;
use crate::daemon::DaemonLink;
use crate::delegates::HarnessDelegator;
use crate::plugin::{FeedbackEvent, PluginLink};
use crate::shared::Shared;
use crate::util::{Mailbox, Shutdown, timespec};

const DEFAULT_MODEL: &str = "opencode/deepseek-v4.1-flash-free";

fn default_omni() -> bool {
    default_model_path().is_some_and(|path| path.exists())
}

pub use capture::WindowSpec;

pub type WindowLister = Arc<dyn Fn() -> Vec<capture::WindowSpec> + Send + Sync>;

pub struct Config {
    pub plugin_socket: Option<PathBuf>,
    pub daemon_socket: Option<PathBuf>,
    pub cmd_socket: Option<PathBuf>,
    pub mcp_socket: Option<PathBuf>,
    pub engine_socket: Option<PathBuf>,
    pub engine_bin: Option<PathBuf>,
    pub backend: Option<Arc<dyn Backend + Send + Sync>>,
    pub model: Option<String>,
    pub local_model: Option<PathBuf>,
    pub local_ngl: Option<u32>,
    pub local_binary: Option<PathBuf>,
    pub force_local: bool,
    pub log_dir: Option<PathBuf>,
    pub window_lister: Option<WindowLister>,
    pub omni: bool,
    pub omni_timeout: Duration,
    pub a11y: bool,
    pub a11y_timeout: Duration,
    pub a11y_provider: Option<Arc<dyn a11y::A11yProvider>>,
    pub act_via_a11y: bool,
    pub capture: bool,
    pub audio_capture: bool,
    pub plugin_timeout: Duration,
    pub engine_timeout: Duration,
    pub orchestrator: OrchestratorConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            plugin_socket: None,
            daemon_socket: None,
            cmd_socket: None,
            mcp_socket: None,
            engine_socket: None,
            engine_bin: None,
            backend: None,
            model: None,
            local_model: None,
            local_ngl: None,
            local_binary: None,
            force_local: false,
            log_dir: None,
            window_lister: None,
            omni: default_omni(),
            omni_timeout: Duration::from_secs(1),
            a11y: true,
            a11y_timeout: Duration::from_millis(500),
            a11y_provider: None,
            act_via_a11y: false,
            capture: true,
            audio_capture: true,
            plugin_timeout: Duration::from_millis(500),
            engine_timeout: Duration::from_millis(1500),
            orchestrator: OrchestratorConfig::default(),
        }
    }
}

#[derive(Debug)]
pub struct AppError(pub String);

impl std::fmt::Display for AppError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for AppError {}

impl From<io::Error> for AppError {
    fn from(error: io::Error) -> Self {
        Self(error.to_string())
    }
}

fn arg_kind(arg: ArgSpec) -> &'static str {
    match arg {
        ArgSpec::None => "none",
        ArgSpec::Target => "target",
        ArgSpec::Number => "number",
        ArgSpec::Text => "text",
    }
}

fn register_fast_commands(orchestrator: &Orchestrator) -> Vec<Value> {
    let pack = LanguagePack::english();
    let specs = [
        (CommandId(1), "click", "Click", ArgSpec::Target, FastCommand::ClickTarget),
        (CommandId(2), "press", "Press", ArgSpec::Number, FastCommand::ClickNumber),
        (CommandId(3), "type", "Type", ArgSpec::Text, FastCommand::TypeText),
    ];
    let mut commands = Vec::with_capacity(specs.len());
    for (id, key, label, arg, kind) in specs {
        orchestrator.register_fast_command(id, key, arg, kind);
        let mut phrases: Vec<String> = pack.phrases_for(key).map(str::to_owned).collect();
        if phrases.is_empty() {
            phrases.push(key.to_owned());
        }
        let risky = lupa_agent::find_risky_keyword(key).is_some();
        commands.push(json!({
            "id": key,
            "label": label,
            "phrases": phrases,
            "arg": arg_kind(arg),
            "risky": risky
        }));
    }
    commands
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn build_backend(config: &Config, log_dir: &Path) -> Arc<dyn Backend + Send + Sync> {
    let force = brain::force_local(config.force_local);
    let primary: Option<Arc<dyn Backend + Send + Sync>> = if force {
        None
    } else {
        let model = config.model.clone().unwrap_or_else(|| DEFAULT_MODEL.to_owned());
        match Client::discover(Duration::from_secs(2))
            .and_then(|client| OpencodeBackend::from_client(client, model))
        {
            Ok(backend) => Some(Arc::new(backend.with_timeout(Duration::from_secs(60)))),
            Err(error) => {
                diag::line(log_dir, "lupa.log", &format!("opencode unavailable: {error}"));
                None
            }
        }
    };
    brain::build(
        config.force_local,
        config.local_model.clone(),
        config.local_binary.clone(),
        config.local_ngl,
        primary,
        log_dir,
    )
}

struct AppPaths {
    cmd: PathBuf,
    mcp: PathBuf,
}

pub struct App {
    shared: Arc<Shared>,
    orchestrator: Arc<Orchestrator>,
    feedback_tx: mpsc::Sender<FeedbackEvent>,
    mcp_shutdown: ShutdownHandle,
    threads: Mutex<Vec<JoinHandle<()>>>,
    paths: AppPaths,
    stopped: AtomicBool,
}

impl App {
    pub fn start(config: Config) -> Result<Self, AppError> {
        let daemon_path = config
            .daemon_socket
            .clone()
            .unwrap_or_else(|| runtime_dir().join("yudaemond.sock"));
        let cmd_path = config
            .cmd_socket
            .clone()
            .unwrap_or_else(|| runtime_dir().join("lupa-cmd.sock"));
        let mcp_path = config
            .mcp_socket
            .clone()
            .unwrap_or_else(lupa_mcp::socket_path);
        let cmd_listener = ui::bind(&cmd_path)?;
        let mcp_server = UnixServer::bind(&mcp_path)?;
        let log_dir = config.log_dir.clone().unwrap_or_else(diag::default_dir);
        let shutdown = Shutdown::new().map_err(AppError::from)?;
        let capture_wake = Mailbox::new().map_err(AppError::from)?;
        let (feedback_tx, feedback_rx) = mpsc::channel();
        let mut threads: Vec<JoinHandle<()>> = Vec::new();
        let (daemon, daemon_handle) =
            DaemonLink::spawn(daemon_path.clone(), shutdown.clone()).map_err(AppError::from)?;
        threads.push(daemon_handle);
        let (cursor, cursor_handle) =
            CursorPump::spawn(daemon.clone(), shutdown.clone()).map_err(AppError::from)?;
        threads.push(cursor_handle);
        let plugin = PluginLink::new(
            config.plugin_socket.clone(),
            config.plugin_timeout,
            feedback_tx.clone(),
            shutdown.clone(),
            log_dir.clone(),
        );
        let shared = Arc::new(Shared::new(
            plugin,
            daemon,
            cursor,
            shutdown.clone(),
            log_dir.clone(),
            capture_wake,
        ));
        let inner_backend = config
            .backend
            .clone()
            .unwrap_or_else(|| build_backend(&config, &log_dir));
        let direct_actions = Arc::new(omni::DirectActions::new());
        let speak_shared = shared.clone();
        let speak: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |text: &str| {
            if let Some(engine) = speak_shared.engine() {
                let _ = engine.speak(text);
            }
        });
        let backend: Arc<dyn Backend + Send + Sync> = Arc::new(
            omni::DirectActionBackend::new(inner_backend, direct_actions.clone(), speak),
        );
        let mut orchestrator_config = config.orchestrator.clone();
        if orchestrator_config.delegator.is_none() {
            orchestrator_config.delegator = Some(Arc::new(HarnessDelegator::new(shared.clone())));
        }
        let input_sink: Arc<dyn InputOpSink> = shared.clone();
        let state_sink: Arc<dyn StateSink> = shared.clone();
        let orchestrator = Arc::new(Orchestrator::new(
            backend,
            input_sink,
            state_sink,
            orchestrator_config,
        ));
        let commands = register_fast_commands(&orchestrator);
        shared.set_commands(commands);
        shared.set_a11y_config(config.act_via_a11y);
        let a11y_handle = if config.a11y || config.a11y_provider.is_some() {
            match a11y::spawn(
                config.a11y_provider.clone(),
                config.a11y_timeout,
                shared.clone(),
                orchestrator.clone(),
                shutdown.clone(),
            ) {
                Ok((handle, thread)) => {
                    threads.push(thread);
                    Some(handle)
                }
                Err(error) => {
                    shared.log_app(&format!("a11y service: {error}"));
                    None
                }
            }
        } else {
            None
        };
        threads.push(a11y::spawn_actions(shared.clone(), shutdown.clone()));
        let (engine_handle, engine_threads) = engine::start(
            config.engine_socket.clone(),
            config.engine_bin.clone(),
            engine::EngineSetup {
                omni: config.omni,
                audio_capture: config.audio_capture,
                timeout: config.engine_timeout,
                ask_timeout: config.omni_timeout,
                direct_actions,
            },
            shared.clone(),
            orchestrator.clone(),
            shutdown.clone(),
        );
        if let Some(handle) = &engine_handle {
            shared.set_engine(handle.clone());
        }
        threads.extend(engine_threads);
        {
            let shared = shared.clone();
            let orchestrator = orchestrator.clone();
            let shutdown = shutdown.clone();
            let handle = thread::Builder::new()
                .name("lupa-feedback".to_owned())
                .spawn(move || {
                    feedback_handler_loop(feedback_rx, shared, orchestrator, shutdown);
                })
                .map_err(|error| AppError(error.to_string()))?;
            threads.push(handle);
        }
        if config.capture {
            threads.push(capture::spawn(
                shared.clone(),
                orchestrator.clone(),
                engine_handle,
                feedback_tx.clone(),
                config.plugin_socket.clone(),
                config.plugin_timeout,
                config.window_lister.clone(),
                a11y_handle,
            ));
        }
        {
            let resync_shared = shared.clone();
            let resync = Arc::new(move || resync_shared.push_state());
            let lock_orchestrator = orchestrator.clone();
            let on_lock = Arc::new(move |locked: bool| lock_orchestrator.set_locked(locked));
            threads.push(daemon::spawn_lock_subscription(
                daemon_path,
                shutdown.clone(),
                resync,
                on_lock,
            ));
        }
        {
            let context = Arc::new(ui::UiCtx {
                shared: shared.clone(),
                orchestrator: orchestrator.clone(),
            });
            threads.push(ui::spawn(cmd_listener, context, shutdown.clone())?);
        }
        {
            let control = Arc::new(ControlImpl::new(shared.clone(), orchestrator.clone()));
            let mcp_shutdown = ShutdownHandle::new().map_err(AppError::from)?;
            let serve_shutdown = mcp_shutdown.clone();
            let handle = thread::Builder::new()
                .name("lupa-mcp".to_owned())
                .spawn(move || {
                    let _ = mcp_server.serve_until(control, serve_shutdown.fd());
                })
                .map_err(|error| AppError(error.to_string()))?;
            threads.push(handle);
            let app = Self {
                shared,
                orchestrator,
                feedback_tx,
                mcp_shutdown,
                threads: Mutex::new(threads),
                paths: AppPaths {
                    cmd: cmd_path,
                    mcp: mcp_path,
                },
                stopped: AtomicBool::new(false),
            };
            app.shared.log_app("lupa started");
            app.shared.push_state();
            Ok(app)
        }
    }

    pub fn ingest(&self, window: u64, changed_tiles: &[Rect], detections: &[Detection<'_>]) {
        self.shared
            .ingest(&self.orchestrator, window, changed_tiles, detections);
    }

    pub fn windows(&self) -> Vec<u64> {
        self.shared.plan_windows()
    }

    pub fn elements(&self, window: u64) -> lupa_mcp::Elements {
        self.shared.elements_for(window)
    }

    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return;
        }
        self.shared.log_app("lupa stopping");
        if let Some(engine) = self.shared.engine() {
            let _ = engine.cut();
        }
        self.orchestrator.stop_all();
        self.shared.release_held();
        self.shared.push_state();
        self.shared.plugin.shutdown();
        self.mcp_shutdown.trigger();
        let _ = self.feedback_tx.send(FeedbackEvent::Shutdown);
        self.shared.wake_waiters();
        self.shared.shutdown.trigger();
    }

    pub fn wait(self) -> Result<(), AppError> {
        if !self.stopped.load(Ordering::Acquire) {
            self.stop();
        }
        let handles = {
            let mut guard = self.threads.lock().unwrap();
            std::mem::take(&mut *guard)
        };
        for handle in handles {
            let _ = handle.join();
        }
        let _ = self.orchestrator.join();
        let _ = fs::remove_file(&self.paths.cmd);
        let _ = fs::remove_file(&self.paths.mcp);
        Ok(())
    }
}

fn feedback_handler_loop(
    receiver: mpsc::Receiver<FeedbackEvent>,
    shared: Arc<Shared>,
    orchestrator: Arc<Orchestrator>,
    shutdown: Shutdown,
) {
    loop {
        match receiver.recv_timeout(Duration::from_millis(500)) {
            Ok(FeedbackEvent::Shutdown) => break,
            Ok(FeedbackEvent::Feedback(record)) => match record.kind {
                fb::USER_TOUCHED => {
                    let _ = orchestrator.user_touched(record.window);
                }
                fb::CONTROL => match record.code {
                    ctrl::STOP => {
                        if let Some(engine) = shared.engine() {
                            let _ = engine.cut();
                        }
                        orchestrator.stop_all();
                        shared.release_held();
                        shared.push_state();
                    }
                    ctrl::KILL => {
                        if let Some(engine) = shared.engine() {
                            let _ = engine.cut();
                        }
                        orchestrator.hard_kill();
                        shared.release_held();
                        shared.push_state();
                    }
                    _ => {}
                },
                _ => {}
            },
            Err(RecvTimeoutError::Timeout) => {
                if shutdown.is_set() {
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

static SIGNAL_EVENT: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_signal(_signal: i32) {
    let fd = SIGNAL_EVENT.load(Ordering::Relaxed);
    if fd >= 0 {
        let bytes = 1u64.to_ne_bytes();
        unsafe {
            write_fd(fd, bytes.as_ptr().cast(), bytes.len());
        }
    }
}

unsafe extern "C" {
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
    #[link_name = "write"]
    fn write_fd(fd: i32, buffer: *const core::ffi::c_void, count: usize) -> isize;
}

pub fn run(config: Config) -> Result<(), AppError> {
    let signal_fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)
        .map_err(|error| AppError(error.to_string()))?;
    SIGNAL_EVENT.store(signal_fd.as_raw_fd(), Ordering::SeqCst);
    unsafe {
        signal(15, on_signal);
        signal(2, on_signal);
    }
    let app = App::start(config)?;
    loop {
        let fd = signal_fd.as_fd();
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        match poll(&mut fds, Some(&timespec(Duration::from_millis(1000)))) {
            Ok(0) => continue,
            Ok(_) => break,
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => {
                SIGNAL_EVENT.store(-1, Ordering::Relaxed);
                return Err(AppError(error.to_string()));
            }
        }
    }
    app.stop();
    SIGNAL_EVENT.store(-1, Ordering::Relaxed);
    app.wait()
}

#[cfg(test)]
mod tests;
