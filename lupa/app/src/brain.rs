use std::any::Any;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lupa_mind::{
    Backend, Error as MindError, LocalServer, LocalServerOptions, Request, Token, Usage,
    default_llama_server_binary, default_model_path,
};

use crate::diag;

pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const LOCAL_CTX_SIZE: u32 = 4096;
const GPU_FREE_USED_MIB: u64 = 1024;
const ALL_GPU_LAYERS: u32 = 99;

pub struct LocalActive {
    pub backend: Arc<dyn Backend + Send + Sync>,
    pub guard: Option<Box<dyn Any + Send>>,
}

pub trait LocalLauncher: Send + Sync {
    fn start(&self) -> Result<LocalActive, MindError>;
}

struct ServerGuard {
    server: Option<LocalServer>,
    log_dir: PathBuf,
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.server.take();
        diag::line(&self.log_dir, "lupa.log", "local llm stopped");
    }
}

pub struct LlamaLauncher {
    pub model: Option<PathBuf>,
    pub binary: PathBuf,
    pub gpu_layers: u32,
    pub log_dir: PathBuf,
}

impl LocalLauncher for LlamaLauncher {
    fn start(&self) -> Result<LocalActive, MindError> {
        let Some(model) = &self.model else {
            return Err(MindError::Backend("local model not found".to_owned()));
        };
        let mut options = LocalServerOptions::new(model);
        options.binary = self.binary.clone();
        options.gpu_layers = self.gpu_layers;
        options.ctx_size = LOCAL_CTX_SIZE;
        let server = LocalServer::start(&options)?;
        let backend = server.backend()?;
        diag::line(
            &self.log_dir,
            "lupa.log",
            &format!(
                "local llm started model={} ngl={}",
                model.display(),
                self.gpu_layers
            ),
        );
        Ok(LocalActive {
            backend: Arc::new(backend),
            guard: Some(Box::new(ServerGuard {
                server: Some(server),
                log_dir: self.log_dir.clone(),
            })),
        })
    }
}

struct ActiveState {
    active: Option<LocalActive>,
    in_flight: usize,
    last_used: Instant,
}

struct FallbackInner {
    primary: Option<Arc<dyn Backend + Send + Sync>>,
    force_local: bool,
    launcher: Arc<dyn LocalLauncher>,
    idle_timeout: Duration,
    log_dir: PathBuf,
    state: Mutex<ActiveState>,
    cv: Condvar,
    shutdown: AtomicBool,
    primary_failed: AtomicBool,
}

pub struct FallbackBackend {
    inner: Arc<FallbackInner>,
    reaper: Mutex<Option<JoinHandle<()>>>,
}

impl FallbackBackend {
    pub fn new(
        primary: Option<Arc<dyn Backend + Send + Sync>>,
        force_local: bool,
        launcher: Arc<dyn LocalLauncher>,
        idle_timeout: Duration,
        log_dir: PathBuf,
    ) -> Self {
        let inner = Arc::new(FallbackInner {
            primary,
            force_local,
            launcher,
            idle_timeout,
            log_dir,
            state: Mutex::new(ActiveState {
                active: None,
                in_flight: 0,
                last_used: Instant::now(),
            }),
            cv: Condvar::new(),
            shutdown: AtomicBool::new(false),
            primary_failed: AtomicBool::new(false),
        });
        let reaper_inner = inner.clone();
        let reaper = thread::Builder::new()
            .name("lupa-local-idle".to_owned())
            .spawn(move || reaper_loop(reaper_inner))
            .ok();
        Self {
            inner,
            reaper: Mutex::new(reaper),
        }
    }

    fn complete_local(
        &self,
        request: &Request,
        sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        let backend = {
            let mut state = self.inner.state.lock().unwrap();
            if state.active.is_none() {
                let active = self.inner.launcher.start()?;
                state.active = Some(active);
            }
            state.in_flight += 1;
            state.last_used = Instant::now();
            self.inner.cv.notify_all();
            state
                .active
                .as_ref()
                .map(|active| active.backend.clone())
                .expect("local active")
        };
        let lease = Lease {
            inner: self.inner.clone(),
        };
        let result = backend.complete(request, sink);
        drop(lease);
        if let Err(error) = &result
            && !matches!(error, MindError::Cancelled)
        {
            let removed = self.inner.state.lock().unwrap().active.take();
            drop(removed);
        }
        result
    }
}

impl Backend for FallbackBackend {
    fn complete(&self, request: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        if request.cancel.is_cancelled() {
            return Err(MindError::Cancelled);
        }
        if !self.inner.force_local
            && !self.inner.primary_failed.load(Ordering::Acquire)
            && let Some(primary) = &self.inner.primary
        {
            match primary.complete(request, sink) {
                Ok(usage) => return Ok(usage),
                Err(MindError::Cancelled) => return Err(MindError::Cancelled),
                Err(error) => {
                    if !should_fallback(&error) {
                        return Err(error);
                    }
                    self.inner.primary_failed.store(true, Ordering::Release);
                    diag::line(
                        &self.inner.log_dir,
                        "lupa.log",
                        &format!("primary llm unavailable, using local: {error}"),
                    );
                }
            }
        }
        self.complete_local(request, sink)
    }
}

impl Drop for FallbackBackend {
    fn drop(&mut self) {
        self.inner.shutdown.store(true, Ordering::Release);
        self.inner.cv.notify_all();
        if let Some(handle) = self.reaper.lock().unwrap().take() {
            let _ = handle.join();
        }
        let active = self.inner.state.lock().unwrap().active.take();
        drop(active);
    }
}

struct Lease {
    inner: Arc<FallbackInner>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut state = self.inner.state.lock().unwrap();
        state.in_flight = state.in_flight.saturating_sub(1);
        state.last_used = Instant::now();
        drop(state);
        self.inner.cv.notify_all();
    }
}

fn reaper_loop(inner: Arc<FallbackInner>) {
    loop {
        if inner.shutdown.load(Ordering::Acquire) {
            break;
        }
        let mut state = inner.state.lock().unwrap();
        if inner.shutdown.load(Ordering::Acquire) {
            break;
        }
        if state.active.is_some() && state.in_flight == 0 {
            let deadline = state.last_used + inner.idle_timeout;
            let now = Instant::now();
            if now >= deadline {
                let removed = state.active.take();
                drop(state);
                drop(removed);
                diag::line(&inner.log_dir, "lupa.log", "local llm idle stop");
                continue;
            }
            let remaining = deadline - now;
            let (guard, _) = inner.cv.wait_timeout(state, remaining).unwrap();
            drop(guard);
        } else {
            let (guard, _) = inner
                .cv
                .wait_timeout(state, Duration::from_millis(1000))
                .unwrap();
            drop(guard);
        }
    }
}

pub fn should_fallback(error: &MindError) -> bool {
    match error {
        MindError::Cancelled => false,
        MindError::PaidModelRejected(_) => true,
        MindError::Timeout | MindError::Http(_) => true,
        MindError::Status(_, _) => true,
        MindError::Backend(_) => true,
        MindError::Json(_) | MindError::Protocol(_) => false,
    }
}

fn env_flag(name: &str) -> bool {
    env::var(name)
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn env_u32(name: &str) -> Option<u32> {
    env::var(name).ok()?.trim().parse().ok()
}

fn run_with_timeout(
    mut command: Command,
    timeout: Duration,
) -> Option<std::process::Output> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let _ = thread::spawn(move || {
        let _ = sender.send(command.output());
    });
    match receiver.recv_timeout(timeout) {
        Ok(Ok(output)) => Some(output),
        _ => None,
    }
}

fn gpu_is_free() -> bool {
    let mut command = Command::new("nvidia-smi");
    command.args([
        "--query-gpu=memory.used",
        "--format=csv,noheader,nounits",
    ]);
    let Some(output) = run_with_timeout(command, Duration::from_millis(1000)) else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut any = false;
    for line in text.lines() {
        if let Ok(used) = line.trim().parse::<u64>() {
            any = true;
            if used > GPU_FREE_USED_MIB {
                return false;
            }
        }
    }
    any
}

pub fn force_local(config_force: bool) -> bool {
    config_force || env_flag("LUPA_LOCAL_LLM")
}

pub fn build(
    config_force: bool,
    model: Option<PathBuf>,
    binary: Option<PathBuf>,
    ngl: Option<u32>,
    primary: Option<Arc<dyn Backend + Send + Sync>>,
    log_dir: &Path,
) -> Arc<dyn Backend + Send + Sync> {
    let force = force_local(config_force);
    let model = model
        .or_else(|| env_path("LUPA_LOCAL_MODEL"))
        .or_else(default_model_path);
    let binary = binary
        .or_else(|| env_path("LUPA_LOCAL_BIN"))
        .unwrap_or_else(default_llama_server_binary);
    let gpu_layers = ngl
        .or_else(|| env_u32("LUPA_LOCAL_NGL"))
        .unwrap_or_else(|| {
            if gpu_is_free() {
                ALL_GPU_LAYERS
            } else {
                0
            }
        });
    let launcher: Arc<dyn LocalLauncher> = Arc::new(LlamaLauncher {
        model,
        binary,
        gpu_layers,
        log_dir: log_dir.to_path_buf(),
    });
    let primary = if force { None } else { primary };
    Arc::new(FallbackBackend::new(
        primary,
        force,
        launcher,
        DEFAULT_IDLE_TIMEOUT,
        log_dir.to_path_buf(),
    ))
}
