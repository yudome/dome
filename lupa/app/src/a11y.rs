use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use lupa_agent::Orchestrator;
use lupa_core::proto::InputOp;
use lupa_eyes::a11y::{
    A11yEvent, A11yNode, A11yReader, A11ySnapshot, A11yTarget, Coverage, WindowQuery,
};
use lupa_eyes::{ElementKind, Rect};
use rustix::event::{PollFd, PollFlags};

use crate::capture::WindowSpec;
use crate::shared::Shared;
use crate::util::{Mailbox, Shutdown, poll_timeout};

const CANVAS_PERCENT: u64 = 40;

pub trait A11yProvider: Send + Sync {
    fn snapshot(&self, query: &WindowQuery) -> Result<A11ySnapshot, String>;
    fn wait_update(
        &self,
        query: &WindowQuery,
        current: &mut A11ySnapshot,
        timeout: Duration,
    ) -> Result<Option<A11yEvent>, String>;
    fn activate(&self, target: &A11yTarget) -> Result<String, String>;
    fn set_text(&self, target: &A11yTarget, text: &str) -> Result<bool, String>;
}

pub struct ReaderProvider {
    reader: Mutex<A11yReader>,
}

impl ReaderProvider {
    pub fn new(timeout: Duration) -> Result<Self, String> {
        A11yReader::new(timeout)
            .map(|reader| Self {
                reader: Mutex::new(reader),
            })
            .map_err(|error| error.to_string())
    }
}

impl A11yProvider for ReaderProvider {
    fn snapshot(&self, query: &WindowQuery) -> Result<A11ySnapshot, String> {
        self.reader
            .lock()
            .unwrap()
            .snapshot(query)
            .map_err(|error| error.to_string())
    }

    fn wait_update(
        &self,
        query: &WindowQuery,
        current: &mut A11ySnapshot,
        timeout: Duration,
    ) -> Result<Option<A11yEvent>, String> {
        self.reader
            .lock()
            .unwrap()
            .wait_update(query, current, timeout)
            .map_err(|error| error.to_string())
    }

    fn activate(&self, target: &A11yTarget) -> Result<String, String> {
        self.reader
            .lock()
            .unwrap()
            .activate(target)
            .map_err(|error| error.to_string())
    }

    fn set_text(&self, target: &A11yTarget, text: &str) -> Result<bool, String> {
        self.reader
            .lock()
            .unwrap()
            .set_text(target, text)
            .map_err(|error| error.to_string())
    }
}

pub struct A11yAction {
    pub target: A11yTarget,
    pub activate: bool,
    pub text: Option<String>,
    pub fallback: Vec<InputOp>,
    pub epoch: u64,
}

enum A11yRequest {
    Sync(Vec<WindowSpec>),
}

#[derive(Clone)]
pub struct A11yHandle {
    mailbox: Arc<Mailbox<A11yRequest>>,
}

impl A11yHandle {
    pub fn sync_windows(&self, windows: Vec<WindowSpec>) {
        self.mailbox.send(A11yRequest::Sync(windows));
    }
}

struct Tracked {
    query: WindowQuery,
    stop: Arc<AtomicBool>,
}

pub fn spawn(
    provider: Option<Arc<dyn A11yProvider>>,
    timeout: Duration,
    shared: Arc<Shared>,
    orchestrator: Arc<Orchestrator>,
    shutdown: Shutdown,
) -> Result<(A11yHandle, JoinHandle<()>), String> {
    let mailbox = Arc::new(Mailbox::new().map_err(|error| error.to_string())?);
    let handle = A11yHandle {
        mailbox: mailbox.clone(),
    };
    let thread = thread::Builder::new()
        .name("lupa-a11y".to_owned())
        .spawn(move || a11y_loop(mailbox, provider, timeout, shared, orchestrator, shutdown))
        .map_err(|error| error.to_string())?;
    Ok((handle, thread))
}

fn a11y_loop(
    mailbox: Arc<Mailbox<A11yRequest>>,
    provider: Option<Arc<dyn A11yProvider>>,
    timeout: Duration,
    shared: Arc<Shared>,
    orchestrator: Arc<Orchestrator>,
    shutdown: Shutdown,
) {
    let provider = match provider {
        Some(provider) => Some(provider),
        None => match ReaderProvider::new(timeout) {
            Ok(reader) => Some(Arc::new(reader) as Arc<dyn A11yProvider>),
            Err(error) => {
                shared.log_app(&format!("a11y unavailable: {error}"));
                None
            }
        },
    };
    shared.set_a11y_provider(provider.clone());
    let mut tracked: BTreeMap<u64, Tracked> = BTreeMap::new();
    let mut next_generation = 1u64;
    loop {
        if shutdown.is_set() {
            break;
        }
        let wake_fd = mailbox.wake_fd();
        let shut_fd = shutdown.fd();
        let mut fds = [
            PollFd::new(&wake_fd, PollFlags::IN),
            PollFd::new(&shut_fd, PollFlags::IN),
        ];
        match poll_timeout(&mut fds, Duration::from_millis(1000)) {
            Ok(0) => {}
            Ok(_) => {}
            Err(_) => break,
        }
        if shutdown.is_set() {
            break;
        }
        if fds[0].revents().intersects(PollFlags::IN) {
            mailbox.clear_wake();
            for request in mailbox.take_all() {
                match request {
                    A11yRequest::Sync(specs) => sync_windows(
                        &specs,
                        provider.as_ref(),
                        timeout,
                        &shared,
                        &orchestrator,
                        &shutdown,
                        &mut tracked,
                        &mut next_generation,
                    ),
                }
            }
        }
        if fds[1]
            .revents()
            .intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP)
        {
            break;
        }
    }
    for (_, entry) in tracked {
        entry.stop.store(true, Ordering::Release);
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_windows(
    specs: &[WindowSpec],
    provider: Option<&Arc<dyn A11yProvider>>,
    timeout: Duration,
    shared: &Arc<Shared>,
    orchestrator: &Arc<Orchestrator>,
    shutdown: &Shutdown,
    tracked: &mut BTreeMap<u64, Tracked>,
    next_generation: &mut u64,
) {
    let mut desired: BTreeMap<u64, &WindowSpec> = BTreeMap::new();
    for spec in specs {
        if spec.id != 0 {
            desired.insert(spec.id, spec);
        }
    }
    let removed: Vec<u64> = tracked
        .keys()
        .filter(|window| !desired.contains_key(window))
        .copied()
        .collect();
    for window in removed {
        if let Some(entry) = tracked.remove(&window) {
            entry.stop.store(true, Ordering::Release);
        }
        shared.close_window(orchestrator, window);
    }
    for (window, spec) in desired {
        let query = WindowQuery::new(spec.id, spec.pid, spec.title.clone())
            .with_bounds(spec.origin, spec.size);
        if tracked
            .get(&window)
            .is_some_and(|entry| entry.query == query)
        {
            continue;
        }
        if let Some(old) = tracked.remove(&window) {
            old.stop.store(true, Ordering::Release);
        }
        let generation = *next_generation;
        *next_generation = (*next_generation).wrapping_add(1);
        let stop = Arc::new(AtomicBool::new(false));
        shared.begin_window_check(spec.id, generation);
        let Some(provider) = provider else {
            shared.finish_window_ocr(spec.id, generation);
            tracked.insert(
                window,
                Tracked {
                    query,
                    stop,
                },
            );
            continue;
        };
        if spec.pid == 0 || spec.size.0 == 0 || spec.size.1 == 0 {
            shared.finish_window_ocr(spec.id, generation);
            tracked.insert(
                window,
                Tracked {
                    query,
                    stop,
                },
            );
            continue;
        }
        let snapshot = match timed_snapshot(provider.clone(), query.clone(), timeout) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                shared.log_app(&format!("a11y snapshot failed: {error}"));
                shared.finish_window_ocr(spec.id, generation);
                tracked.insert(
                    window,
                    Tracked {
                        query,
                        stop,
                    },
                );
                continue;
            }
        };
        if snapshot.coverage == Coverage::Accessibility {
            shared.ingest_a11y_snapshot(orchestrator, &query, &snapshot, generation);
            tracked.insert(
                window,
                Tracked {
                    query: query.clone(),
                    stop: stop.clone(),
                },
            );
            spawn_watcher(
                provider.clone(),
                query,
                snapshot,
                stop,
                generation,
                timeout,
                shared.clone(),
                orchestrator.clone(),
                shutdown.clone(),
            );
        } else {
            shared.finish_window_ocr(spec.id, generation);
            tracked.insert(
                window,
                Tracked {
                    query,
                    stop,
                },
            );
        }
    }
}

fn timed_snapshot(
    provider: Arc<dyn A11yProvider>,
    query: WindowQuery,
    timeout: Duration,
) -> Result<A11ySnapshot, String> {
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("lupa-a11y-snapshot".to_owned())
        .spawn(move || {
            let _ = sender.send(provider.snapshot(&query));
        })
        .map_err(|error| error.to_string())?;
    receiver
        .recv_timeout(timeout)
        .map_err(|_| "timeout".to_owned())?
}

#[allow(clippy::too_many_arguments)]
fn spawn_watcher(
    provider: Arc<dyn A11yProvider>,
    query: WindowQuery,
    mut snapshot: A11ySnapshot,
    stop: Arc<AtomicBool>,
    generation: u64,
    timeout: Duration,
    shared: Arc<Shared>,
    orchestrator: Arc<Orchestrator>,
    shutdown: Shutdown,
) {
    let _ = thread::Builder::new()
        .name("lupa-a11y-watch".to_owned())
        .spawn(move || {
            while !stop.load(Ordering::Acquire) && !shutdown.is_set() {
                match provider.wait_update(&query, &mut snapshot, timeout) {
                    Ok(Some(_)) => {
                        if !shared.ingest_a11y_event(&orchestrator, &query, &snapshot, generation)
                        {
                            break;
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        shared.log_app(&format!("a11y wait_update: {error}"));
                        break;
                    }
                }
            }
        });
}

pub fn spawn_actions(
    shared: Arc<Shared>,
    shutdown: Shutdown,
) -> JoinHandle<()> {
    let (sender, receiver) = mpsc::channel::<A11yAction>();
    shared.set_a11y_actions(sender);
    thread::Builder::new()
        .name("lupa-a11y-act".to_owned())
        .spawn(move || {
            loop {
                match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(action) => run_action(&shared, action),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if shutdown.is_set() {
                            break;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        })
        .expect("spawn a11y actions")
}

fn run_action(shared: &Shared, action: A11yAction) {
    if shared.a11y_allowed(action.epoch).is_err() {
        return;
    }
    let provider = shared.a11y_provider();
    let mut ok = provider.is_some();
    if let Some(provider) = provider {
        if action.activate
            && let Err(error) = provider.activate(&action.target)
        {
            shared.log_app(&format!("a11y activate failed: {error}"));
            ok = false;
        }
        if ok && let Some(text) = &action.text {
            match provider.set_text(&action.target, text) {
                Ok(true) => {}
                Ok(false) => {
                    shared.log_app("a11y set_text rejected");
                    ok = false;
                }
                Err(error) => {
                    shared.log_app(&format!("a11y set_text failed: {error}"));
                    ok = false;
                }
            }
        }
    }
    if !ok {
        let _ = shared.emit_a11y_fallback(&action.fallback, action.epoch);
    }
}

pub(crate) fn filter_canvas(
    snapshot: &A11ySnapshot,
    size: (u32, u32),
) -> (A11ySnapshot, Option<Rect>) {
    let (win_w, win_h) = size;
    if win_w == 0 || win_h == 0 {
        return (snapshot.clone(), None);
    }
    let total = u64::from(win_w) * u64::from(win_h);
    if total == 0 {
        return (snapshot.clone(), None);
    }
    let nodes = snapshot.usable_nodes();
    let mut best: Option<&A11yNode> = None;
    for node in &nodes {
        if !canvas_candidate(node) {
            continue;
        }
        if nodes
            .iter()
            .any(|other| other.parent.as_ref() == Some(&node.target))
        {
            continue;
        }
        let rect = clamp_rect(node.rect, win_w, win_h);
        let area = u64::from(rect.w.max(0) as u32) * u64::from(rect.h.max(0) as u32);
        if area * 100 < total * CANVAS_PERCENT {
            continue;
        }
        if best.is_none_or(|current| {
            let current_rect = clamp_rect(current.rect, win_w, win_h);
            area > u64::from(current_rect.w.max(0) as u32)
                * u64::from(current_rect.h.max(0) as u32)
        }) {
            best = Some(node);
        }
    }
    let Some(node) = best else {
        return (snapshot.clone(), None);
    };
    let region = clamp_rect(node.rect, win_w, win_h);
    let mut filtered = snapshot.clone();
    let target = node.target.clone();
    filtered.nodes.retain(|item| item.target != target);
    (filtered, Some(region))
}

fn canvas_candidate(node: &A11yNode) -> bool {
    matches!(node.kind, ElementKind::Other)
        || matches!(
            node.role.as_str(),
            "canvas"
                | "drawing area"
                | "viewport"
                | "scroll pane"
                | "panel"
                | "document web"
                | "table"
                | "grid"
                | "image"
        )
}

fn clamp_rect(rect: Rect, width: u32, height: u32) -> Rect {
    let x = rect.x.max(0).min(width as i32);
    let y = rect.y.max(0).min(height as i32);
    let right = rect.right().max(0).min(width as i32);
    let bottom = rect.bottom().max(0).min(height as i32);
    Rect::new(x, y, (right - x).max(0), (bottom - y).max(0))
}
