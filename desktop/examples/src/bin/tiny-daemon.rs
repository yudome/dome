use source::{Value, json};
use std::{io::{BufRead, BufReader, Write}, os::unix::net::{UnixListener, UnixStream}, path::PathBuf, sync::{Arc, Mutex}, thread, time::Duration};

struct Hub { rev: u64, ticks: u64, volume: f64, muted: bool, clients: Vec<UnixStream> }

impl Hub {
    fn part(&self, name: &str) -> Value {
        if name == "clock" { json!({ "time": "Daemon", "ticks": self.ticks }) } else { json!({ "volume": self.volume, "muted": self.muted }) }
    }
    fn full(&self) -> Value { json!({ "rev": self.rev, "clock": self.part("clock"), "audio": self.part("audio") }) }
    fn tell(&mut self, name: &str) {
        let line = json!({ "t": "delta", "base": self.rev, "rev": self.rev + 1, name: self.part(name) });
        self.rev += 1;
        self.clients.retain_mut(|c| writeln!(c, "{line}").is_ok());
    }
}

fn serve(hub: &Mutex<Hub>, stream: UnixStream) {
    let mut out = stream.try_clone().unwrap();
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let Ok(message) = line.parse::<Value>() else { continue };
        let mut h = hub.lock().unwrap();
        if message["sync"] == true && writeln!(out, "{}", h.full()).is_ok() { h.clients.push(out.try_clone().unwrap()) }
        let audio = &message["cmd"]["audio"];
        if let Some(by) = audio["step"].as_f64() { h.volume = (h.volume + by).min(1.0); h.tell("audio") }
        if audio["mute"] == true { h.muted = !h.muted; h.tell("audio") }
    }
}

fn main() {
    let path = std::env::args_os().nth(1).map_or_else(|| PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap()).join("tiny.sock"), PathBuf::from);
    let _ = std::fs::remove_file(&path);
    let door = UnixListener::bind(&path).unwrap();
    let hub = Arc::new(Mutex::new(Hub { rev: 1, ticks: 0, volume: 0.2, muted: false, clients: vec![] }));
    let beat = hub.clone();
    thread::spawn(move || loop { thread::sleep(Duration::from_secs(1)); let mut h = beat.lock().unwrap(); h.ticks += 1; h.tell("clock") });
    for stream in door.incoming().flatten() { let hub = hub.clone(); thread::spawn(move || serve(&hub, stream)); }
}
