use crate::net::Inbox;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, os::unix::fs::PermissionsExt, path::Path, process::Stdio, sync::{Arc, Mutex, MutexGuard}, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, sync::mpsc::{UnboundedSender, unbounded_channel}, time::timeout};

const MOST: usize = 16;
const FRAME: usize = 16 << 20;
const BYE: Duration = Duration::from_secs(2);
const ORDERS: [&str; 10] = ["mouse", "copy", "text", "press", "as", "mods", "paste", "scroll", "size", "done"];
const SCOPE: [&str; 5] = ["--user", "--scope", "--collect", "--quiet", "--"];

fn runnable(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&path).any(|dir| std::fs::metadata(dir.join(name)).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

fn scoped_command(program: &Path, size: &Value, systemd: bool) -> Command {
    let args = ["shell".to_string(), json!({"size": size}).to_string()];
    if systemd {
        let mut cmd = Command::new("systemd-run");
        cmd.args(SCOPE).arg(program).args(&args);
        return cmd;
    }
    let mut cmd = Command::new(program);
    cmd.args(&args);
    cmd
}

fn has_systemd() -> bool {
    let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") else { return false };
    runnable("systemd-run") && Path::new(&runtime).join("systemd/private").exists()
}

struct Shell { tell: UnboundedSender<Value>, seat: u64, viewer: Option<UnboundedSender<Value>>, by: String }

#[derive(Default)]
struct All { shells: BTreeMap<u64, Shell>, last: u64, seats: u64 }

#[derive(Clone, Default)]
pub struct Shells(Arc<Mutex<All>>);

pub struct Seat { shells: Shells, pub id: u64, seat: u64 }

impl Drop for Seat {
    fn drop(&mut self) {
        if let Some(s) = self.shells.all().shells.get_mut(&self.id).filter(|s| s.seat == self.seat) { s.viewer = None; let _ = s.tell.send(json!({"watch": false})); }
    }
}

impl Seat {
    pub fn tell(&self, v: &Value) {
        let known: serde_json::Map<_, _> = v.as_object().into_iter().flatten().filter(|(k, _)| ORDERS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        if known.is_empty() { return }
        if let Some(s) = self.shells.all().shells.get(&self.id).filter(|s| s.seat == self.seat) { let _ = s.tell.send(known.into()); }
    }
}

impl Shells {
    fn all(&self) -> MutexGuard<'_, All> { self.0.lock().unwrap_or_else(|e| e.into_inner()) }

    pub fn tabs(&self) -> Vec<u64> { self.all().shells.keys().copied().collect() }

    pub fn end(&self, id: u64) { self.all().shells.remove(&id); }

    pub fn keep(&self, may: impl Fn(&str) -> bool) { self.all().shells.retain(|_, s| s.by.is_empty() || may(&s.by)) }

    pub fn open(&self, id: u64, size: &Value, viewer: UnboundedSender<Value>) -> Result<Seat> {
        let mut all = self.all();
        all.seats += 1;
        let seat = all.seats;
        let s = all.shells.get_mut(&id).context("this terminal is gone")?;
        if let Some(old) = s.viewer.replace(viewer) { let _ = old.send(json!({"term": {"taken": id}})); }
        s.seat = seat;
        for v in [json!({"size": size}), json!({"watch": true})] { let _ = s.tell.send(v); }
        Ok(Seat { shells: self.clone(), id, seat })
    }

    pub fn start(&self, program: &Path, size: &Value, viewer: UnboundedSender<Value>, by: &str) -> Result<Seat> {
        ensure!(self.all().shells.len() < MOST, "too many terminals are open");
        let mut child = scoped_command(program, size, has_systemd()).stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn().context("a terminal can't be opened here")?;
        let (mut to, out) = (child.stdin.take().context("no stdin")?, child.stdout.take().context("no stdout")?);
        let (tell, mut told) = unbounded_channel::<Value>();
        let (id, seat) = {
            let mut all = self.all();
            (all.last, all.seats) = (all.last + 1, all.seats + 1);
            let (id, seat) = (all.last, all.seats);
            all.shells.insert(id, Shell { tell, seat, viewer: Some(viewer), by: by.into() });
            (id, seat)
        };
        tokio::spawn(async move {
            while let Some(v) = told.recv().await { if to.write_all(format!("{v}\n").as_bytes()).await.is_err() { break } }
            drop(to);
            if timeout(BYE, child.wait()).await.is_err() { let _ = child.kill().await; }
        });
        let shells = self.clone();
        tokio::spawn(async move {
            let mut out = Inbox::new(out, FRAME);
            while let Ok(Some(v)) = out.next().await {
                if v["ended"] == true { break }
                let Some(what) = ["frame", "copied"].into_iter().find(|k| v.get(*k).is_some()) else { continue };
                if let Some(to) = shells.all().shells.get(&id).and_then(|s| s.viewer.as_ref()) { let _ = to.send(json!({"term": {"id": id, what: v[what]}})); }
            }
            let gone = shells.all().shells.remove(&id);
            if let Some(to) = gone.and_then(|s| s.viewer) { let _ = to.send(json!({"term": {"tabs": shells.tabs(), "ended": id}})); }
        });
        Ok(Seat { shells: self.clone(), id, seat })
    }
}
