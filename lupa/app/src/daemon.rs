use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags};
use serde_json::{Value, json};

use crate::util::{Mailbox, Shutdown, connect_unix, poll_timeout, wait_fd};

#[derive(Clone)]
enum Out {
    State(String),
    Cursor(String),
}

struct DaemonInner {
    mailbox: Mailbox<Out>,
    path: PathBuf,
    shutdown: Shutdown,
}

#[derive(Clone)]
pub struct DaemonLink {
    inner: Arc<DaemonInner>,
}

impl DaemonLink {
    pub fn spawn(
        path: PathBuf,
        shutdown: Shutdown,
    ) -> io::Result<(Self, JoinHandle<()>)> {
        let inner = Arc::new(DaemonInner {
            mailbox: Mailbox::new()?,
            path,
            shutdown: shutdown.clone(),
        });
        let thread_inner = inner.clone();
        let handle = thread::Builder::new()
            .name("lupa-daemon".to_owned())
            .spawn(move || push_loop(thread_inner))
            .map_err(|error| io::Error::other(error.to_string()))?;
        Ok((Self { inner }, handle))
    }

    pub fn push_state(&self, args: Value) {
        let line = call_line("state", args);
        self.inner.mailbox.send(Out::State(line));
    }

    pub fn push_cursor(&self, args: Value) {
        let line = call_line("cursor", args);
        self.inner.mailbox.send(Out::Cursor(line));
    }

    pub fn command(&self, name: &str, body: Value) -> Result<(), String> {
        let line = json!({ "cmd": { name: body } }).to_string();
        let fd = connect_unix(&self.inner.path, Duration::from_millis(200))
            .map_err(|error| error.to_string())?;
        let stream = UnixStream::from(fd);
        match send_line(&stream, &line, &self.inner.shutdown)? {
            true => Ok(()),
            false => Err("daemon closed".to_owned()),
        }
    }

    pub fn execute_command(&self, name: &str, args: &Value) -> Result<(), String> {
        let (provider, method) = name
            .split_once('.')
            .filter(|(provider, method)| !provider.is_empty() && !method.is_empty())
            .ok_or_else(|| format!("invalid daemon command: {name}"))?;
        let body = command_body(method, args);
        if uses_call(provider, method) {
            let line = json!({
                "call": { "target": provider, "method": method, "args": args }
            })
            .to_string();
            if let Some(reply) = self.request_line(&line, Duration::from_millis(350))? {
                if reply.get("ok").and_then(Value::as_bool) == Some(true) {
                    return Ok(());
                }
                if reply.get("error").and_then(Value::as_str) == Some("UnknownMethod") {
                    return self.command(provider, json!({ method: body }));
                }
                return Err(reply
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("daemon call failed")
                    .to_owned());
            }
            return Ok(());
        }
        self.command(provider, json!({ method: body }))
    }

    fn request_line(&self, line: &str, wait: Duration) -> Result<Option<Value>, String> {
        let fd = connect_unix(&self.inner.path, Duration::from_millis(200))
            .map_err(|error| error.to_string())?;
        let stream = UnixStream::from(fd);
        let _ = stream.set_nonblocking(true);
        if !send_line(&stream, line, &self.inner.shutdown)? {
            return Err("daemon closed".to_owned());
        }
        let deadline = Instant::now() + wait;
        let mut buf = Vec::new();
        loop {
            loop {
                let mut chunk = [0u8; 4096];
                let mut reader = &stream;
                match reader.read(&mut chunk) {
                    Ok(0) => return Ok(None),
                    Ok(count) => buf.extend_from_slice(&chunk[..count]),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => return Ok(None),
                }
            }
            while let Some(pos) = buf.iter().position(|&byte| byte == b'\n') {
                let raw: Vec<u8> = buf.drain(..=pos).collect();
                let text = String::from_utf8_lossy(&raw[..raw.len().saturating_sub(1)]);
                let Ok(value) = serde_json::from_str::<Value>(text.trim()) else {
                    continue;
                };
                if value.get("ok").is_some() {
                    return Ok(Some(value));
                }
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            let ready = stream.as_fd();
            let mut fds = [PollFd::new(
                &ready,
                PollFlags::IN | PollFlags::ERR | PollFlags::HUP,
            )];
            match poll_timeout(&mut fds, deadline.saturating_duration_since(Instant::now())) {
                Ok(0) => return Ok(None),
                Ok(_) => {
                    if fds[0].revents().intersects(PollFlags::HUP | PollFlags::ERR)
                        && !fds[0].revents().intersects(PollFlags::IN)
                    {
                        return Ok(None);
                    }
                }
                Err(_) => return Ok(None),
            }
        }
    }
}

fn command_body(method: &str, args: &Value) -> Value {
    if let Some(object) = args.as_object()
        && object.len() == 1
        && let Some(value) = object.get(method)
    {
        return value.clone();
    }
    args.clone()
}

fn uses_call(provider: &str, method: &str) -> bool {
    match provider {
        "bar" | "config" | "daemon" | "disk" | "media" | "plugins" | "vms" => true,
        "audio" => method == "volume",
        "wallpaper" => matches!(method, "filmstrip" | "preview"),
        "ink" => matches!(method, "filmstrip" | "preview" | "frame"),
        _ => false,
    }
}

fn call_line(method: &str, args: Value) -> String {
    json!({
        "call": {
            "target": "lupa",
            "method": method,
            "args": args
        }
    })
    .to_string()
}

fn line_of(item: &Out) -> &str {
    match item {
        Out::State(line) | Out::Cursor(line) => line,
    }
}

fn push_loop(inner: Arc<DaemonInner>) {
    let mut pending: VecDeque<Out> = VecDeque::new();
    let mut retry_at = Instant::now();
    loop {
        if inner.shutdown.is_set() {
            break;
        }
        for item in inner.mailbox.take_all() {
            pending.push_back(item);
            if pending.len() > 128 {
                pending.pop_front();
            }
        }
        if !pending.is_empty() && Instant::now() >= retry_at {
            match connect_unix(&inner.path, Duration::from_millis(200)) {
                Ok(fd) => {
                    let stream = UnixStream::from(fd);
                    let _ = stream.set_nonblocking(true);
                    let mut failed = false;
                    while let Some(item) = pending.front() {
                        match send_line(&stream, line_of(item), &inner.shutdown) {
                            Ok(true) => {
                                pending.pop_front();
                            }
                            Ok(false) | Err(_) => {
                                failed = true;
                                break;
                            }
                        }
                    }
                    if failed {
                        let last_state = pending
                            .iter()
                            .rev()
                            .find(|item| matches!(item, Out::State(_)))
                            .cloned();
                        pending.clear();
                        if let Some(state) = last_state {
                            pending.push_back(state);
                        }
                        retry_at = Instant::now() + Duration::from_millis(300);
                    }
                }
                Err(_) => {
                    let last_state = pending
                        .iter()
                        .rev()
                        .find(|item| matches!(item, Out::State(_)))
                        .cloned();
                    pending.clear();
                    if let Some(state) = last_state {
                        pending.push_back(state);
                    }
                    retry_at = Instant::now() + Duration::from_millis(300);
                }
            }
        }
        let now = Instant::now();
        let timeout = if pending.is_empty() {
            Duration::from_millis(1000)
        } else {
            let remaining = retry_at.saturating_duration_since(now);
            remaining
                .min(Duration::from_millis(500))
                .max(Duration::from_millis(5))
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
    }
}

fn send_line(stream: &UnixStream, line: &str, shutdown: &Shutdown) -> Result<bool, String> {
    let mut data = Vec::with_capacity(line.len() + 1);
    data.extend_from_slice(line.as_bytes());
    data.push(b'\n');
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut written = 0usize;
    while written < data.len() {
        if shutdown.is_set() {
            return Ok(false);
        }
        let mut writer = stream;
        match writer.write(&data[written..]) {
            Ok(0) => return Err("closed".to_owned()),
            Ok(count) => written += count,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                wait_fd(stream.as_fd(), PollFlags::OUT, deadline)?;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(true)
}

pub fn spawn_lock_subscription(
    path: PathBuf,
    shutdown: Shutdown,
    resync: Arc<dyn Fn() + Send + Sync>,
    on_lock: Arc<dyn Fn(bool) + Send + Sync>,
    on_unknown: Arc<dyn Fn() + Send + Sync>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("lupa-lock".to_owned())
        .spawn(move || lock_loop(path, shutdown, resync, on_lock, on_unknown))
        .expect("spawn lock subscription")
}

fn lock_loop(
    path: PathBuf,
    shutdown: Shutdown,
    resync: Arc<dyn Fn() + Send + Sync>,
    on_lock: Arc<dyn Fn(bool) + Send + Sync>,
    on_unknown: Arc<dyn Fn() + Send + Sync>,
) {
    let mut stream: Option<UnixStream> = None;
    let mut retry_at = Instant::now();
    let mut buf: Vec<u8> = Vec::new();
    let mut last_lock: Option<bool> = None;
    let mut connected_before = false;
    loop {
        if shutdown.is_set() {
            break;
        }
        if stream.is_none() && Instant::now() >= retry_at {
            match connect_unix(&path, Duration::from_millis(200)) {
                Ok(fd) => {
                    let candidate = UnixStream::from(fd);
                    let _ = candidate.set_nonblocking(true);
                    match send_line(&candidate, "{\"sync\":true}", &shutdown) {
                        Ok(true) => {
                            stream = Some(candidate);
                            buf.clear();
                            if connected_before {
                                resync();
                            }
                            connected_before = true;
                        }
                        _ => {
                            retry_at = Instant::now() + Duration::from_millis(300);
                        }
                    }
                }
                Err(_) => {
                    retry_at = Instant::now() + Duration::from_millis(300);
                }
            }
        }
        let timeout = if stream.is_none() {
            let remaining = retry_at.saturating_duration_since(Instant::now());
            remaining
                .min(Duration::from_millis(500))
                .max(Duration::from_millis(5))
        } else {
            Duration::from_millis(1000)
        };
        let mut disconnect = false;
        if let Some(active) = stream.as_ref() {
            let stream_fd = active.as_fd();
            let shutdown_fd = shutdown.fd();
            let mut fds = [
                PollFd::new(
                    &stream_fd,
                    PollFlags::IN | PollFlags::ERR | PollFlags::HUP,
                ),
                PollFd::new(&shutdown_fd, PollFlags::IN),
            ];
            match poll_timeout(&mut fds, timeout) {
                Ok(0) => {}
                Ok(_) => {
                    if fds[1].revents().intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP) {
                        break;
                    }
                    let revents = fds[0].revents();
                    if revents.intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP) {
                        loop {
                            let mut tmp = [0u8; 4096];
                            let mut reader = active;
                            match reader.read(&mut tmp) {
                                Ok(0) => {
                                    disconnect = true;
                                    break;
                                }
                                Ok(count) => buf.extend_from_slice(&tmp[..count]),
                                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                                Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                                    continue;
                                }
                                Err(_) => {
                                    disconnect = true;
                                    break;
                                }
                            }
                        }
                    }
                }
                Err(_) => {
                    on_unknown();
                    break;
                }
            }
        } else {
            let shutdown_fd = shutdown.fd();
            let mut fds = [PollFd::new(&shutdown_fd, PollFlags::IN)];
            let _ = poll_timeout(&mut fds, timeout);
            if shutdown.is_set() {
                break;
            }
        }
        if disconnect {
            stream = None;
            buf.clear();
            last_lock = None;
            on_unknown();
            retry_at = Instant::now() + Duration::from_millis(300);
        }
        while let Some(pos) = buf.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let text = String::from_utf8_lossy(&line[..line.len().saturating_sub(1)]);
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if let Some(locked) = value
                .pointer("/lockscreen/locked")
                .and_then(Value::as_bool)
                && last_lock != Some(locked)
            {
                last_lock = Some(locked);
                on_lock(locked);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_payload_and_delivery_match_daemon_routes() {
        assert_eq!(command_body("focus", &json!({ "focus": 2 })), json!(2));
        assert_eq!(
            command_body("volume", &json!({ "id": 1, "level": 0.3 })),
            json!({ "id": 1, "level": 0.3 })
        );
        assert!(uses_call("audio", "volume"));
        assert!(!uses_call("workspaces", "focus"));
        assert!(uses_call("disk", "delete"));
        assert!(uses_call("media", "playPause"));
        assert!(uses_call("wallpaper", "filmstrip"));
        assert!(!uses_call("wallpaper", "apply"));
    }
}
