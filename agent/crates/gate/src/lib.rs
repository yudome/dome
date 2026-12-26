pub mod away;
pub mod keys;
pub mod mic;

use anyhow::{Context, Result, ensure};
use keys::{Device, Keys};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader}, net::{TcpListener, TcpStream, UnixStream, unix::{OwnedReadHalf, OwnedWriteHalf}}, sync::{Semaphore, mpsc::{UnboundedSender, unbounded_channel}}, task::JoinSet, time::{Instant, interval, sleep_until, timeout}};
use yudae_client::Client;

pub const PORT: u16 = 4719;
const HELLO: usize = 4 << 10;
const LINE: usize = 256 << 10;
const EVENT: usize = 16 << 20;
const STRANGERS: usize = 16;
const CALLS: usize = 8;
const WAIT: Duration = Duration::from_secs(10);
const SILENT: Duration = Duration::from_secs(90);

pub struct Gate { pub keys: Keys, pub agent: PathBuf, pub daemon: Client, pub name: String }

struct Inbox<R> { r: BufReader<R>, buf: Vec<u8>, max: usize }

impl<R: AsyncRead + Unpin> Inbox<R> {
    fn new(r: R, max: usize) -> Self { Inbox { r: BufReader::new(r), buf: vec![], max } }
    async fn next(&mut self) -> Result<Option<Value>> {
        let room = (self.max - self.buf.len()) as u64;
        (&mut self.r).take(room).read_until(b'\n', &mut self.buf).await?;
        if self.buf.last() != Some(&b'\n') {
            ensure!(self.buf.len() < self.max, "the message is too long");
            return Ok(None);
        }
        let v = serde_json::from_slice(&self.buf);
        self.buf.clear();
        Ok(Some(v.context("the message is not JSON")?))
    }
}

type Lupa = (Inbox<OwnedReadHalf>, OwnedWriteHalf);

fn trouble(e: &anyhow::Error) -> Value { json!({"agent": {"ev": "error", "text": e.to_string()}}) }

async fn put(w: &mut (impl AsyncWrite + Unpin), v: &Value) -> Result<()> {
    Ok(timeout(WAIT, w.write_all(format!("{v}\n").as_bytes())).await.context("the other side does not read")??)
}

fn order(v: &Value) -> Option<Value> {
    if let Some(a) = v.get("ask") {
        let text = a["text"].as_str().map(str::trim).filter(|t| !t.is_empty())?;
        let from = if a["from"] == "voice" { "voice" } else { "shell" };
        return Some(json!({"ask": {"text": text, "from": from, "local": a["local"] == true}}));
    }
    if let Some(c) = v.get("confirm") {
        return Some(json!({"confirm": {"id": c["id"].as_u64()?, "yes": c["yes"].as_bool()?, "text": c["text"].as_str().unwrap_or("")}}));
    }
    if let Some(m) = v.get("load") { return (m.is_null() || m.is_string()).then(|| json!({"load": m})) }
    if let Some(m) = v.get("model") { return Some(json!({"model": m.as_str()?})) }
    if let Some(k) = v.get("key") { return (k["key"].is_null() || k["key"].is_string()).then_some(json!({"key": {"id": k["id"].as_str()?, "key": k["key"]}})) }
    if let Some(s) = v.get("resume") { return Some(json!({"resume": s.as_str()?})) }
    ["stop", "new", "logins", "chats"].into_iter().find(|k| v[*k] == true).map(|k| json!({k: true}))
}

fn call(c: &Value) -> Option<(&'static str, &'static str, Value)> {
    let a = &c["args"];
    match c["name"].as_str()? {
        "shelf" => {
            let tab = a["tab"].as_str().filter(|t| ["memory", "history", "jobs"].contains(t))?;
            Some(("lupa", "shelf", match a["query"].as_str() { Some(q) => json!({"tab": tab, "query": q}), None => json!({"tab": tab}) }))
        }
        "jobDrop" => Some(("lupa", "jobDrop", json!({"id": a["id"].as_i64()?}))),
        "usage" => Some(("lupa", "usage", json!({"days": a["days"].as_i64()?}))),
        "plan" => a["do"].as_str().filter(|d| ["in", "out"].contains(d)).map(|d| ("lupa", "plan", json!({"do": d}))),
        "pin" => Some(("memory", "pin", json!({"id": a["id"].as_u64()?, "pinned": a["pinned"].as_bool()?}))),
        "correct" => Some(("memory", "correct", json!({"id": a["id"].as_u64()?, "text": a["text"].as_str().filter(|t| !t.trim().is_empty())?}))),
        "forget" => Some(("memory", "forget", json!({"ids": [a["id"].as_u64()?]}))),
        _ => None,
    }
}

impl Gate {
    async fn greet(&self, v: Value) -> Result<(Device, Value)> {
        if let Some(p) = v.get("pair") {
            let (d, key) = self.keys.pair(p["code"].as_str().unwrap_or(""), p["name"].as_str().unwrap_or(""))?;
            let hello = json!({"hello": {"id": d.id, "computer": self.name, "key": key}});
            return Ok((d, hello));
        }
        let d = self.keys.open(v["key"].as_str().unwrap_or(""))?;
        let hello = json!({"hello": {"id": d.id, "computer": self.name}});
        Ok((d, hello))
    }

    async fn talk(self: Arc<Self>, s: TcpStream, door: Arc<Semaphore>) -> Result<()> {
        let Ok(stranger) = door.try_acquire_owned() else { return Ok(()) };
        s.set_nodelay(true)?;
        let (r, mut w) = s.into_split();
        let mut inbox = Inbox::new(r, HELLO);
        let first = timeout(WAIT, inbox.next()).await.context("nothing was said")??;
        let Some(first) = first else { return Ok(()) };
        let (device, hello) = match self.greet(first).await {
            Ok(x) => x,
            Err(e) => return put(&mut w, &json!({"error": e.to_string()})).await,
        };
        drop(stranger);
        put(&mut w, &hello).await?;
        inbox.max = LINE;
        let said = self.serve_device(&device, &mut inbox, &mut w).await;
        if let Err(e) = &said { let _ = put(&mut w, &json!({"error": e.to_string()})).await; }
        Ok(())
    }

    async fn wake(&self) -> Result<Lupa> {
        let (r, mut w) = UnixStream::connect(&self.agent).await.ok().context("Lupa is not running on your PC")?.into_split();
        put(&mut w, &json!({"sub": true})).await?;
        Ok((Inbox::new(r, EVENT), w))
    }

    async fn pass(&self, lupa: &mut Option<Lupa>, order: &Value) -> Result<()> {
        if let Some((_, w)) = lupa && put(w, order).await.is_ok() { return Ok(()) }
        let (_, w) = lupa.insert(self.wake().await?);
        put(w, order).await
    }

    async fn serve_device(&self, device: &Device, inbox: &mut Inbox<impl AsyncRead + Unpin>, w: &mut (impl AsyncWrite + Unpin)) -> Result<()> {
        let mut lupa = None;
        match self.wake().await { Ok(l) => lupa = Some(l), Err(e) => put(w, &trouble(&e)).await? }
        let mut calls: JoinSet<Value> = JoinSet::new();
        let (say, mut said) = unbounded_channel();
        let mut mic: Option<UnboundedSender<mic::Sound>> = None;
        let mut check = interval(Duration::from_secs(1));
        let mut heard = Instant::now();
        loop {
            tokio::select! {
                v = inbox.next() => {
                    let Some(v) = v? else { return Ok(()) };
                    heard = Instant::now();
                    ensure!(self.keys.knows(device), "this computer is not paired");
                    if v.get("ping").is_some() { put(w, &json!({"pong": true})).await? }
                    else if let Some(m) = v.get("mic") {
                        if m == "warm" {
                            let daemon = self.daemon.clone();
                            tokio::spawn(async move { let _ = daemon.internal("speech", "remote", &json!({"mode": "warm"})).await; });
                        } else if m == "start" {
                            let (tx, rx) = unbounded_channel();
                            mic = Some(tx);
                            tokio::spawn(mic::listen(self.daemon.clone(), rx, say.clone()));
                        } else if let (Some(tx), Some(s)) = (&mic, mic::sound(m)) { let _ = tx.send(s); }
                    }
                    else if let Some(c) = v.get("call") {
                        let n = c["n"].clone();
                        match call(c) {
                            Some((target, name, args)) if calls.len() < CALLS => {
                                let daemon = self.daemon.clone();
                                calls.spawn(async move {
                                    match daemon.internal(target, name, &args).await {
                                        Ok(v) => json!({"answer": {"n": n, "ok": v}}),
                                        Err(e) => json!({"answer": {"n": n, "error": e.to_string()}}),
                                    }
                                });
                            }
                            Some(_) => put(w, &json!({"answer": {"n": n, "error": "too many at once"}})).await?,
                            None => put(w, &json!({"answer": {"n": n, "error": "not allowed from here"}})).await?,
                        }
                    }
                    else if let Some(o) = order(&v) { if let Err(e) = self.pass(&mut lupa, &o).await { lupa = None; put(w, &trouble(&e)).await? } }
                    else { put(w, &json!({"refused": "not allowed from here"})).await? }
                }
                e = async { match &mut lupa { Some((r, _)) => r.next().await, None => std::future::pending().await } } => match e {
                    Ok(Some(e)) => if e["ev"] != "window" && e["ev"] != "open" { put(w, &json!({"agent": e})).await? },
                    _ => { lupa = None; put(w, &json!({"agent": {"ev": "state", "s": "closed"}})).await? }
                },
                Some(Ok(v)) = calls.join_next() => put(w, &v).await?,
                Some(v) = said.recv() => put(w, &v).await?,
                _ = check.tick() => ensure!(self.keys.knows(device), "this computer is not paired"),
                _ = sleep_until(heard + SILENT) => return Ok(()),
            }
        }
    }
}

pub async fn serve(gate: Arc<Gate>, l: TcpListener) {
    let door = Arc::new(Semaphore::new(STRANGERS));
    loop {
        match l.accept().await {
            Ok((s, _)) => {
                let (gate, door) = (gate.clone(), door.clone());
                tokio::spawn(async move { if let Err(e) = gate.talk(s, door).await { eprintln!("lupa-server: {e:#}") } });
            }
            Err(e) => { eprintln!("lupa-server: {e}"); tokio::time::sleep(Duration::from_millis(200)).await }
        }
    }
}
