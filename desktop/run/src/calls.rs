use kit::{Calls, Remote};
use std::{fs, io::{BufRead, BufReader, Write}, os::unix::net::{UnixListener, UnixStream}, path::PathBuf, sync::mpsc::channel, thread, time::Duration};

const WAIT: Duration = Duration::from_secs(2);

fn path(shell: &str) -> Result<PathBuf, String> { Ok(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?).join(format!("{shell}.sock"))) }

fn answer<S: 'static>(socket: UnixStream, calls: &Calls<S>, remote: &Remote<S>) -> std::io::Result<()> {
    socket.set_read_timeout(Some(WAIT))?;
    let mut name = String::new();
    BufReader::new(&socket).read_line(&mut name)?;
    let (tell, news) = channel();
    let (calls, name) = (calls.clone(), name.trim().to_string());
    remote.change(move |s, act| { let _ = tell.send(calls.run(&name, s, act)); });
    let said = news.recv_timeout(WAIT).unwrap_or_else(|_| Err("the shell did not answer".into()));
    writeln!(&socket, "{}", said.err().unwrap_or_default())
}

pub fn serve<S: 'static>(shell: &str, calls: Calls<S>, remote: Remote<S>) -> Result<(), String> {
    let at = path(shell)?;
    let why = |e: std::io::Error| format!("{}: {e}", at.display());
    if UnixStream::connect(&at).is_ok() { return Err(format!("{shell} is already running")) }
    match fs::remove_file(&at) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(why(e)), _ => {} }
    let door = UnixListener::bind(&at).map_err(why)?;
    thread::spawn(move || for socket in door.incoming().flatten() { if let Err(e) = answer(socket, &calls, &remote) { eprintln!("a call failed: {e}") } });
    Ok(())
}

pub fn ask(shell: &str, name: &str) -> Result<(), String> {
    let mut socket = UnixStream::connect(path(shell)?).map_err(|_| format!("{shell} is not running"))?;
    let io = |e: std::io::Error| e.to_string();
    socket.set_read_timeout(Some(WAIT * 2)).map_err(io)?;
    writeln!(socket, "{name}").map_err(io)?;
    let mut said = String::new();
    BufReader::new(socket).read_line(&mut said).map_err(io)?;
    if !said.ends_with('\n') { return Err(format!("{shell} did not answer")) }
    match said.trim() { "" => Ok(()), why => Err(why.into()) }
}
