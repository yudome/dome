use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::io::{Errno, read, write};
use rustix::net::{
    AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with, sockopt,
};
use rustix::time::Timespec;

pub fn timespec(duration: Duration) -> Timespec {
    Timespec {
        tv_sec: duration.as_secs() as i64,
        tv_nsec: duration.subsec_nanos() as i64,
    }
}

pub fn poll_timeout(fds: &mut [PollFd<'_>], timeout: Duration) -> io::Result<usize> {
    let ts = timespec(timeout);
    loop {
        match poll(fds, Some(&ts)) {
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
            Ok(ready) => return Ok(ready),
        }
    }
}

pub fn wait_fd(fd: BorrowedFd<'_>, events: PollFlags, deadline: Instant) -> Result<(), String> {
    loop {
        let now = Instant::now();
        let Some(remaining) = deadline.checked_duration_since(now) else {
            return Err("timeout".to_owned());
        };
        let mut fds = [PollFd::new(&fd, events)];
        match poll(&mut fds, Some(&timespec(remaining))) {
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error.to_string()),
            Ok(0) => return Err("timeout".to_owned()),
            Ok(_) => {
                let revents = fds[0].revents();
                if revents.intersects(events) {
                    return Ok(());
                }
                if revents.intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL) {
                    return Err("disconnected".to_owned());
                }
            }
        }
    }
}

pub fn drain_eventfd(fd: BorrowedFd<'_>) {
    let mut buf = [0u8; 8];
    loop {
        match read(fd, &mut buf) {
            Err(Errno::INTR) => continue,
            Ok(_) => continue,
            Err(_) => break,
        }
    }
}

pub fn connect_unix(path: &Path, timeout: Duration) -> io::Result<OwnedFd> {
    let deadline = Instant::now() + timeout;
    let fd = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        None,
    )
    .map_err(io::Error::from)?;
    let address = SocketAddrUnix::new(path).map_err(io::Error::from)?;
    match connect(&fd, &address) {
        Ok(()) => {}
        Err(Errno::INPROGRESS) | Err(Errno::AGAIN) => {
            wait_fd(fd.as_fd(), PollFlags::OUT, deadline)
                .map_err(|message| io::Error::new(io::ErrorKind::TimedOut, message))?;
            match sockopt::socket_error(&fd) {
                Ok(Ok(())) => {}
                Ok(Err(Errno::INPROGRESS)) | Ok(Err(Errno::AGAIN)) => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "connect in progress",
                    ));
                }
                Ok(Err(error)) => return Err(error.into()),
                Err(error) => return Err(error.into()),
            }
        }
        Err(error) => return Err(error.into()),
    }
    Ok(fd)
}

#[derive(Clone)]
pub struct Shutdown {
    inner: Arc<ShutdownInner>,
}

struct ShutdownInner {
    flag: AtomicBool,
    fd: OwnedFd,
}

impl Shutdown {
    pub fn new() -> io::Result<Self> {
        let fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        Ok(Self {
            inner: Arc::new(ShutdownInner {
                flag: AtomicBool::new(false),
                fd,
            }),
        })
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.inner.fd.as_fd()
    }

    pub fn is_set(&self) -> bool {
        self.inner.flag.load(Ordering::Acquire)
    }

    pub fn trigger(&self) {
        if !self.inner.flag.swap(true, Ordering::AcqRel) {
            let _ = write(&self.inner.fd, &1u64.to_ne_bytes());
        }
    }
}

pub struct Mailbox<T> {
    queue: Mutex<VecDeque<T>>,
    wake: OwnedFd,
}

impl<T> Mailbox<T> {
    pub fn new() -> io::Result<Self> {
        let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        Ok(Self {
            queue: Mutex::new(VecDeque::new()),
            wake,
        })
    }

    pub fn send(&self, item: T) {
        self.queue.lock().unwrap().push_back(item);
        let _ = write(&self.wake, &1u64.to_ne_bytes());
    }

    pub fn take_all(&self) -> Vec<T> {
        self.queue.lock().unwrap().drain(..).collect()
    }

    pub fn wake_fd(&self) -> BorrowedFd<'_> {
        self.wake.as_fd()
    }

    pub fn clear_wake(&self) {
        drain_eventfd(self.wake.as_fd());
    }
}

pub fn truncate_bytes(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}
