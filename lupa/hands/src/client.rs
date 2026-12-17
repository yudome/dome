use std::env;
use std::fmt;
use std::fs;
use std::io::{self, ErrorKind, IoSlice};
use std::mem::{MaybeUninit, offset_of, size_of};
use std::os::fd::{AsFd, BorrowedFd, IntoRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::ptr;
use std::slice;
use std::time::{Duration, Instant};

use lupa_core::ids::AgentId;
use lupa_core::pool::{PoolView, SlotPool};
use lupa_core::proto::{InputOp, MediaDesc, capture, op};
use lupa_core::ring::{Consumer, Producer, Ring};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::{Errno, dup};
use rustix::net::{
    AddressFamily, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketAddrUnix,
    SocketFlags, SocketType, recv, sendmsg, socket_with, sockopt,
};
use rustix::time::Timespec;

use crate::batch::Batch;
use crate::motion::Point;

pub const SOCK_MAGIC: u32 = 0x6c75_7061;
pub const SOCK_VERSION: u16 = 1;
pub const CMD_RING_CAPACITY: usize = 1024;
pub const FEEDBACK_RING_CAPACITY: usize = 4096;
pub const MEDIA_RING_CAPACITY: usize = 1024;
pub const HELLO_FLAG_CAPTURE: u16 = 1;
pub const CAPTURE_AGENT: AgentId = AgentId(0xfffe);
pub const CAPTURE_TILE_SIZE: u32 = 128;
pub const CAPTURE_SLOT_BYTES: u32 = CAPTURE_TILE_SIZE * CAPTURE_TILE_SIZE * 4;
pub const CAPTURE_POOL_SLOTS: u32 = 32;

pub mod fb {
    pub const ACK: u32 = 1;
    pub const ERROR: u32 = 2;
    pub const PHYS_MOVE: u32 = 3;
    pub const PHYS_BUTTON: u32 = 4;
    pub const PHYS_AXIS: u32 = 5;
    pub const PHYS_KEY: u32 = 6;
    pub const PHYS_FOCUS: u32 = 7;
    pub const USER_TOUCHED: u32 = 8;
    pub const CONTROL: u32 = 9;
    pub const FALLBACK: u32 = 10;
    pub const CAPTURE_META: u32 = 11;
}

pub mod err {
    pub const BAD_KIND: u32 = 1;
    pub const BAD_AGENT: u32 = 2;
    pub const BAD_WINDOW: u32 = 3;
    pub const OUT_OF_RANGE: u32 = 4;
    pub const BAD_TEXT: u32 = 5;
    pub const BAD_FLAGS: u32 = 6;
    pub const UNMAPPABLE: u32 = 7;
    pub const NO_FOCUS: u32 = 8;
}

pub mod ctrl {
    pub const STOP: u32 = 1;
    pub const KILL: u32 = 2;
}

pub mod fallback {
    pub const NO_POINTER: u32 = 1;
    pub const NO_KEYBOARD: u32 = 2;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hello {
    pub magic: u32,
    pub version: u16,
    pub agent: u16,
    pub color: u16,
    pub reserved: u16,
}

impl Hello {
    pub fn new(agent: AgentId, color: u16) -> Self {
        Self {
            magic: SOCK_MAGIC,
            version: SOCK_VERSION,
            agent: agent.0,
            color,
            reserved: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HelloAck {
    pub magic: u32,
    pub version: u16,
    pub agent: u16,
    pub ok: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feedback {
    pub kind: u32,
    pub agent: u16,
    pub flags: u16,
    pub window: u64,
    pub timestamp_ns: u64,
    pub op_timestamp_ns: u64,
    pub x: f32,
    pub y: f32,
    pub code: u32,
    pub reserved: u32,
    pub payload: [u8; 16],
}

impl Feedback {
    pub fn capture_meta(&self) -> Option<CaptureMeta> {
        if self.kind != fb::CAPTURE_META {
            return None;
        }
        let word = |offset: usize| {
            u32::from_ne_bytes([
                self.payload[offset],
                self.payload[offset + 1],
                self.payload[offset + 2],
                self.payload[offset + 3],
            ])
        };
        Some(CaptureMeta {
            window: self.window,
            stream_id: self.code,
            scale: self.x,
            tile_size: self.y as u32,
            cap_w: word(0),
            cap_h: word(4),
            cols: word(8),
            rows: word(12),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureMeta {
    pub window: u64,
    pub stream_id: u32,
    pub scale: f32,
    pub tile_size: u32,
    pub cap_w: u32,
    pub cap_h: u32,
    pub cols: u32,
    pub rows: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConnectOpts {
    pub capture: bool,
}

pub struct Capture {
    pub media: Consumer<MediaDesc>,
    pub pool: PoolView,
}

const _: () = assert!(size_of::<Hello>() == 12);
const _: () = assert!(size_of::<HelloAck>() == 12);
const _: () = assert!(size_of::<Feedback>() == 64);
const _: () = assert!(offset_of!(Feedback, timestamp_ns) == 16);
const _: () = assert!(offset_of!(Feedback, op_timestamp_ns) == 24);
const _: () = assert!(offset_of!(Feedback, x) == 32);
const _: () = assert!(offset_of!(Feedback, code) == 40);
const _: () = assert!(offset_of!(Feedback, payload) == 48);

#[derive(Debug)]
pub enum ClientError {
    Io(io::Error),
    SocketMissing,
    Timeout,
    Disconnected,
    InvalidAck,
    Rejected(u32),
    RingFull,
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "io error: {error}"),
            Self::SocketMissing => write!(f, "lupa socket not found"),
            Self::Timeout => write!(f, "lupa handshake timed out"),
            Self::Disconnected => write!(f, "lupa socket closed during handshake"),
            Self::InvalidAck => write!(f, "invalid lupa hello ack"),
            Self::Rejected(ok) => write!(f, "lupa hello rejected ok={ok}"),
            Self::RingFull => write!(f, "lupa command ring full"),
        }
    }
}

impl std::error::Error for ClientError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for ClientError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<Errno> for ClientError {
    fn from(error: Errno) -> Self {
        let error: io::Error = error.into();
        Self::Io(error)
    }
}

pub struct PluginClient {
    agent: AgentId,
    socket: OwnedFd,
    feedback_event: OwnedFd,
    media_event: Option<OwnedFd>,
    cmd: Producer<InputOp>,
    feedback: Consumer<Feedback>,
    capture_state: Option<Capture>,
    ops: Vec<InputOp>,
}

impl PluginClient {
    pub fn connect(agent: AgentId, color: u16, timeout: Duration) -> Result<Self, ClientError> {
        let path = resolve_socket_path()?;
        Self::connect_to(&path, agent, color, timeout)
    }

    pub fn connect_with(
        agent: AgentId,
        color: u16,
        timeout: Duration,
        opts: ConnectOpts,
    ) -> Result<Self, ClientError> {
        let path = resolve_socket_path()?;
        Self::connect_to_with(&path, agent, color, timeout, opts)
    }

    pub fn connect_to(
        path: &Path,
        agent: AgentId,
        color: u16,
        timeout: Duration,
    ) -> Result<Self, ClientError> {
        Self::connect_to_with(path, agent, color, timeout, ConnectOpts::default())
    }

    pub fn connect_to_with(
        path: &Path,
        agent: AgentId,
        color: u16,
        timeout: Duration,
        opts: ConnectOpts,
    ) -> Result<Self, ClientError> {
        let deadline = Instant::now() + timeout;
        let cmd_ring = Ring::<InputOp>::create(CMD_RING_CAPACITY)?;
        let feedback_ring = Ring::<Feedback>::create(FEEDBACK_RING_CAPACITY)?;
        let media_ring = if opts.capture {
            Some(Ring::<MediaDesc>::create(MEDIA_RING_CAPACITY)?)
        } else {
            None
        };
        let slot_pool = if opts.capture {
            Some(SlotPool::create(CAPTURE_POOL_SLOTS, CAPTURE_SLOT_BYTES)?)
        } else {
            None
        };
        let pool_view = if let Some(pool) = slot_pool.as_ref() {
            Some(unsafe { PoolView::from_raw_fd(dup(pool.fd())?.into_raw_fd())? })
        } else {
            None
        };
        let feedback_event = dup(feedback_ring.event_fd())?;
        let media_event = if let Some(ring) = media_ring.as_ref() {
            Some(dup(ring.event_fd())?)
        } else {
            None
        };
        let socket = socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
            None,
        )?;
        let address = SocketAddrUnix::new(path)?;
        let mut connected = match rustix::net::connect(&socket, &address) {
            Ok(()) => true,
            Err(Errno::INPROGRESS) | Err(Errno::AGAIN) => false,
            Err(error) => return Err(error.into()),
        };
        while !connected {
            wait_fd(socket.as_fd(), PollFlags::OUT, deadline)?;
            match sockopt::socket_error(&socket)? {
                Ok(()) => connected = true,
                Err(Errno::INPROGRESS) | Err(Errno::AGAIN) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let mut hello = Hello::new(agent, color);
        if opts.capture {
            hello.reserved = HELLO_FLAG_CAPTURE;
        }
        if let (Some(media), Some(pool)) = (media_ring.as_ref(), slot_pool.as_ref()) {
            let fds = [
                cmd_ring.shm_fd(),
                cmd_ring.event_fd(),
                feedback_ring.shm_fd(),
                feedback_ring.event_fd(),
                pool.fd(),
                media.shm_fd(),
                media.event_fd(),
            ];
            send_hello(socket.as_fd(), &hello, &fds, deadline)?;
        } else {
            let fds = [
                cmd_ring.shm_fd(),
                cmd_ring.event_fd(),
                feedback_ring.shm_fd(),
                feedback_ring.event_fd(),
            ];
            send_hello(socket.as_fd(), &hello, &fds, deadline)?;
        }
        recv_hello_ack(socket.as_fd(), agent, deadline)?;
        drop(slot_pool);
        let capture_state = match (media_ring, pool_view) {
            (Some(media), Some(pool)) => Some(Capture {
                media: media.into_consumer(),
                pool,
            }),
            _ => None,
        };
        Ok(Self {
            agent,
            socket,
            feedback_event,
            media_event,
            cmd: cmd_ring.into_producer(),
            feedback: feedback_ring.into_consumer(),
            capture_state,
            ops: Vec::new(),
        })
    }

    pub fn agent(&self) -> AgentId {
        self.agent
    }

    pub fn socket_fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }

    pub fn feedback_event_fd(&self) -> BorrowedFd<'_> {
        self.feedback_event.as_fd()
    }

    pub fn media_event_fd(&self) -> Option<BorrowedFd<'_>> {
        self.media_event.as_ref().map(|fd| fd.as_fd())
    }

    pub fn submit(&mut self, batch: &Batch, window: u64, start: Point) -> Result<(), ClientError> {
        self.ops.clear();
        batch.encode_from(start, self.agent, window, &mut self.ops);
        push_all(&mut self.cmd, &self.ops)
    }

    pub fn submit_ops(&mut self, ops: &[InputOp]) -> Result<(), ClientError> {
        push_all(&mut self.cmd, ops)
    }

    pub fn request_capture(
        &mut self,
        window: u64,
        full: bool,
        thumbnail: bool,
    ) -> Result<(), ClientError> {
        let mut code = 0;
        if full {
            code |= capture::FULL;
        }
        if thumbnail {
            code |= capture::THUMBNAIL;
        }
        let operation = InputOp {
            kind: op::CAPTURE,
            agent: self.agent,
            flags: 0,
            window,
            timestamp_ns: lupa_core::clock::now_ns(),
            x: 0.0,
            y: 0.0,
            code,
            reserved: 0,
            payload: [0; 24],
        };
        push_all(&mut self.cmd, slice::from_ref(&operation))
    }

    pub fn capture(&mut self) -> Option<Capture> {
        self.capture_state.take()
    }

    pub fn feedback(&mut self) -> impl Iterator<Item = Feedback> + '_ {
        std::iter::from_fn(|| self.feedback.pop())
    }

    pub fn wait_feedback(&mut self, timeout: Duration) -> Result<Option<Feedback>, ClientError> {
        if let Some(record) = self.feedback.pop() {
            return Ok(Some(record));
        }
        let deadline = Instant::now() + timeout;
        loop {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Ok(None);
            };
            if remaining.is_zero() {
                return Ok(None);
            }
            if !self.feedback.wait(Some(remaining))? {
                return Ok(None);
            }
            if let Some(record) = self.feedback.pop() {
                return Ok(Some(record));
            }
        }
    }
}

fn push_all(cmd: &mut Producer<InputOp>, ops: &[InputOp]) -> Result<(), ClientError> {
    for operation in ops {
        if !cmd.push(*operation) {
            return Err(ClientError::RingFull);
        }
    }
    if !ops.is_empty() {
        cmd.notify();
    }
    Ok(())
}

fn send_hello(
    socket: BorrowedFd<'_>,
    hello: &Hello,
    fds: &[BorrowedFd<'_>],
    deadline: Instant,
) -> Result<(), ClientError> {
    let bytes = bytes_of(hello);
    let mut control_buf = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(7))];
    let mut control = SendAncillaryBuffer::new(&mut control_buf);
    if !control.push(SendAncillaryMessage::ScmRights(fds)) {
        return Err(ClientError::Io(io::Error::new(
            ErrorKind::InvalidInput,
            "send hello ancillary",
        )));
    }
    let mut sent = 0;
    while sent < bytes.len() {
        if sent > 0 {
            control.clear();
        }
        let iov = [IoSlice::new(&bytes[sent..])];
        match sendmsg(socket, &iov, &mut control, SendFlags::empty()) {
            Ok(0) => return Err(ClientError::Disconnected),
            Ok(count) => sent += count,
            Err(Errno::INTR) => {}
            Err(Errno::AGAIN) => wait_fd(socket, PollFlags::OUT, deadline)?,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn recv_hello_ack(
    socket: BorrowedFd<'_>,
    agent: AgentId,
    deadline: Instant,
) -> Result<(), ClientError> {
    let mut ack_bytes = [0u8; size_of::<HelloAck>()];
    let mut received = 0;
    while received < ack_bytes.len() {
        match recv(socket, &mut ack_bytes[received..], RecvFlags::empty()) {
            Ok((_, 0)) => return Err(ClientError::Disconnected),
            Ok((_, count)) => received += count,
            Err(Errno::INTR) => {}
            Err(Errno::AGAIN) => wait_fd(socket, PollFlags::IN, deadline)?,
            Err(error) => return Err(error.into()),
        }
    }
    let ack: HelloAck = unsafe { ptr::read_unaligned(ack_bytes.as_ptr().cast()) };
    if ack.magic != SOCK_MAGIC || ack.version != SOCK_VERSION || ack.agent != agent.0 {
        return Err(ClientError::InvalidAck);
    }
    if ack.ok != 1 {
        return Err(ClientError::Rejected(ack.ok));
    }
    Ok(())
}

pub fn resolve_socket_path() -> Result<PathBuf, ClientError> {
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    if let Some(signature) =
        env::var_os("HYPRLAND_INSTANCE_SIGNATURE").filter(|value| !value.is_empty())
    {
        let candidate = runtime.join("hypr").join(signature).join("lupa.sock");
        if candidate.exists() {
            return Ok(candidate);
        }
    }
    let hypr = runtime.join("hypr");
    let direct = hypr.join("lupa.sock");
    if direct.exists() {
        return Ok(direct);
    }
    if let Ok(entries) = fs::read_dir(&hypr) {
        for entry in entries.flatten() {
            let candidate = entry.path().join("lupa.sock");
            if candidate.exists() {
                return Ok(candidate);
            }
        }
    }
    Err(ClientError::SocketMissing)
}

fn wait_fd(fd: BorrowedFd<'_>, events: PollFlags, deadline: Instant) -> Result<(), ClientError> {
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(ClientError::Timeout);
        };
        let timeout = Timespec {
            tv_sec: remaining.as_secs() as i64,
            tv_nsec: remaining.subsec_nanos() as i64,
        };
        let mut fds = [PollFd::new(&fd, events)];
        match poll(&mut fds, Some(&timeout)) {
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
            Ok(0) => return Err(ClientError::Timeout),
            Ok(_) => {
                let revents = fds[0].revents();
                if revents.contains(events) {
                    return Ok(());
                }
                if revents.intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL) {
                    return Err(ClientError::Disconnected);
                }
            }
        }
    }
}

fn bytes_of<T>(value: &T) -> &[u8] {
    unsafe { slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;

    #[test]
    fn header_mirror_layout() {
        assert_eq!(size_of::<Hello>(), 12);
        assert_eq!(offset_of!(Hello, magic), 0);
        assert_eq!(offset_of!(Hello, version), 4);
        assert_eq!(offset_of!(Hello, agent), 6);
        assert_eq!(offset_of!(Hello, color), 8);
        assert_eq!(offset_of!(Hello, reserved), 10);
        assert_eq!(size_of::<HelloAck>(), 12);
        assert_eq!(offset_of!(HelloAck, magic), 0);
        assert_eq!(offset_of!(HelloAck, version), 4);
        assert_eq!(offset_of!(HelloAck, agent), 6);
        assert_eq!(offset_of!(HelloAck, ok), 8);
        assert_eq!(size_of::<Feedback>(), 64);
        assert_eq!(offset_of!(Feedback, kind), 0);
        assert_eq!(offset_of!(Feedback, agent), 4);
        assert_eq!(offset_of!(Feedback, flags), 6);
        assert_eq!(offset_of!(Feedback, window), 8);
        assert_eq!(offset_of!(Feedback, timestamp_ns), 16);
        assert_eq!(offset_of!(Feedback, op_timestamp_ns), 24);
        assert_eq!(offset_of!(Feedback, x), 32);
        assert_eq!(offset_of!(Feedback, y), 36);
        assert_eq!(offset_of!(Feedback, code), 40);
        assert_eq!(offset_of!(Feedback, reserved), 44);
        assert_eq!(offset_of!(Feedback, payload), 48);
    }

    #[test]
    fn hello_fields() {
        let hello = Hello::new(AgentId(9), 0xabcd);
        assert_eq!(hello.magic, SOCK_MAGIC);
        assert_eq!(hello.version, SOCK_VERSION);
        assert_eq!(hello.agent, 9);
        assert_eq!(hello.color, 0xabcd);
        assert_eq!(hello.reserved, 0);
    }

    #[test]
    fn client_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<PluginClient>();
        assert_send::<Capture>();
    }

    #[test]
    fn capture_constants_and_meta_decode() {
        assert_eq!(HELLO_FLAG_CAPTURE, 1);
        assert_eq!(fb::CAPTURE_META, 11);
        assert_eq!(op::CAPTURE, 10);
        assert_eq!(capture::FULL, 1);
        assert_eq!(capture::THUMBNAIL, 2);
        let mut payload = [0u8; 16];
        payload[0..4].copy_from_slice(&640u32.to_ne_bytes());
        payload[4..8].copy_from_slice(&360u32.to_ne_bytes());
        payload[8..12].copy_from_slice(&5u32.to_ne_bytes());
        payload[12..16].copy_from_slice(&3u32.to_ne_bytes());
        let feedback = Feedback {
            kind: fb::CAPTURE_META,
            agent: 2,
            flags: 0,
            window: 0xabc,
            timestamp_ns: 1,
            op_timestamp_ns: 0,
            x: 0.5,
            y: 128.0,
            code: 9,
            reserved: 0,
            payload,
        };
        assert_eq!(
            feedback.capture_meta(),
            Some(CaptureMeta {
                window: 0xabc,
                stream_id: 9,
                scale: 0.5,
                tile_size: 128,
                cap_w: 640,
                cap_h: 360,
                cols: 5,
                rows: 3,
            })
        );
        assert_eq!(
            Feedback {
                kind: fb::ACK,
                ..feedback
            }
            .capture_meta(),
            None
        );
    }
}
