use std::io::{self, BufReader};
use std::net::Shutdown;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::io::{Errno, write};

use crate::{Control, serve_io};

#[derive(Clone)]
pub struct ShutdownHandle {
    inner: Arc<ShutdownInner>,
}

struct ShutdownInner {
    flag: AtomicBool,
    fd: OwnedFd,
}

impl ShutdownHandle {
    pub fn new() -> io::Result<Self> {
        let fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        Ok(Self {
            inner: Arc::new(ShutdownInner { flag: AtomicBool::new(false), fd }),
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

struct Active {
    state: Mutex<ActiveState>,
    done: Condvar,
}

#[derive(Default)]
struct ActiveState {
    next_id: u64,
    connections: Vec<(u64, UnixStream)>,
}

impl Active {
    fn insert(&self, stream: UnixStream) -> u64 {
        let mut state = self.state.lock().unwrap();
        state.next_id += 1;
        let id = state.next_id;
        state.connections.push((id, stream));
        id
    }

    fn remove(&self, id: u64) {
        let mut state = self.state.lock().unwrap();
        state.connections.retain(|(conn_id, _)| *conn_id != id);
        drop(state);
        self.done.notify_all();
    }

    fn close_all(&self) {
        let mut state = self.state.lock().unwrap();
        for (_, stream) in &state.connections {
            let _ = stream.shutdown(Shutdown::Both);
        }
        while !state.connections.is_empty() {
            state = self.done.wait(state).unwrap();
        }
    }
}

struct ConnGuard {
    active: Arc<Active>,
    id: u64,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.active.remove(self.id);
    }
}

pub struct UnixServer {
    listener: UnixListener,
    path: PathBuf,
}

impl UnixServer {
    pub fn bind(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let listener = UnixListener::bind(path)?;
        Ok(Self { listener, path: path.to_owned() })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn accept(&self) -> io::Result<UnixStream> {
        self.listener.accept().map(|(stream, _)| stream)
    }

    pub fn serve<C: Control + 'static>(self, control: Arc<C>) -> io::Result<()> {
        for stream in self.listener.incoming() {
            match stream {
                Ok(stream) => {
                    let control = Arc::clone(&control);
                    thread::spawn(move || {
                        let _ = serve_connection(&*control, stream);
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    pub fn serve_until<C: Control + 'static>(
        self,
        control: Arc<C>,
        shutdown: BorrowedFd<'_>,
    ) -> io::Result<()> {
        self.listener.set_nonblocking(true)?;
        let active = Arc::new(Active {
            state: Mutex::new(ActiveState::default()),
            done: Condvar::new(),
        });
        let mut outcome = Ok(());
        loop {
            let mut fds = [
                PollFd::new(&self.listener, PollFlags::IN),
                PollFd::new(&shutdown, PollFlags::IN),
            ];
            match poll(&mut fds, None) {
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(error) => {
                    outcome = Err(error.into());
                    break;
                }
            }
            if fds[1]
                .revents()
                .intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL)
            {
                break;
            }
            if fds[0].revents().intersects(PollFlags::IN) {
                loop {
                    match self.listener.accept() {
                        Ok((stream, _)) => {
                            let tracked = match stream.try_clone() {
                                Ok(tracked) => tracked,
                                Err(error) => {
                                    outcome = Err(error);
                                    break;
                                }
                            };
                            let id = active.insert(tracked);
                            let conn_active = Arc::clone(&active);
                            let conn_control = Arc::clone(&control);
                            let spawned = thread::Builder::new()
                                .name("lupa-mcp-conn".to_owned())
                                .spawn(move || {
                                    let _guard = ConnGuard { active: conn_active, id };
                                    let _ = serve_connection(&*conn_control, stream);
                                });
                            if let Err(error) = spawned {
                                active.remove(id);
                                outcome = Err(error);
                                break;
                            }
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        Err(error) => {
                            outcome = Err(error);
                            break;
                        }
                    }
                }
                if outcome.is_err() {
                    break;
                }
            } else if fds[0]
                .revents()
                .intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL)
            {
                outcome = Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "mcp listener closed",
                ));
                break;
            }
        }
        active.close_all();
        outcome
    }
}

impl Drop for UnixServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn serve_connection<C: Control>(control: &C, stream: UnixStream) -> io::Result<()> {
    let reader = BufReader::new(stream.try_clone()?);
    let mut writer = stream;
    serve_io(control, reader, &mut writer)
}
