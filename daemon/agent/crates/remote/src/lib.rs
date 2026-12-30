pub mod calls;
pub mod clip;
pub mod files;
pub mod input;
pub mod keys;
pub mod mic;
pub mod net;
pub mod rights;
pub mod screen;
pub mod shells;
pub mod sound;

use anyhow::{Context, Result, bail};
pub use calls::FORBIDDEN;
use calls::{call, order, own};
use iroh::{Endpoint, endpoint::{Connection, Incoming}};
use keys::{Device, Keys};
use net::{Inbox, VERSION, put};
use rights::{Right, Rights};
use serde_json::{Value, json};
use std::{collections::HashSet, path::PathBuf, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, time::Duration};
use tokio::{io::{AsyncRead, AsyncWrite}, net::{UnixStream, unix::{OwnedReadHalf, OwnedWriteHalf}}, sync::{Semaphore, mpsc::{UnboundedSender, unbounded_channel}, watch}, task::JoinSet, time::{Instant, interval, interval_at, sleep_until, timeout}};
use yudae_client::Client;

const HELLO: usize = 4 << 10;
const LINE: usize = 256 << 10;
const EVENT: usize = 16 << 20;
const STRANGERS: usize = 16;
const CROWD: usize = 256;
const CALLS: usize = 8;
const COPIES: usize = 4;
const NOTED: &[(&str, &str, &str)] = &[("system", "end", "ended")];
const ALERTS: Duration = Duration::from_secs(30);
const FIRST_LOOK: Duration = Duration::from_secs(3);
const BYE: Duration = Duration::from_secs(2);
const LOOK: Duration = Duration::from_millis(500);
const WAIT: Duration = Duration::from_secs(10);
const SILENT: Duration = Duration::from_secs(90);
/// After a log out or log in the next worker may need this long to find a session.
const PATIENCE: Duration = Duration::from_secs(15);
const AGAIN: Duration = Duration::from_millis(300);

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Session { pub n: usize, pub id: String, pub name: String, pub since: u64, pub direct: bool, pub hands: bool }

pub struct Gate { pub keys: Keys, pub agent: PathBuf, pub daemon: Client, pub name: String, pub screen: PathBuf, pub sessions: watch::Sender<Vec<Session>>, pub shells: shells::Shells }

struct Here<'a>(&'a Gate, usize, &'a Device);
impl Drop for Here<'_> {
    fn drop(&mut self) {
        self.0.sessions.send_modify(|all| all.retain(|s| s.n != self.1));
        let _ = self.0.keys.seen(self.2, "left");
    }
}

struct Task(tokio::task::JoinHandle<()>);
impl Drop for Task { fn drop(&mut self) { self.0.abort() } }

type Lupa = (Inbox<OwnedReadHalf>, OwnedWriteHalf);

fn trouble(e: &anyhow::Error) -> Value { json!({"agent": {"ev": "error", "text": e.to_string()}}) }

fn noted(target: &str, name: &str) -> Option<&'static str> { NOTED.iter().find(|n| (n.0, n.1) == (target, name)).map(|n| n.2) }

fn told(r: Rights) -> Value { json!({"preset": r.preset(), "may": r}) }

impl Gate {
    fn greet(&self, v: &Value, key: &str) -> Result<Device> {
        match v["v"].as_u64().unwrap_or(0) {
            VERSION => {}
            0..VERSION => bail!("Update the Dome app, it is older than dome on {}", self.name),
            _ => bail!("Update dome on this computer, it is older than the Dome app"),
        }
        match v.get("pair") {
            Some(p) => self.keys.pair(p["code"].as_str().unwrap_or(""), p["name"].as_str().unwrap_or(""), key, p["was"].as_str()),
            None => self.keys.open(key),
        }
    }

    async fn talk(self: Arc<Self>, s: Incoming, door: Arc<Semaphore>, crowd: Arc<Semaphore>) -> Result<()> {
        let Ok(meeting) = crowd.try_acquire_owned() else { s.refuse(); return Ok(()) };
        let line = timeout(WAIT, s).await.context("no connection")??;
        let paired = self.keys.open(&line.remote_id().to_string()).is_ok();
        let stranger = if paired { None } else {
            let Ok(slot) = door.try_acquire_owned() else { line.close(0u32.into(), b""); return Ok(()) };
            Some(slot)
        };
        drop(meeting);
        let (mut w, r) = timeout(WAIT, line.accept_bi()).await.context("nothing was said")??;
        let mut inbox = Inbox::new(r, HELLO);
        let said = async {
            let Some(first) = timeout(WAIT, inbox.next()).await.context("nothing was said")?? else { return Ok(()) };
            let device = self.greet(&first, &line.remote_id().to_string())?;
            drop(stranger);
            put(&mut w, &json!({"hello": {"v": VERSION, "id": device.id, "computer": self.name, "rights": told(device.rights)}})).await?;
            inbox.max = LINE;
            self.session(&device, &line, &mut inbox, &mut w).await
        }.await;
        if let Err(e) = &said { let _ = put(&mut w, &json!({"error": e.to_string()})).await; }
        let _ = w.finish();
        let _ = timeout(BYE, w.stopped()).await;
        line.close(0u32.into(), b"");
        Ok(())
    }

    async fn session(&self, device: &Device, line: &Connection, inbox: &mut Inbox<impl AsyncRead + Unpin>, w: &mut (impl AsyncWrite + Unpin)) -> Result<()> {
        let n = line.stable_id();
        let since = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs();
        self.sessions.send_modify(|all| all.push(Session { n, id: device.id.clone(), name: device.name.clone(), since, direct: net::direct(line), hands: false }));
        let _here = Here(self, n, device);
        self.keys.seen(device, "connected")?;
        let watch = async {
            let mut look = interval(LOOK);
            loop {
                look.tick().await;
                if self.keys.now(device).is_err() { tokio::time::sleep(BYE).await; return }
                let direct = net::direct(line);
                self.sessions.send_if_modified(|all| all.iter_mut().find(|s| s.n == n).is_some_and(|s| std::mem::replace(&mut s.direct, direct) != direct));
            }
        };
        let files = async {
            let (mut going, room) = (JoinSet::new(), Arc::new(Semaphore::new(COPIES)));
            while let Ok((mut w, r)) = line.accept_bi().await {
                while going.try_join_next().is_some() {}
                let Ok(slot) = room.clone().try_acquire_owned() else { let _ = put(&mut w, &json!({"error": "too many at once"})).await; continue };
                let (keys, device, daemon) = (self.keys.clone(), device.clone(), self.daemon.clone());
                going.spawn(async move {
                    let _slot = slot;
                    let _ = w.set_priority(-1);
                    let may = |change| { let right = if change { Right::ChangeFiles } else { Right::ReadFiles }; if keys.now(&device)?.has(right) { Ok(()) } else { Err(anyhow::anyhow!(FORBIDDEN)) } };
                    match files::answer(r, &mut w, may, &daemon).await {
                        Ok(Some(to)) => { let _ = keys.note(&device.name, &format!("copied to {to}")); }
                        Ok(None) => {}
                        Err(e) => { let _ = put(&mut w, &json!({"error": e.to_string()})).await; }
                    }
                    let _ = w.finish();
                    let _ = w.stopped().await;
                });
            }
            std::future::pending::<()>().await
        };
        tokio::select! { _ = files => Ok(()), r = self.serve_device(Some((device, line)), inbox, w) => r, _ = watch => Ok(()) }
    }

    fn rights(&self, who: Option<&Device>) -> Result<Rights> { who.map_or(Ok(Rights::all()), |d| self.keys.now(d)) }

    pub async fn here(&self, r: impl AsyncRead + Unpin, mut w: impl AsyncWrite + Unpin) -> Result<()> {
        put(&mut w, &json!({"hello": {"v": VERSION, "id": "", "computer": self.name, "rights": told(Rights::all())}})).await?;
        self.serve_device(None, &mut Inbox::new(r, LINE), &mut w).await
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

    async fn serve_device(&self, far: Option<(&Device, &Connection)>, inbox: &mut Inbox<impl AsyncRead + Unpin>, w: &mut (impl AsyncWrite + Unpin)) -> Result<()> {
        let who = far.map(|f| f.0);
        let mut lupa = None;
        let mut screen: Option<Task> = None;
        let (mut sound, mut clip): (Option<Task>, Option<Task>) = (None, None);
        let mut hands: Option<input::Hands> = None;
        let mut seat: Option<shells::Seat> = None;
        let mut rights = Rights::none();
        let mut known = who.map_or(Rights::all(), |d| d.rights);
        let mut first = Some(known);
        let mut calls: JoinSet<Value> = JoinSet::new();
        let (say, mut said) = unbounded_channel();
        let mut mic: Option<UnboundedSender<mic::Sound>> = None;
        let mut check = interval(Duration::from_secs(1));
        let (mut told_alerts, mut look) = (HashSet::new(), interval_at(Instant::now() + FIRST_LOOK, ALERTS));
        let (tell_alerts, mut alerts) = unbounded_channel::<Value>();
        let mut heard = Instant::now();
        let hiding = Arc::new(AtomicBool::new(false));
        let plans = Arc::new(Mutex::new(HashSet::new()));
        loop {
            let now = match first.take() { Some(r) => r, None => self.rights(who)? };
            if now != rights {
                if now != known { put(w, &json!({"rights": told(now)})).await? }
                known = now;
                if !now.has(Right::Lupa) { (lupa, mic) = (None, None) }
                else if !rights.has(Right::Lupa) { match self.wake().await { Ok(l) => lupa = Some(l), Err(e) => put(w, &trouble(&e)).await? } }
                if !now.has(Right::Screen) && screen.take().is_some() { put(w, &json!({"screen": {"trouble": FORBIDDEN}})).await? }
                if !now.has(Right::Sound) && sound.take().is_some() { put(w, &json!({"sound": {"trouble": FORBIDDEN}})).await? }
                if !now.has(Right::Clipboard) && clip.take().is_some() { put(w, &json!({"clip": {"trouble": FORBIDDEN}})).await? }
                if !now.has(Right::Input) && hands.take().is_some() { put(w, &json!({"input": {"trouble": FORBIDDEN}})).await? }
                if !now.has(Right::Terminal) && seat.take().is_some() { put(w, &json!({"term": {"trouble": FORBIDDEN}})).await? }
                rights = now;
            }
            tokio::select! {
                v = inbox.next() => {
                    let Some(v) = v? else { return Ok(()) };
                    heard = Instant::now();
                    let rights = self.rights(who)?;
                    if v.get("ping").is_some() { 
                        put(w, &json!({"pong": true})).await?;
                        if let (true, Some((_, line))) = (rights.has(Right::Hide) && hiding.load(Ordering::Relaxed), far) {
                            let (daemon, say, hiding, by) = (self.daemon.clone(), say.clone(), hiding.clone(), line.stable_id());
                            tokio::spawn(async move { if daemon.internal("remote", "beat", &json!({"by": by})).await.is_ok_and(|v| v["hidden"] == false) && hiding.swap(false, Ordering::Relaxed) { let _ = say.send(json!({"hidden": false})); } });
                        }
                    }
                    else if let Some(m) = v.get("mic") {
                        if !rights.has(Right::Lupa) { put(w, &json!({"refused": FORBIDDEN})).await? }
                        else if m == "warm" {
                            let daemon = self.daemon.clone();
                            tokio::spawn(async move { let _ = daemon.internal("speech", "remote", &json!({"mode": "warm"})).await; });
                        } else if m == "start" {
                            let (tx, rx) = unbounded_channel();
                            mic = Some(tx);
                            tokio::spawn(mic::listen(self.daemon.clone(), rx, say.clone()));
                        } else if let (Some(tx), Some(s)) = (&mic, mic::sound(m)) { let _ = tx.send(s); }
                    }
                    else if let Some(ask) = v.get("screen") {
                        screen = None;
                        if !rights.has(Right::Screen) { put(w, &json!({"screen": {"trouble": FORBIDDEN}})).await? }
                        else if let (true, Some((_, line))) = (ask.is_object(), far) { screen = Some(Task(tokio::spawn(screen::show(line.clone(), self.screen.clone(), ask.clone(), say.clone())))) }
                    }
                    else if let Some(run) = v.get("sound") {
                        sound = None;
                        if !rights.has(Right::Sound) { put(w, &json!({"sound": {"trouble": FORBIDDEN}})).await? }
                        else if let (Some(run), Some((_, line))) = (run.as_u64(), far) { sound = Some(Task(tokio::spawn(sound::play(line.clone(), self.screen.clone(), run as u32, say.clone())))) }
                    }
                    else if let Some(on) = v.get("clip") {
                        clip = None;
                        if !rights.has(Right::Clipboard) { put(w, &json!({"clip": {"trouble": FORBIDDEN}})).await? }
                        else if let (true, Some((_, line))) = (on == true, far) { clip = Some(Task(tokio::spawn(clip::share(line.clone(), self.screen.clone(), say.clone())))) }
                    }
                    else if let Some(i) = v.get("input") {
                        if !rights.has(Right::Input) { hands = None; if i.get("take").is_some() { put(w, &json!({"input": {"trouble": FORBIDDEN}})).await? } }
                        else if i.is_null() { hands = None }
                        else if let (Some(output), Some((_, line))) = (i["take"].as_str(), far) {
                            let n = line.stable_id();
                            self.sessions.send_if_modified(|all| all.iter_mut().find(|s| s.n == n).is_some_and(|s| !std::mem::replace(&mut s.hands, true)));
                            drop(hands.take()); hands = Some(input::Hands::new(self.screen.clone(), output, say.clone()))
                        }
                        else if let Some(h) = &hands { h.press(i) }
                    }
                    else if let Some(t) = v.get("term") {
                        if !rights.has(Right::Terminal) { seat = None; put(w, &json!({"term": {"trouble": FORBIDDEN}})).await? }
                        else if let Some(v) = t.get("do") { if let Some(s) = &seat { s.tell(v) } }
                        else if t.get("leave").is_some() { seat = None }
                        else if t.get("list").is_some() { put(w, &json!({"term": {"tabs": self.shells.tabs()}})).await? }
                        else if let Some(id) = t["end"].as_u64() {
                            if seat.as_ref().is_some_and(|s| s.id == id) { seat = None }
                            self.shells.end(id);
                            put(w, &json!({"term": {"tabs": self.shells.tabs()}})).await?;
                        } else {
                            seat = None;
                            let opened = match t["open"].as_u64() { Some(id) => self.shells.open(id, &t["size"], say.clone()), None => self.shells.start(&self.screen, &t["new"], say.clone(), who.map_or("", |d| &d.id)) };
                            match opened {
                                Ok(s) => {
                                    if let (Some(d), true) = (who, t.get("new").is_some()) { self.keys.note(&d.name, "opened a terminal")? }
                                    put(w, &json!({"term": {"tabs": self.shells.tabs(), "open": s.id}})).await?;
                                    seat = Some(s);
                                }
                                Err(e) => put(w, &json!({"term": {"trouble": format!("{e:#}")}})).await?,
                            }
                        }
                    }
                    else if let Some(c) = v.get("call") {
                        let n = c["n"].clone();
                        match own(c).filter(|_| who.is_none()).map_or_else(|| call(c, rights), Ok) {
                            Ok(("files", "apply", args)) if who.is_some() && !plans.lock().unwrap().contains(&args["plan"].as_u64()) => put(w, &json!({"answer": {"n": n, "error": calls::UNKNOWN}})).await?,
                            Ok((_, "hide", _)) if far.is_none() => put(w, &json!({"answer": {"n": n, "error": calls::UNKNOWN}})).await?,
                            Ok((target, name, mut args)) if calls.len() < CALLS => {
                                let hide = (name == "hide").then(|| { args["by"] = json!(far.map(|f| f.1.stable_id())); (hiding.clone(), args["on"] == true) });
                                let (daemon, keys, plans) = (self.daemon.clone(), self.keys.clone(), plans.clone());
                                let who = who.map(|d| d.name.clone());
                                if let (Some(who), "power") = (&who, c["name"].as_str().unwrap_or("")) { keys.note(who, &format!("asked for {}", c["args"]["do"].as_str().unwrap_or("")))? }
                                calls.spawn(async move {
                                    let said = daemon.internal(target, name, &args).await;
                                    if let (Ok(v), ("files", "plan")) = (&said, (target, name)) { plans.lock().unwrap().insert(v["plan"].as_u64()); }
                                    if let (Ok(_), Some((hiding, on))) = (&said, hide) {
                                        hiding.store(on, Ordering::Relaxed);
                                        if let Some(who) = &who { let _ = keys.note(who, if on { "hid the screen" } else { "showed the screen again" }); }
                                    }
                                    if let (Ok(v), Some(who), Some(what)) = (&said, who, noted(target, name)) { let _ = keys.note(&who, &format!("{what} {}", v["name"].as_str().unwrap_or("")).trim()); }
                                    match said {
                                        Ok(v) => json!({"answer": {"n": n, "ok": v}}),
                                        Err(e) => json!({"answer": {"n": n, "error": e.to_string()}}),
                                    }
                                });
                            }
                            Ok(_) => put(w, &json!({"answer": {"n": n, "error": "too many at once"}})).await?,
                            Err(e) => put(w, &json!({"answer": {"n": n, "error": e}})).await?,
                        }
                    }
                    else { match order(&v, rights) {
                        Ok(o) => if let Err(e) = self.pass(&mut lupa, &o).await { lupa = None; put(w, &trouble(&e)).await? },
                        Err(e) => put(w, &json!({"refused": e})).await?,
                    } }
                }
                e = async { match &mut lupa { Some((r, _)) => r.next().await, None => std::future::pending().await } } => match e {
                    Ok(Some(e)) => if e["ev"] != "window" && e["ev"] != "open" { put(w, &json!({"agent": e})).await? },
                    _ => { lupa = None; put(w, &json!({"agent": {"ev": "state", "s": "closed"}})).await? }
                },
                Some(Ok(v)) = calls.join_next() => put(w, &v).await?,
                Some(v) = said.recv() => put(w, &v).await?,
                _ = look.tick(), if rights.has(Right::Resources) => {
                    let (daemon, tell) = (self.daemon.clone(), tell_alerts.clone());
                    tokio::spawn(async move { if let Ok(v) = daemon.internal("remote", "alerts", &json!({})).await { let _ = tell.send(v); } });
                }
                Some(v) = alerts.recv() => for a in v.as_array().into_iter().flatten() {
                    if rights.has(Right::Resources) && told_alerts.insert(format!("{} {}", a["id"], a["at"])) { put(w, &json!({"alert": a})).await? }
                },
                _ = check.tick() => {}
                _ = sleep_until(heard + SILENT) => return Ok(()),
            }
        }
    }
}

pub async fn serve(gate: Arc<Gate>, end: Endpoint) {
    let (door, crowd) = (Arc::new(Semaphore::new(STRANGERS)), Arc::new(Semaphore::new(CROWD)));
    while let Some(s) = end.accept().await {
        let (gate, door, crowd) = (gate.clone(), door.clone(), crowd.clone());
        tokio::spawn(async move { if let Err(e) = gate.talk(s, door, crowd).await { eprintln!("dome-remote: {e:#}") } });
    }
}
