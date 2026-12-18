#![allow(dead_code)]
use std::collections::{HashMap, VecDeque};
use std::io::{IoSliceMut, Read, Write};
use std::mem::{MaybeUninit, size_of};
use std::os::fd::{AsFd, BorrowedFd, IntoRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lupa_core::ids::AgentId;
use lupa_core::proto::{InputOp, MediaDesc, media};
use lupa_core::ring::{Producer, Ring};
use lupa_engine::protocol::{
    self, Command as EngineCommand, Control as EngineControl, FeedbackEvent as EngineFeedback,
    PROTO_VERSION, Response as EngineResponse, fds_to_rings,
};
use lupa_engine::{EmbedVectors, OmniUsage, Placements, Residency, VramStatus};
use lupa_eyes::{ElementKind, Rect};
use lupa_hands::{Feedback, Hello, HelloAck, SOCK_MAGIC, SOCK_VERSION, fb};
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::io::{Errno, read as fd_read, write as fd_write};
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendFlags, recvmsg, send};
use rustix::time::Timespec;
use serde_json::Value;

static NEXT_PATH: AtomicU64 = AtomicU64::new(0);

pub fn temp_path(tag: &str) -> PathBuf {
    let unique = NEXT_PATH.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "lupa-app-{}-{tag}-{unique}.sock",
        std::process::id()
    ))
}

pub fn timespec(duration: Duration) -> Timespec {
    Timespec {
        tv_sec: duration.as_secs() as i64,
        tv_nsec: duration.subsec_nanos() as i64,
    }
}

pub fn poll_fds(fds: &mut [PollFd<'_>], timeout: Duration) -> usize {
    let ts = timespec(timeout);
    loop {
        match poll(fds, Some(&ts)) {
            Err(Errno::INTR) => continue,
            Err(error) => panic!("poll: {error}"),
            Ok(ready) => return ready,
        }
    }
}

pub fn trigger(fd: &OwnedFd) {
    let _ = fd_write(fd, &1u64.to_ne_bytes());
}

pub fn wait_readable(fd: BorrowedFd<'_>, events: PollFlags, deadline: Instant) {
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("poll timeout");
        let ts = timespec(remaining);
        let mut fds = [PollFd::new(&fd, events)];
        match poll(&mut fds, Some(&ts)) {
            Err(Errno::INTR) => continue,
            Err(error) => panic!("poll: {error}"),
            Ok(0) => panic!("poll timeout"),
            Ok(_) => return,
        }
    }
}

fn bytes_of<T>(value: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>()) }
}

fn recv_hello(stream: &UnixStream) -> (Hello, Vec<OwnedFd>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut bytes = [0u8; size_of::<Hello>()];
    let mut fds = Vec::new();
    let mut received = 0;
    while received < bytes.len() {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(7))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let mut iov = [IoSliceMut::new(&mut bytes[received..])];
        match recvmsg(stream, &mut iov, &mut control, RecvFlags::empty()) {
            Ok(msg) => {
                assert!(msg.bytes > 0, "eof before hello");
                received += msg.bytes;
                for item in control.drain() {
                    if let RecvAncillaryMessage::ScmRights(iter) = item {
                        fds.extend(iter);
                    }
                }
            }
            Err(Errno::INTR) => {}
            Err(Errno::AGAIN) => wait_readable(stream.as_fd(), PollFlags::IN, deadline),
            Err(error) => panic!("recvmsg: {error}"),
        }
    }
    let hello = unsafe { ptr::read_unaligned(bytes.as_ptr().cast::<Hello>()) };
    (hello, fds)
}

fn send_ack(stream: &UnixStream, ack: &HelloAck) {
    let bytes = bytes_of(ack);
    let mut sent = 0;
    while sent < bytes.len() {
        match send(stream, &bytes[sent..], SendFlags::empty()) {
            Ok(count) => sent += count,
            Err(Errno::INTR) => {}
            Err(Errno::AGAIN) => wait_readable(
                stream.as_fd(),
                PollFlags::OUT,
                Instant::now() + Duration::from_secs(2),
            ),
            Err(error) => panic!("send ack: {error}"),
        }
    }
}

pub enum PluginEvent {
    Connected {
        agent: u16,
        capture: bool,
        fds: usize,
    },
    Op {
        agent: AgentId,
        op: InputOp,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct CaptureShape {
    pub scale: f32,
    pub cap_w: u32,
    pub cap_h: u32,
}

pub struct FakePlugin {
    pub path: PathBuf,
    pub events: Receiver<PluginEvent>,
    stop: Arc<AtomicBool>,
    stop_fd: OwnedFd,
    accept: Option<JoinHandle<()>>,
    shape: Arc<std::sync::Mutex<CaptureShape>>,
    capture_feedback: Arc<std::sync::Mutex<Option<Producer<Feedback>>>>,
}

impl FakePlugin {
    pub fn start(tag: &str) -> Self {
        let path = temp_path(tag);
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).unwrap();
        let shape = Arc::new(std::sync::Mutex::new(CaptureShape {
            scale: 1.0,
            cap_w: 100,
            cap_h: 100,
        }));
        let capture_feedback: Arc<std::sync::Mutex<Option<Producer<Feedback>>>> =
            Arc::new(std::sync::Mutex::new(None));
        let (tx, events) = mpsc::channel();
        let accept_stop = stop.clone();
        let accept_fd = stop_fd.try_clone().unwrap();
        let accept_shape = shape.clone();
        let accept_feedback = capture_feedback.clone();
        let accept = thread::Builder::new()
            .name("fake-plugin".to_owned())
            .spawn(move || {
                plugin_accept_loop(
                    listener,
                    tx,
                    accept_stop,
                    accept_fd,
                    accept_shape,
                    accept_feedback,
                );
            })
            .unwrap();
        Self {
            path,
            events,
            stop,
            stop_fd,
            accept: Some(accept),
            shape,
            capture_feedback,
        }
    }

    pub fn set_capture_shape(&self, scale: f32, cap_w: u32, cap_h: u32) {
        *self.shape.lock().unwrap() = CaptureShape {
            scale,
            cap_w,
            cap_h,
        };
    }

    pub fn send_feedback(&self, window: u64) -> bool {
        let record = Feedback {
            kind: fb::PHYS_FOCUS,
            agent: 0xfffe,
            flags: 0,
            window,
            timestamp_ns: 1,
            op_timestamp_ns: 0,
            x: 0.0,
            y: 0.0,
            code: 0,
            reserved: 0,
            payload: [0; 16],
        };
        if let Some(producer) = self.capture_feedback.lock().unwrap().as_mut() {
            let ok = producer.push(record);
            producer.notify();
            ok
        } else {
            false
        }
    }

    pub fn stop(mut self) {
        if !self.stop.swap(true, Ordering::AcqRel) {
            trigger(&self.stop_fd);
        }
        if let Some(handle) = self.accept.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Drop for FakePlugin {
    fn drop(&mut self) {
        if !self.stop.swap(true, Ordering::AcqRel) {
            trigger(&self.stop_fd);
        }
        if let Some(handle) = self.accept.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

fn plugin_accept_loop(
    listener: UnixListener,
    tx: Sender<PluginEvent>,
    stop: Arc<AtomicBool>,
    stop_fd: OwnedFd,
    shape: Arc<std::sync::Mutex<CaptureShape>>,
    capture_feedback: Arc<std::sync::Mutex<Option<Producer<Feedback>>>>,
) {
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let listener_fd = listener.as_fd();
        let stop_borrow = stop_fd.as_fd();
        let mut fds = [
            PollFd::new(&listener_fd, PollFlags::IN),
            PollFd::new(&stop_borrow, PollFlags::IN),
        ];
        if poll_fds(&mut fds, Duration::from_millis(50)) == 0 {
            continue;
        }
        if fds[1]
            .revents()
            .intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP)
            || stop.load(Ordering::Acquire)
        {
            break;
        }
        if !fds[0].revents().intersects(PollFlags::IN) {
            continue;
        }
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    let connection_tx = tx.clone();
                    let connection_stop = stop.clone();
                    let connection_shape = shape.clone();
                    let connection_feedback = capture_feedback.clone();
                    let _ = thread::Builder::new()
                        .name("fake-plugin-conn".to_owned())
                        .spawn(move || {
                            plugin_conn_loop(
                                stream,
                                connection_tx,
                                connection_stop,
                                connection_shape,
                                connection_feedback,
                            );
                        });
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }
}

fn plugin_conn_loop(
    stream: UnixStream,
    tx: Sender<PluginEvent>,
    stop: Arc<AtomicBool>,
    shape: Arc<std::sync::Mutex<CaptureShape>>,
    capture_feedback: Arc<std::sync::Mutex<Option<Producer<Feedback>>>>,
) {
    let _ = stream.set_nonblocking(true);
    let (hello, fds) = recv_hello(&stream);
    let capture = (hello.reserved & 1) != 0;
    if !capture {
        let ack = HelloAck {
            magic: SOCK_MAGIC,
            version: SOCK_VERSION,
            agent: hello.agent,
            ok: 1,
        };
        send_ack(&stream, &ack);
        if tx
            .send(PluginEvent::Connected {
                agent: hello.agent,
                capture,
                fds: fds.len(),
            })
            .is_err()
        {
            return;
        }
        if fds.len() != 4 {
            return;
        }
        let mut iter = fds.into_iter();
        let cmd_shm = iter.next().unwrap().into_raw_fd();
        let cmd_evt = iter.next().unwrap().into_raw_fd();
        let _feedback_shm = iter.next().unwrap();
        let _feedback_evt = iter.next().unwrap();
        let Ok(cmd_ring) = (unsafe { Ring::<InputOp>::from_raw_fds(cmd_shm, cmd_evt) }) else {
            return;
        };
        let mut cmd = cmd_ring.into_consumer();
        loop {
            while let Some(op) = cmd.pop() {
                if tx
                    .send(PluginEvent::Op {
                        agent: AgentId(hello.agent),
                        op,
                    })
                    .is_err()
                {
                    return;
                }
            }
            if stop.load(Ordering::Acquire) {
                return;
            }
            let _ = cmd.wait(Some(Duration::from_millis(50)));
        }
    }
    if fds.len() != 7 {
        return;
    }
    let mut iter = fds.into_iter();
    let cmd_shm = iter.next().unwrap().into_raw_fd();
    let cmd_evt = iter.next().unwrap().into_raw_fd();
    let fb_shm = iter.next().unwrap().into_raw_fd();
    let fb_evt = iter.next().unwrap().into_raw_fd();
    let _pool = iter.next().unwrap();
    let media_shm = iter.next().unwrap().into_raw_fd();
    let media_evt = iter.next().unwrap().into_raw_fd();
    let Ok(cmd_ring) = (unsafe { Ring::<InputOp>::from_raw_fds(cmd_shm, cmd_evt) }) else {
        return;
    };
    let Ok(fb_ring) = (unsafe { Ring::<Feedback>::from_raw_fds(fb_shm, fb_evt) }) else {
        return;
    };
    let Ok(media_ring) = (unsafe { Ring::<MediaDesc>::from_raw_fds(media_shm, media_evt) }) else {
        return;
    };
    *capture_feedback.lock().unwrap() = Some(fb_ring.into_producer());
    let ack = HelloAck {
        magic: SOCK_MAGIC,
        version: SOCK_VERSION,
        agent: hello.agent,
        ok: 1,
    };
    send_ack(&stream, &ack);
    if tx
        .send(PluginEvent::Connected {
            agent: hello.agent,
            capture,
            fds: 7,
        })
        .is_err()
    {
        return;
    }
    let mut cmd = cmd_ring.into_consumer();
    let mut media = media_ring.into_producer();
    let mut windows: HashMap<u64, u32> = HashMap::new();
    let mut next_stream = 7u32;
    let mut seq = 1u64;
    loop {
        while let Some(op) = cmd.pop() {
            let _ = tx.send(PluginEvent::Op {
                agent: AgentId(hello.agent),
                op,
            });
            if op.kind == 10 {
                let window = if op.window == 0 { 4242 } else { op.window };
                let stream_id = *windows.entry(window).or_insert_with(|| {
                    let id = next_stream;
                    next_stream += 1;
                    id
                });
                let current_shape = *shape.lock().unwrap();
                let cap_w = current_shape.cap_w.max(1);
                let cap_h = current_shape.cap_h.max(1);
                let tile = 128u32;
                let cols = cap_w.div_ceil(tile);
                let rows = cap_h.div_ceil(tile);
                let mut payload = [0u8; 16];
                for (index, value) in [cap_w, cap_h, cols, rows].iter().enumerate() {
                    payload[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
                }
                let record = Feedback {
                    kind: 11,
                    agent: hello.agent,
                    flags: 0,
                    window,
                    timestamp_ns: seq,
                    op_timestamp_ns: 0,
                    x: current_shape.scale,
                    y: tile as f32,
                    code: stream_id,
                    reserved: 0,
                    payload,
                };
                if let Some(producer) = capture_feedback.lock().unwrap().as_mut() {
                    let _ = producer.push(record);
                    producer.notify();
                }
                for row in 0..rows {
                    for col in 0..cols {
                        let tile_x = col * tile;
                        let tile_y = row * tile;
                        let width = (cap_w - tile_x).min(tile);
                        let height = (cap_h - tile_y).min(tile);
                        let mut desc = MediaDesc {
                            kind: media::kind::SCREEN_TILE,
                            stream_id,
                            pts_ns: seq,
                            width,
                            height,
                            stride: width * 4,
                            format: media::FORMAT_VIDEO_RGBA8,
                            channels: 0,
                            sample_rate: 0,
                            slot: (seq % 32) as u32,
                            byte_len: 0,
                            frames: 1,
                            flags: media::flags::FULL,
                            seq,
                        };
                        desc.set_tile(tile_x, tile_y);
                        seq += 1;
                        let _ = media.push(desc);
                    }
                }
                media.notify();
            }
        }
        if stop.load(Ordering::Acquire) {
            return;
        }
        let _ = cmd.wait(Some(Duration::from_millis(50)));
    }
}

pub struct FakeDaemon {
    pub path: PathBuf,
    pub calls: Receiver<Value>,
    stop: Arc<AtomicBool>,
    stop_fd: OwnedFd,
    lock: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

impl FakeDaemon {
    pub fn start(tag: &str) -> Self {
        let path = temp_path(tag);
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).unwrap();
        let lock = Arc::new(AtomicBool::new(false));
        let (tx, calls) = mpsc::channel();
        let accept_stop = stop.clone();
        let accept_fd = stop_fd.try_clone().unwrap();
        let accept_lock = lock.clone();
        let accept = thread::Builder::new()
            .name("fake-daemon".to_owned())
            .spawn(move || daemon_accept_loop(listener, tx, accept_stop, accept_fd, accept_lock))
            .unwrap();
        Self {
            path,
            calls,
            stop,
            stop_fd,
            lock,
            accept: Some(accept),
        }
    }

    pub fn set_locked(&self, locked: bool) {
        self.lock.store(locked, Ordering::Release);
    }

    pub fn stop(mut self) {
        if !self.stop.swap(true, Ordering::AcqRel) {
            trigger(&self.stop_fd);
        }
        if let Some(handle) = self.accept.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Drop for FakeDaemon {
    fn drop(&mut self) {
        if !self.stop.swap(true, Ordering::AcqRel) {
            trigger(&self.stop_fd);
        }
        if let Some(handle) = self.accept.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

fn daemon_accept_loop(
    listener: UnixListener,
    tx: Sender<Value>,
    stop: Arc<AtomicBool>,
    stop_fd: OwnedFd,
    lock: Arc<AtomicBool>,
) {
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let listener_fd = listener.as_fd();
        let stop_borrow = stop_fd.as_fd();
        let mut fds = [
            PollFd::new(&listener_fd, PollFlags::IN),
            PollFd::new(&stop_borrow, PollFlags::IN),
        ];
        if poll_fds(&mut fds, Duration::from_millis(50)) == 0 {
            continue;
        }
        if fds[1]
            .revents()
            .intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP)
            || stop.load(Ordering::Acquire)
        {
            break;
        }
        if !fds[0].revents().intersects(PollFlags::IN) {
            continue;
        }
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    let connection_tx = tx.clone();
                    let connection_stop = stop.clone();
                    let connection_lock = lock.clone();
                    let _ = thread::Builder::new()
                        .name("fake-daemon-conn".to_owned())
                        .spawn(move || {
                            daemon_conn_loop(stream, connection_tx, connection_stop, connection_lock);
                        });
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }
}

fn daemon_conn_loop(
    stream: UnixStream,
    tx: Sender<Value>,
    stop: Arc<AtomicBool>,
    lock: Arc<AtomicBool>,
) {
    let _ = stream.set_nonblocking(true);
    let mut buf: Vec<u8> = Vec::new();
    let mut subscribed = false;
    let mut last_lock = false;
    loop {
        let mut closed = false;
        loop {
            let mut tmp = [0u8; 4096];
            let mut reader = &stream;
            match reader.read(&mut tmp) {
                Ok(0) => {
                    closed = true;
                    break;
                }
                Ok(count) => buf.extend_from_slice(&tmp[..count]),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    closed = true;
                    break;
                }
            }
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
            if value.get("sync").is_some() {
                subscribed = true;
                last_lock = lock.load(Ordering::Acquire);
                let snapshot = format!("{{\"lockscreen\":{{\"locked\":{last_lock}}}}}\n");
                let mut writer = &stream;
                let _ = writer.write_all(snapshot.as_bytes());
            } else if (value.get("call").is_some() || value.get("cmd").is_some())
                && tx.send(value).is_err()
            {
                return;
            }
        }
        if subscribed && !closed {
            let current = lock.load(Ordering::Acquire);
            if current != last_lock {
                last_lock = current;
                let snapshot = format!("{{\"lockscreen\":{{\"locked\":{current}}}}}\n");
                let mut writer = &stream;
                let _ = writer.write_all(snapshot.as_bytes());
            }
        }
        if closed || stop.load(Ordering::Acquire) {
            break;
        }
        let stream_fd = stream.as_fd();
        let mut fds = [PollFd::new(
            &stream_fd,
            PollFlags::IN | PollFlags::HUP | PollFlags::ERR,
        )];
        match poll(&mut fds, Some(&timespec(Duration::from_millis(50)))) {
            Ok(_) => {}
            Err(Errno::INTR) => {}
            Err(_) => break,
        }
    }
}

pub fn wait_plugin_event(
    receiver: &Receiver<PluginEvent>,
    timeout: Duration,
    mut predicate: impl FnMut(&PluginEvent) -> bool,
) -> PluginEvent {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("plugin event timeout");
        match receiver.recv_timeout(remaining) {
            Ok(event) => {
                if predicate(&event) {
                    return event;
                }
            }
            Err(_) => panic!("plugin event timeout"),
        }
    }
}

pub fn wait_call(
    receiver: &Receiver<Value>,
    timeout: Duration,
    mut predicate: impl FnMut(&Value) -> bool,
) -> Value {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("daemon call timeout");
        match receiver.recv_timeout(remaining) {
            Ok(value) => {
                if predicate(&value) {
                    return value;
                }
            }
            Err(_) => panic!("daemon call timeout"),
        }
    }
}

pub fn wait_until(mut predicate: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if predicate() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::yield_now();
    }
}

pub fn call_method_and_args(value: &Value) -> (String, Value) {
    let call = value.get("call").unwrap();
    let method = call
        .get("method")
        .and_then(Value::as_str)
        .unwrap()
        .to_owned();
    let args = call.get("args").cloned().unwrap_or(Value::Null);
    (method, args)
}

pub fn ui_command(path: &std::path::Path, value: Value) {
    let mut stream = UnixStream::connect(path).unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    stream.write_all(value.to_string().as_bytes()).unwrap();
    stream.write_all(b"\n").unwrap();
    stream.flush().unwrap();
}

pub fn read_available(fd: BorrowedFd<'_>) {
    let mut buf = [0u8; 8];
    loop {
        match fd_read(fd, &mut buf) {
            Err(Errno::INTR) => continue,
            Ok(_) => continue,
            Err(_) => break,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum EngineLog {
    Warm {
        ears: bool,
        eyes: bool,
        omni: bool,
    },
    Unload,
    Listen {
        mode: String,
        down: bool,
    },
    Ocr {
        window: u64,
        width: u32,
        height: u32,
    },
    Status,
    OmniText {
        t_ns: u64,
        text: String,
    },
    OmniAsk {
        id: u64,
        question: String,
        grammar: Option<String>,
        lora_scale: f32,
        grounding: bool,
    },
    OmniDecode {
        reason: String,
    },
    OmniFrame {
        t_ns: u64,
        width: u32,
        height: u32,
        data: Vec<u8>,
    },
}

type FeedbackSlot = Arc<std::sync::Mutex<Option<Producer<EngineFeedback>>>>;

pub struct FakeEngine {
    pub path: PathBuf,
    logs: Arc<std::sync::Mutex<Vec<EngineLog>>>,
    feedback: FeedbackSlot,
    detection: Arc<std::sync::Mutex<(i32, i32, i32, i32)>>,
    listen_gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    warm_gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    omni_gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    omni_answer: Arc<std::sync::Mutex<Option<(String, OmniUsage)>>>,
    placements: Arc<std::sync::Mutex<Placements>>,
    vram: Arc<std::sync::Mutex<VramStatus>>,
    stop: Arc<AtomicBool>,
    stop_fd: OwnedFd,
    accept: Option<JoinHandle<()>>,
}

impl FakeEngine {
    pub fn start(tag: &str) -> Self {
        let path = temp_path(tag);
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let logs = Arc::new(std::sync::Mutex::new(Vec::new()));
        let feedback: FeedbackSlot = Arc::new(std::sync::Mutex::new(None));
        let detection = Arc::new(std::sync::Mutex::new((10, 10, 40, 20)));
        let listen_gate = Arc::new((std::sync::Mutex::new(true), std::sync::Condvar::new()));
        let warm_gate = Arc::new((std::sync::Mutex::new(true), std::sync::Condvar::new()));
        let omni_gate = Arc::new((std::sync::Mutex::new(true), std::sync::Condvar::new()));
        let omni_answer: Arc<std::sync::Mutex<Option<(String, OmniUsage)>>> =
            Arc::new(std::sync::Mutex::new(None));
        let placements = Arc::new(std::sync::Mutex::new(Placements::default()));
        let vram = Arc::new(std::sync::Mutex::new(VramStatus::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let stop_fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).unwrap();
        let accept_stop = stop.clone();
        let accept_fd = stop_fd.try_clone().unwrap();
        let accept_logs = logs.clone();
        let accept_feedback = feedback.clone();
        let accept_detection = detection.clone();
        let accept_gate = listen_gate.clone();
        let accept_warm_gate = warm_gate.clone();
        let accept_omni_gate = omni_gate.clone();
        let accept_omni_answer = omni_answer.clone();
        let accept_placements = placements.clone();
        let accept_vram = vram.clone();
        let accept = thread::Builder::new()
            .name("fake-engine".to_owned())
            .spawn(move || {
                engine_accept_loop(
                    listener,
                    accept_logs,
                    accept_feedback,
                    accept_detection,
                    accept_gate,
                    accept_warm_gate,
                    accept_omni_gate,
                    accept_omni_answer,
                    accept_placements,
                    accept_vram,
                    accept_stop,
                    accept_fd,
                );
            })
            .unwrap();
        Self {
            path,
            logs,
            feedback,
            detection,
            listen_gate,
            warm_gate,
            omni_gate,
            omni_answer,
            placements,
            vram,
            stop,
            stop_fd,
            accept: Some(accept),
        }
    }

    pub fn set_detection(&self, x: i32, y: i32, w: i32, h: i32) {
        *self.detection.lock().unwrap() = (x, y, w, h);
    }

    pub fn hold_listen(&self) {
        *self.listen_gate.0.lock().unwrap() = false;
    }

    pub fn release_listen(&self) {
        *self.listen_gate.0.lock().unwrap() = true;
        self.listen_gate.1.notify_all();
    }

    pub fn hold_warm(&self) {
        *self.warm_gate.0.lock().unwrap() = false;
    }

    pub fn release_warm(&self) {
        *self.warm_gate.0.lock().unwrap() = true;
        self.warm_gate.1.notify_all();
    }

    pub fn hold_omni(&self) {
        *self.omni_gate.0.lock().unwrap() = false;
    }

    pub fn release_omni(&self) {
        *self.omni_gate.0.lock().unwrap() = true;
        self.omni_gate.1.notify_all();
    }

    pub fn set_omni_answer(&self, text: Option<&str>) {
        *self.omni_answer.lock().unwrap() = text.map(|text| (text.to_owned(), OmniUsage::default()));
    }

    pub fn set_omni_answer_with_usage(&self, text: &str, usage: OmniUsage) {
        *self.omni_answer.lock().unwrap() = Some((text.to_owned(), usage));
    }

    pub fn set_placements(&self, placements: Placements) {
        *self.placements.lock().unwrap() = placements;
    }

    pub fn set_vram(&self, vram: VramStatus) {
        *self.vram.lock().unwrap() = vram;
    }

    pub fn emit(&self, event: EngineFeedback) -> bool {
        let mut slot = self.feedback.lock().unwrap();
        if let Some(producer) = slot.as_mut() {
            let ok = producer.push(event);
            producer.notify();
            ok
        } else {
            false
        }
    }

    pub fn logs(&self) -> Vec<EngineLog> {
        self.logs.lock().unwrap().clone()
    }

    pub fn stop(mut self) {
        if !self.stop.swap(true, Ordering::AcqRel) {
            trigger(&self.stop_fd);
        }
        if let Some(handle) = self.accept.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Drop for FakeEngine {
    fn drop(&mut self) {
        if !self.stop.swap(true, Ordering::AcqRel) {
            trigger(&self.stop_fd);
        }
        if let Some(handle) = self.accept.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

#[allow(clippy::too_many_arguments)]
fn engine_accept_loop(
    listener: UnixListener,
    logs: Arc<std::sync::Mutex<Vec<EngineLog>>>,
    feedback: FeedbackSlot,
    detection: Arc<std::sync::Mutex<(i32, i32, i32, i32)>>,
    listen_gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    warm_gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    omni_gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    omni_answer: Arc<std::sync::Mutex<Option<(String, OmniUsage)>>>,
    placements: Arc<std::sync::Mutex<Placements>>,
    vram: Arc<std::sync::Mutex<VramStatus>>,
    stop: Arc<AtomicBool>,
    stop_fd: OwnedFd,
) {
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let listener_fd = listener.as_fd();
        let stop_borrow = stop_fd.as_fd();
        let mut fds = [
            PollFd::new(&listener_fd, PollFlags::IN),
            PollFd::new(&stop_borrow, PollFlags::IN),
        ];
        if poll_fds(&mut fds, Duration::from_millis(50)) == 0 {
            continue;
        }
        if fds[1]
            .revents()
            .intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP)
            || stop.load(Ordering::Acquire)
        {
            break;
        }
        if !fds[0].revents().intersects(PollFlags::IN) {
            continue;
        }
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    let connection_logs = logs.clone();
                    let connection_feedback = feedback.clone();
                    let connection_detection = detection.clone();
                    let connection_gate = listen_gate.clone();
                    let connection_warm_gate = warm_gate.clone();
                    let connection_omni_gate = omni_gate.clone();
                    let connection_omni_answer = omni_answer.clone();
                    let connection_placements = placements.clone();
                    let connection_vram = vram.clone();
                    let connection_stop = stop.clone();
                    let _ = thread::Builder::new()
                        .name("fake-engine-conn".to_owned())
                        .spawn(move || {
                            engine_conn_loop(
                                stream,
                                connection_logs,
                                connection_feedback,
                                connection_detection,
                                connection_gate,
                                connection_warm_gate,
                                connection_omni_gate,
                                connection_omni_answer,
                                connection_placements,
                                connection_vram,
                                connection_stop,
                            );
                        });
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn engine_conn_loop(
    stream: UnixStream,
    logs: Arc<std::sync::Mutex<Vec<EngineLog>>>,
    feedback: FeedbackSlot,
    detection: Arc<std::sync::Mutex<(i32, i32, i32, i32)>>,
    listen_gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    warm_gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    omni_gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    omni_answer: Arc<std::sync::Mutex<Option<(String, OmniUsage)>>>,
    placements: Arc<std::sync::Mutex<Placements>>,
    vram: Arc<std::sync::Mutex<VramStatus>>,
    stop: Arc<AtomicBool>,
) {
    let Ok((hello, fds, leftover)) = protocol::recv_hello(&stream) else {
        return;
    };
    if !matches!(hello, EngineCommand::Hello { proto } if proto == PROTO_VERSION) {
        return;
    }
    let Ok((audio, feedback_ring, screen_ring, pool)) = fds_to_rings(fds) else {
        return;
    };
    let _audio = audio.into_consumer();
    let feedback_producer = feedback_ring.into_producer();
    *feedback.lock().unwrap() = Some(feedback_producer);
    let mut screen = screen_ring.into_consumer();
    let _ = stream.set_nonblocking(true);
    let mut control = EngineControl::new(stream, &leftover);
    let mut hello_reply = EngineResponse::ok();
    hello_reply.proto = Some(PROTO_VERSION);
    if control.write_line(&hello_reply).is_err() {
        return;
    }
    let mut ears_loaded = false;
    let mut eyes_loaded = false;
    let mut omni_loaded = false;
    let mut always_listening = false;
    let mut ptt = false;
    let mut pending_screen: VecDeque<(u64, u32, u32, u32, u64)> = VecDeque::new();
    loop {
        while let Some(desc) = screen.pop() {
            if desc.kind == media::kind::SCREEN_TILE
                && desc.flags & (media::flags::THUMBNAIL | protocol::MEDIA_FLAG_OMNI) != 0
            {
                if desc.flags & protocol::MEDIA_FLAG_OMNI != 0 {
                    let data = pool
                        .data(desc.slot, desc.byte_len)
                        .map(|bytes| bytes.to_vec())
                        .unwrap_or_default();
                    logs.lock().unwrap().push(EngineLog::OmniFrame {
                        t_ns: desc.pts_ns,
                        width: desc.width,
                        height: desc.height,
                        data,
                    });
                }
                let _ = pool.release(desc.slot, desc.seq);
            } else if desc.kind == media::kind::SCREEN_TILE {
                pending_screen.push_back((
                    u64::from(desc.stream_id),
                    desc.width,
                    desc.height,
                    desc.slot,
                    desc.seq,
                ));
            } else {
                let _ = pool.release(desc.slot, desc.seq);
            }
        }
        while let Some(line) = control.take_line() {
            let Ok(command) = serde_json::from_slice::<EngineCommand>(&line) else {
                let _ = control.write_line(&EngineResponse::error("bad command"));
                continue;
            };
            let response = match command {
                EngineCommand::Hello { .. } => EngineResponse::error("already greeted"),
                EngineCommand::Warm { ears, eyes, omni } => {
                    if omni {
                        logs.lock()
                            .unwrap()
                            .push(EngineLog::Warm { ears, eyes, omni });
                        {
                            let mut released = warm_gate.0.lock().unwrap();
                            while !*released {
                                let (guard, _) = warm_gate
                                    .1
                                    .wait_timeout(released, Duration::from_millis(100))
                                    .unwrap();
                                released = guard;
                            }
                        }
                    }
                    if ears {
                        ears_loaded = true;
                    }
                    if eyes {
                        eyes_loaded = true;
                    }
                    if omni {
                        omni_loaded = true;
                    }
                    if !omni {
                        logs.lock()
                            .unwrap()
                            .push(EngineLog::Warm { ears, eyes, omni });
                    }
                    let mut response = EngineResponse::ok();
                    response.residency = Some(Residency {
                        ears: ears_loaded,
                        eyes: eyes_loaded,
                        omni: omni_loaded,
                        placements: *placements.lock().unwrap(),
                    });
                    response.vram = Some(*vram.lock().unwrap());
                    response
                }
                EngineCommand::Unload => {
                    ears_loaded = false;
                    eyes_loaded = false;
                    omni_loaded = false;
                    logs.lock().unwrap().push(EngineLog::Unload);
                    let mut response = EngineResponse::ok();
                    response.residency = Some(Residency::default());
                    response.vram = Some(*vram.lock().unwrap());
                    response
                }
                EngineCommand::Listen { mode, down } => {
                    logs.lock().unwrap().push(EngineLog::Listen {
                        mode: mode.clone(),
                        down,
                    });
                    {
                        let mut released = listen_gate.0.lock().unwrap();
                        while !*released {
                            let (guard, _) = listen_gate
                                .1
                                .wait_timeout(released, Duration::from_millis(100))
                                .unwrap();
                            released = guard;
                        }
                    }
                    match mode.as_str() {
                        "on" => always_listening = true,
                        "off" => always_listening = false,
                        "toggle" => always_listening = !always_listening,
                        "ptt" => ptt = down,
                        _ => {
                            let _ = control.write_line(&EngineResponse::error("unknown mode"));
                            continue;
                        }
                    }
                    EngineResponse::ok()
                }
                EngineCommand::OmniCancel => EngineResponse::ok(),
                EngineCommand::Ocr { window, .. } => {
                    let found = pending_screen
                        .iter()
                        .position(|frame| frame.0 == window)
                        .map(|index| pending_screen.remove(index).unwrap());
                    let Some((_, width, height, slot, seq)) = found else {
                        let _ = control.write_line(&EngineResponse::error("no frame for window"));
                        continue;
                    };
                    let _ = pool.release(slot, seq);
                    if width == 0 || height == 0 {
                        let _ = control.write_line(&EngineResponse::error("no frame for window"));
                        continue;
                    }
                    logs.lock().unwrap().push(EngineLog::Ocr {
                        window,
                        width,
                        height,
                    });
                    let (dx, dy, dw, dh) = *detection.lock().unwrap();
                    let event = EngineFeedback::detection(
                        window,
                        Rect::new(dx, dy, dw, dh),
                        ElementKind::Button,
                        0.9,
                        Some("Send"),
                        None,
                        1,
                    );
                    if let Some(producer) = feedback.lock().unwrap().as_mut() {
                        let _ = producer.push(event);
                        producer.notify();
                    }
                    let mut response = EngineResponse::ok();
                    response.count = Some(1);
                    response
                }
                EngineCommand::Embed { .. } => {
                    let mut response = EngineResponse::ok();
                    response.vectors = Some(EmbedVectors {
                        images: Vec::new(),
                        texts: Vec::new(),
                    });
                    response
                }
                EngineCommand::OmniText { t_ns, text } => {
                    logs.lock()
                        .unwrap()
                        .push(EngineLog::OmniText { t_ns, text });
                    EngineResponse::ok()
                }
                EngineCommand::OmniAsk {
                    id,
                    question,
                    grammar,
                    lora_scale,
                    grounding,
                } => {
                    logs.lock().unwrap().push(EngineLog::OmniAsk {
                        id,
                        question: question.clone(),
                        grammar: grammar.clone(),
                        lora_scale,
                        grounding,
                    });
                    {
                        let mut released = omni_gate.0.lock().unwrap();
                        while !*released {
                            let (guard, _) = omni_gate
                                .1
                                .wait_timeout(released, Duration::from_millis(100))
                                .unwrap();
                            released = guard;
                        }
                    }
                    let answer = omni_answer.lock().unwrap().clone();
                    if let Some((answer, usage)) = answer
                        && let Some(producer) = feedback.lock().unwrap().as_mut()
                    {
                        let _ = producer.push(EngineFeedback::omni_answer_with_usage(
                            id, &answer, usage, 1,
                        ));
                        producer.notify();
                    }
                    EngineResponse::ok()
                }
                EngineCommand::OmniDecode { reason } => {
                    logs.lock().unwrap().push(EngineLog::OmniDecode { reason });
                    if let Some(producer) = feedback.lock().unwrap().as_mut() {
                        let _ = producer.push(EngineFeedback::omni_token("tok", 1));
                        producer.notify();
                    }
                    EngineResponse::ok()
                }
                EngineCommand::Status => {
                    logs.lock().unwrap().push(EngineLog::Status);
                    let mut response = EngineResponse::ok();
                    response.residency = Some(Residency {
                        ears: ears_loaded,
                        eyes: eyes_loaded,
                        omni: omni_loaded,
                        placements: *placements.lock().unwrap(),
                    });
                    response.listening = Some(always_listening || ptt);
                    response.vram = Some(*vram.lock().unwrap());
                    response
                }
            };
            if control.write_line(&response).is_err() {
                return;
            }
        }
        if stop.load(Ordering::Acquire) {
            return;
        }
        let stream_fd = control.stream().as_fd();
        let mut fds = [PollFd::new(
            &stream_fd,
            PollFlags::IN | PollFlags::HUP | PollFlags::ERR,
        )];
        match poll(&mut fds, Some(&timespec(Duration::from_millis(50)))) {
            Ok(0) => {}
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(_) => return,
        }
        if fds[0]
            .revents()
            .intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR)
        {
            match control.read_more() {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => return,
            }
        }
    }
}
