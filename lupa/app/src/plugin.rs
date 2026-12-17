use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use lupa_core::ids::AgentId;
use lupa_core::proto::InputOp;
use lupa_hands::{ConnectOpts, Feedback, PluginClient, resolve_socket_path};
use rustix::event::{PollFd, PollFlags};
use rustix::io::{dup, write};

use crate::diag;
use crate::util::{Shutdown, drain_eventfd, poll_timeout};

pub enum FeedbackEvent {
    Feedback(Feedback),
    Shutdown,
}

struct AgentConn {
    client: Arc<Mutex<PluginClient>>,
    wake: OwnedFd,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Clone)]
pub struct PluginLink {
    inner: Arc<PluginInner>,
}

struct PluginInner {
    path: Option<PathBuf>,
    timeout: Duration,
    connections: Mutex<HashMap<AgentId, AgentConn>>,
    colors: Mutex<HashMap<AgentId, u16>>,
    feedback_tx: Sender<FeedbackEvent>,
    shutdown: Shutdown,
    closed: AtomicBool,
    log_dir: PathBuf,
}

impl PluginLink {
    pub fn new(
        path: Option<PathBuf>,
        timeout: Duration,
        feedback_tx: Sender<FeedbackEvent>,
        shutdown: Shutdown,
        log_dir: PathBuf,
    ) -> Self {
        Self {
            inner: Arc::new(PluginInner {
                path,
                timeout,
                connections: Mutex::new(HashMap::new()),
                colors: Mutex::new(HashMap::new()),
                feedback_tx,
                shutdown,
                closed: AtomicBool::new(false),
                log_dir,
            }),
        }
    }

    pub fn log_dir(&self) -> &Path {
        &self.inner.log_dir
    }

    pub fn set_color(&self, agent: AgentId, color: u16) {
        self.inner.colors.lock().unwrap().insert(agent, color % 6);
    }

    fn color_for(&self, agent: AgentId) -> u16 {
        self.inner
            .colors
            .lock()
            .unwrap()
            .get(&agent)
            .copied()
            .unwrap_or_else(|| agent.0.saturating_sub(1) % 6)
    }

    pub fn emit(&self, op: InputOp) -> Result<(), String> {
        if self.inner.closed.load(Ordering::Acquire) || self.inner.shutdown.is_set() {
            return Err("plugin link closed".to_owned());
        }
        let client_arc = {
            let mut connections = self.inner.connections.lock().unwrap();
            if self.inner.closed.load(Ordering::Acquire) {
                return Err("plugin link closed".to_owned());
            }
            match connections.get(&op.agent) {
                Some(conn) => conn.client.clone(),
                None => {
                    let color = self.color_for(op.agent);
                    let conn = self.inner.open_agent(op.agent, color)?;
                    let client = conn.client.clone();
                    connections.insert(op.agent, conn);
                    client
                }
            }
        };
        let mut client = client_arc.lock().unwrap();
        client
            .submit_ops(std::slice::from_ref(&op))
            .map_err(|error| error.to_string())
    }

    pub fn disconnect(&self, agent: AgentId) {
        let conn = self.inner.connections.lock().unwrap().remove(&agent);
        if let Some(mut conn) = conn {
            conn.stop.store(true, Ordering::Release);
            let _ = write(&conn.wake, &1u64.to_ne_bytes());
            if let Some(handle) = conn.thread.take() {
                let _ = handle.join();
            }
        }
    }

    pub fn shutdown(&self) {
        if self.inner.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        let drained: Vec<AgentConn> = {
            let mut connections = self.inner.connections.lock().unwrap();
            connections.drain().map(|(_, conn)| conn).collect()
        };
        let mut handles = Vec::new();
        for mut conn in drained {
            conn.stop.store(true, Ordering::Release);
            let _ = write(&conn.wake, &1u64.to_ne_bytes());
            if let Some(handle) = conn.thread.take() {
                handles.push(handle);
            }
        }
        for handle in handles {
            let _ = handle.join();
        }
    }
}

impl PluginInner {
    fn open_agent(&self, agent: AgentId, color: u16) -> Result<AgentConn, String> {
        let opts = ConnectOpts { capture: false };
        let client = match self.path.as_deref() {
            Some(path) => PluginClient::connect_to_with(path, agent, color, self.timeout, opts),
            None => {
                let path = resolve_socket_path().map_err(|error| error.to_string())?;
                PluginClient::connect_to_with(&path, agent, color, self.timeout, opts)
            }
        }
        .map_err(|error| {
            diag::line(&self.log_dir, "lupa.log", &format!("plugin connect: {error}"));
            error.to_string()
        })?;
        let poll_fd = dup(client.feedback_event_fd()).map_err(|error| error.to_string())?;
        let wake = dup(client.feedback_event_fd()).map_err(|error| error.to_string())?;
        let client = Arc::new(Mutex::new(client));
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let thread_client = client.clone();
        let tx = self.feedback_tx.clone();
        let shutdown = self.shutdown.clone();
        let handle = thread::Builder::new()
            .name(format!("lupa-fb-{}", agent.0))
            .spawn(move || feedback_loop(thread_client, poll_fd, stop_thread, tx, shutdown))
            .map_err(|error| error.to_string())?;
        Ok(AgentConn {
            client,
            wake,
            stop,
            thread: Some(handle),
        })
    }
}

fn feedback_loop(
    client: Arc<Mutex<PluginClient>>,
    poll_fd: OwnedFd,
    stop: Arc<AtomicBool>,
    tx: Sender<FeedbackEvent>,
    shutdown: Shutdown,
) {
    loop {
        if stop.load(Ordering::Acquire) || shutdown.is_set() {
            break;
        }
        let poll_borrow = poll_fd.as_fd();
        let shutdown_borrow = shutdown.fd();
        let mut fds = [
            PollFd::new(&poll_borrow, PollFlags::IN),
            PollFd::new(&shutdown_borrow, PollFlags::IN),
        ];
        match poll_timeout(&mut fds, Duration::from_millis(1000)) {
            Ok(0) => continue,
            Ok(_) => {}
            Err(_) => break,
        }
        if stop.load(Ordering::Acquire) || shutdown.is_set() {
            break;
        }
        if fds[0]
            .revents()
            .intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP)
        {
            if stop.load(Ordering::Acquire) || shutdown.is_set() {
                break;
            }
            drain_eventfd(poll_borrow);
            let records: Vec<Feedback> = {
                let mut locked = client.lock().unwrap();
                locked.feedback().collect()
            };
            for record in records {
                if tx.send(FeedbackEvent::Feedback(record)).is_err() {
                    return;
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
}
