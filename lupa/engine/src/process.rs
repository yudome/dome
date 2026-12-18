use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command as ProcessCommand, Stdio};
use std::time::Duration;

use lupa_eyes::Ep;
use rustix::event::{PollFd, PollFlags};

use crate::placement::{GpuProbe, NvidiaProbe, PlacementOverrides};
use crate::protocol::{
    Command, Control, HAND_FDS, PROTO_VERSION, Placement, Residency, Response, VramStatus,
    encode_line,
};
use crate::server::{EngineConfig, poll_retry};
use crate::{Error, Result};

pub fn worker_exe() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("LUPA_ENGINE_WORKER") {
        return Ok(PathBuf::from(path));
    }
    let current = std::env::current_exe()?;
    let sibling = current.with_file_name("lupa-engine-worker");
    if sibling.exists() {
        Ok(sibling)
    } else {
        Err(Error::new(format!(
            "missing worker binary {}",
            sibling.display()
        )))
    }
}

fn setup_signals() -> io::Result<OwnedFd> {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        if libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = libc::signalfd(-1, &set, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedFd::from_raw_fd(fd))
    }
}

struct Worker {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Worker {
    fn spawn(
        fds: &[OwnedFd],
        idle_timeout: Duration,
        budget_mb: u64,
        overrides: &PlacementOverrides,
    ) -> Result<Self> {
        let exe = worker_exe()?;
        let raw: Vec<RawFd> = fds.iter().map(|fd| fd.as_raw_fd()).collect();
        let mut command = ProcessCommand::new(exe);
        command
            .arg("--worker")
            .arg(idle_timeout.as_millis().to_string());
        for fd in &raw {
            command.arg(fd.to_string());
        }
        command.env("LUPA_VRAM_BUDGET_MB", budget_mb.to_string());
        for (model, placement) in overrides {
            let value = match placement {
                Placement::Gpu => "gpu".to_string(),
                Placement::Partial(layers) => format!("partial:{layers}"),
                _ => "cpu".to_string(),
            };
            command.env(
                format!("LUPA_PLACEMENT_{}", model.name().to_ascii_uppercase()),
                value,
            );
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        let child_fds = raw.clone();
        unsafe {
            command.pre_exec(move || {
                for fd in &child_fds {
                    libc::fcntl(*fd, libc::F_SETFD, 0);
                }
                Ok(())
            });
        }
        let mut child = command.spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::new("worker stdin unavailable"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::new("worker stdout unavailable"))?;
        Ok(Self {
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
        })
    }

    fn stdout_fd(&self) -> BorrowedFd<'_> {
        self.stdout.get_ref().as_fd()
    }

    fn send(&mut self, command: &Command) -> Result<Response> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| Error::new("worker stdin closed"))?;
        let bytes = encode_line(command)?;
        stdin.write_all(&bytes)?;
        stdin.flush()?;
        let mut line = Vec::new();
        let n = self.stdout.read_until(b'\n', &mut line)?;
        if n == 0 {
            return Err(Error::new("worker exited"));
        }
        let response: Response = serde_json::from_slice(&line)?;
        Ok(response)
    }

    fn exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    fn stop(&mut self) {
        self.stdin.take();
        let _ = self.child.wait();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.stdin.is_some() {
            self.stop();
        }
    }
}

pub struct ProcessServer {
    config: EngineConfig,
    listener: UnixListener,
    signals: OwnedFd,
    socket: PathBuf,
}

impl ProcessServer {
    pub fn bind(config: EngineConfig) -> Result<Self> {
        let socket = config.socket.clone();
        if socket.exists() {
            if UnixStream::connect(&socket).is_ok() {
                return Err(Error::new("lupa-engine is already listening"));
            }
            let _ = std::fs::remove_file(&socket);
        }
        if let Some(parent) = socket.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let listener = UnixListener::bind(&socket)?;
        listener.set_nonblocking(true)?;
        let signals = setup_signals()?;
        Ok(Self {
            config,
            listener,
            signals,
            socket,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket
    }

    pub fn run(self) -> Result<()> {
        loop {
            let mut fds = [
                PollFd::new(&self.listener, PollFlags::IN),
                PollFd::new(&self.signals, PollFlags::IN),
            ];
            poll_retry(&mut fds, None)?;
            if !fds[1].revents().is_empty() {
                break;
            }
            if fds[0].revents().is_empty() {
                continue;
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false)?;
                    if let Err(error) = self.handle_client(stream) {
                        eprintln!("lupa-engine client: {error}");
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error.into()),
            }
        }
        let _ = std::fs::remove_file(&self.socket);
        Ok(())
    }

    fn handle_client(&self, stream: UnixStream) -> Result<()> {
        let (hello, fds, leftover) = crate::protocol::recv_hello(&stream)?;
        if !matches!(hello, Command::Hello { proto } if proto == PROTO_VERSION) {
            return Err(Error::new("bad handshake"));
        }
        if fds.len() != HAND_FDS {
            return Err(Error::new(format!(
                "expected {HAND_FDS} fds, got {}",
                fds.len()
            )));
        }
        let mut control = Control::new(stream, &leftover);
        let mut hello_reply = Response::ok();
        hello_reply.proto = Some(PROTO_VERSION);
        control.write_line(&hello_reply)?;
        let mut worker: Option<Worker> = None;
        loop {
            while let Some(line) = control.take_line() {
                let response = match serde_json::from_slice::<Command>(&line) {
                    Ok(command) => self.dispatch(&mut worker, command, &fds),
                    Err(error) => Response::error(format!("bad command: {error}")),
                };
                control.write_line(&response)?;
            }
            let (client_ready, signal_ready, worker_ready) = {
                let worker_fd = worker.as_ref().map(Worker::stdout_fd);
                let mut pollfds = Vec::with_capacity(3);
                pollfds.push(PollFd::new(control.stream(), PollFlags::IN));
                pollfds.push(PollFd::new(&self.signals, PollFlags::IN));
                if let Some(ref fd) = worker_fd {
                    pollfds.push(PollFd::new(fd, PollFlags::IN));
                }
                poll_retry(&mut pollfds, None)?;
                (
                    !pollfds[0].revents().is_empty(),
                    !pollfds[1].revents().is_empty(),
                    pollfds.get(2).is_some_and(|fd| !fd.revents().is_empty()),
                )
            };
            if signal_ready {
                break;
            }
            if worker_ready
                && let Some(w) = worker.as_mut()
                && w.exited()
                && let Some(mut finished) = worker.take()
            {
                finished.stop();
            }
            if client_ready && !control.read_more()? {
                break;
            }
        }
        if let Some(mut worker) = worker.take() {
            worker.stop();
        }
        Ok(())
    }

    fn dispatch(&self, worker: &mut Option<Worker>, command: Command, fds: &[OwnedFd]) -> Response {
        if let Some(w) = worker.as_mut()
            && w.exited()
            && let Some(mut finished) = worker.take()
        {
            finished.stop();
        }
        match command {
            Command::Hello { .. } => Response::error("already greeted"),
            Command::Status => {
                if worker.is_some() {
                    self.forward_response(worker, fds, Command::Status)
                } else {
                    let mut response = Response::ok()
                        .with_residency(Residency::default())
                        .with_vram(self.idle_vram());
                    response.listening = Some(false);
                    response
                }
            }
            Command::Unload => {
                let response = if worker.is_some() {
                    self.forward_response(worker, fds, Command::Unload)
                } else {
                    Response::ok()
                        .with_residency(Residency::default())
                        .with_vram(self.idle_vram())
                };
                if let Some(mut worker) = worker.take() {
                    worker.stop();
                }
                response
            }
            Command::Warm { ears, eyes, omni } => {
                if ears || eyes || omni || worker.is_some() {
                    self.forward_response(worker, fds, Command::Warm { ears, eyes, omni })
                } else {
                    Response::ok()
                        .with_residency(Residency::default())
                        .with_vram(self.idle_vram())
                }
            }
            Command::OmniCancel => {
                if worker.is_some() {
                    self.forward_response(worker, fds, Command::OmniCancel)
                } else {
                    Response::ok()
                }
            }
            Command::Listen { mode, down } => {
                let known = matches!(mode.as_str(), "on" | "off" | "toggle" | "ptt");
                if !known {
                    return Response::error(format!("unknown listen mode {mode}"));
                }
                let static_ok = mode == "off" || (mode == "ptt" && !down);
                if worker.is_some() {
                    self.forward_response(worker, fds, Command::Listen { mode, down })
                } else if static_ok {
                    Response::ok()
                } else {
                    self.forward_response(worker, fds, Command::Listen { mode, down })
                }
            }
            Command::Ocr { window, rects } => {
                if worker.is_some() {
                    self.forward_response(worker, fds, Command::Ocr { window, rects })
                } else {
                    Response::error("eyes is not loaded")
                }
            }
            Command::Embed {
                window,
                rects,
                texts,
            } => {
                if worker.is_some() {
                    self.forward_response(
                        worker,
                        fds,
                        Command::Embed {
                            window,
                            rects,
                            texts,
                        },
                    )
                } else {
                    Response::error("eyes is not loaded")
                }
            }
            Command::OmniText { t_ns, text } => {
                if worker.is_some() {
                    self.forward_response(worker, fds, Command::OmniText { t_ns, text })
                } else {
                    Response::error("omni is not loaded")
                }
            }
            Command::OmniAsk {
                id,
                question,
                grammar,
                lora_scale,
                grounding,
            } => {
                if worker.is_some() {
                    self.forward_response(
                        worker,
                        fds,
                        Command::OmniAsk {
                            id,
                            question,
                            grammar,
                            lora_scale,
                            grounding,
                        },
                    )
                } else {
                    Response::error("omni is not loaded")
                }
            }
            Command::OmniDecode { reason } => {
                if worker.is_some() {
                    self.forward_response(worker, fds, Command::OmniDecode { reason })
                } else {
                    Response::error("omni is not loaded")
                }
            }
        }
    }

    fn forward_response(
        &self,
        worker: &mut Option<Worker>,
        fds: &[OwnedFd],
        command: Command,
    ) -> Response {
        match self.forward(worker, fds, &command) {
            Ok(response) => response,
            Err(error) => Response::error(error.to_string()),
        }
    }

    fn forward(
        &self,
        worker: &mut Option<Worker>,
        fds: &[OwnedFd],
        command: &Command,
    ) -> Result<Response> {
        let mut last = None;
        for _ in 0..2 {
            self.ensure_worker(worker, fds)?;
            match worker.as_mut().unwrap().send(command) {
                Ok(response) => return Ok(response),
                Err(error) => {
                    last = Some(error);
                    if let Some(mut worker) = worker.take() {
                        worker.stop();
                    }
                }
            }
        }
        Err(last.unwrap_or_else(|| Error::new("worker failed")))
    }

    fn ensure_worker(&self, worker: &mut Option<Worker>, fds: &[OwnedFd]) -> Result<()> {
        if let Some(existing) = worker.as_mut()
            && !existing.exited()
        {
            return Ok(());
        }
        if let Some(mut finished) = worker.take() {
            finished.stop();
        }
        let next = Worker::spawn(
            fds,
            self.config.idle_timeout,
            self.config.vram_budget_mb,
            &self.config.placement_overrides,
        )?;
        *worker = Some(next);
        Ok(())
    }

    fn idle_vram(&self) -> VramStatus {
        let budget_mb = self.config.vram_budget_mb;
        let device_free_mb = if self.config.ep == Ep::Cpu {
            None
        } else {
            match &self.config.gpu_probe {
                Some(probe) => probe.free_mb(),
                None => NvidiaProbe.free_mb(),
            }
        };
        let available_mb = device_free_mb.map_or(0, |free| free.min(budget_mb));
        VramStatus {
            budget_mb,
            used_mb: 0,
            free_mb: budget_mb,
            available_mb,
            device_free_mb,
        }
    }
}
