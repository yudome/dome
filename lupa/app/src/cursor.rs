use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lupa_agent::CursorState;
use lupa_core::ids::AgentId;
use rustix::event::{PollFd, PollFlags};
use serde_json::json;

use crate::daemon::DaemonLink;
use crate::util::{Mailbox, Shutdown, poll_timeout};

const CURSOR_INTERVAL: Duration = Duration::from_millis(17);

#[derive(Clone)]
pub struct CursorPump {
    inner: Arc<CursorInner>,
}

struct CursorInner {
    mailbox: Mailbox<(AgentId, CursorState)>,
    shutdown: Shutdown,
}

impl CursorPump {
    pub fn spawn(
        daemon: DaemonLink,
        shutdown: Shutdown,
    ) -> io::Result<(Self, JoinHandle<()>)> {
        let inner = Arc::new(CursorInner {
            mailbox: Mailbox::new()?,
            shutdown: shutdown.clone(),
        });
        let thread_inner = inner.clone();
        let handle = thread::Builder::new()
            .name("lupa-cursor".to_owned())
            .spawn(move || cursor_loop(thread_inner, daemon))
            .map_err(|error| io::Error::other(error.to_string()))?;
        Ok((Self { inner }, handle))
    }

    pub fn notify(&self, agent: AgentId, cursor: CursorState) {
        self.inner.mailbox.send((agent, cursor));
    }
}

fn clamp_f32(value: f32) -> f64 {
    if value.is_finite() {
        (value as f64).clamp(-999_999.0, 999_999.0)
    } else {
        0.0
    }
}

fn cursor_loop(inner: Arc<CursorInner>, daemon: DaemonLink) {
    let mut pending: HashMap<AgentId, CursorState> = HashMap::new();
    let mut next_allowed = Instant::now();
    loop {
        if inner.shutdown.is_set() {
            break;
        }
        let now = Instant::now();
        if !pending.is_empty() && now >= next_allowed {
            let mut entries: Vec<(AgentId, CursorState)> = pending.drain().collect();
            entries.sort_by_key(|(agent, _)| agent.0);
            let cursors: Vec<serde_json::Value> = entries
                .into_iter()
                .map(|(agent, cursor)| {
                    json!({
                        "id": agent.0.to_string(),
                        "x": clamp_f32(cursor.x),
                        "y": clamp_f32(cursor.y),
                        "visible": cursor.visible
                    })
                })
                .collect();
            daemon.push_cursor(json!({ "cursors": cursors }));
            next_allowed = Instant::now() + CURSOR_INTERVAL;
        }
        let timeout = if pending.is_empty() {
            Duration::from_millis(1000)
        } else {
            let remaining = next_allowed.saturating_duration_since(Instant::now());
            remaining
                .max(Duration::from_millis(2))
                .min(Duration::from_millis(50))
        };
        let wake_fd = inner.mailbox.wake_fd();
        let shutdown_fd = inner.shutdown.fd();
        let mut fds = [
            PollFd::new(&wake_fd, PollFlags::IN),
            PollFd::new(&shutdown_fd, PollFlags::IN),
        ];
        match poll_timeout(&mut fds, timeout) {
            Ok(0) => {}
            Ok(_) => {
                if fds[0].revents().intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP) {
                    inner.mailbox.clear_wake();
                }
                if fds[1].revents().intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP) {
                    break;
                }
            }
            Err(_) => break,
        }
        for (agent, cursor) in inner.mailbox.take_all() {
            pending.insert(agent, cursor);
        }
    }
}
