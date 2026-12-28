use anyhow::{Context, Result, bail, ensure};
use crate::screen::Eye;
use dome_remote::net::{self, Inbox, Reach, VERSION, put};
use iroh::{Endpoint, EndpointAddr, SecretKey, Watcher, endpoint::Connection};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, sync::{Arc, LazyLock, mpsc::Sender}, time::{Duration, SystemTime}};
use tokio::{io::{AsyncRead, AsyncWrite}, runtime::Runtime, sync::{OnceCell, mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel}}, time::{Instant, interval, sleep, timeout}};

const LINE: usize = 16 << 20;
const WAIT: Duration = Duration::from_secs(12);
const ONLINE: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_secs(2);
const SOON: Duration = Duration::from_secs(1);
const LONGEST: Duration = Duration::from_secs(30);
const PING: Duration = Duration::from_secs(25);
const HIDDEN: Duration = Duration::from_millis(500);
const LOOK: Duration = Duration::from_millis(500);
const SLEPT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pc { pub at: Option<EndpointAddr>, pub name: String }

#[derive(Debug)]
pub enum News { Up(Pc), Heard(Value), Path(bool), Drag(crate::files::Copy), Down, Unpaired(String) }

pub enum First { Pair { link: String, name: String }, Known(Pc), Here }

pub type Line = UnboundedSender<Option<Value>>;

static RUN: LazyLock<Runtime> = LazyLock::new(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("threads"));
static END: OnceCell<(Endpoint, Instant)> = OnceCell::const_new();

pub fn dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| std::env::home_dir().map(|h| h.join(".config")));
    base.unwrap_or_default().join("dome")
}

async fn end() -> Result<&'static (Endpoint, Instant)> {
    END.get_or_try_init(|| async {
        let (me, reach) = if cfg!(test) { (SecretKey::generate(), Reach::Near) } else { (net::identity(&dir())?, Reach::Free) };
        anyhow::Ok((net::bind(me, &reach).await?, Instant::now()))
    }).await
}

pub fn warm() { RUN.spawn(async { let _ = end().await; }); }

pub fn here() -> bool { cfg!(target_os = "linux") && !cfg!(test) && beside().is_file() }

fn beside() -> PathBuf {
    let own = std::env::current_exe().unwrap_or_default();
    [own.with_file_name("dome-remote"), std::env::home_dir().unwrap_or_default().join(".local/bin/dome-remote")].into_iter().find(|p| p.is_file()).unwrap_or_default()
}

fn file(dir: &Path, pc: &Pc) -> Option<PathBuf> { Some(dir.join("computers").join(format!("{}.json", pc.at.as_ref()?.id))) }

pub fn load(dir: &Path) -> Vec<Pc> {
    let mut all: Vec<Pc> = std::fs::read_dir(dir.join("computers")).into_iter().flatten().flatten().filter_map(|f| serde_json::from_slice(&std::fs::read(f.path()).ok()?).ok()).collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

pub fn save(dir: &Path, pc: &Pc) -> Result<()> { file(dir, pc).map_or(Ok(()), |p| dome_remote::keys::keep(&p, &serde_json::to_vec(pc)?)) }

pub fn forget(dir: &Path, pc: &Pc) { if let Some(p) = file(dir, pc) { let _ = std::fs::remove_file(p); } }

pub fn pasted(text: &str) -> Option<String> { net::read_link(text).map(|_| text.trim().to_string()) }

struct Refused(String);

async fn dial(to: EndpointAddr, known: bool) -> Result<Connection> {
    let (end, since) = end().await?;
    if !known && !cfg!(test) {
        let _ = timeout(ONLINE, end.online()).await;
        sleep(SETTLE.saturating_sub(since.elapsed())).await;
    }
    Ok(timeout(WAIT, end.connect(to, net::ALPN)).await.context("no answer")??)
}

fn place(line: &Connection) -> EndpointAddr {
    line.paths().iter().fold(EndpointAddr::new(line.remote_id()), |mut at, p| { at.addrs.insert(p.remote_addr().clone()); at })
}

async fn talk(first: &mut First, eye: &Eye, wake: &Arc<dyn Fn() + Send + Sync>, rx: &mut UnboundedReceiver<Option<Value>>, tell: &impl Fn(News)) -> Result<Refused> {
    let (to, hello, known) = match first {
        First::Here => {
            let mut child = tokio::process::Command::new(beside()).arg("here").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).kill_on_drop(true).spawn()?;
            let (r, w) = (child.stdout.take().context("no answer")?, child.stdin.take().context("no answer")?);
            return hold(None, r, w, first, rx, tell).await;
        }
        First::Pair { link, name } => {
            let (pc, code) = net::read_link(link).context("that link does not look right")?;
            (EndpointAddr::new(pc), json!({"v": VERSION, "pair": {"code": code, "name": name}}), false)
        }
        First::Known(pc) => (pc.at.clone().context("no address")?, json!({"v": VERSION}), true),
    };
    let line = dial(to, known).await?;
    let (mut w, r) = line.open_bi().await?;
    put(&mut w, &hello).await?;
    let done = tokio::select! { d = hold(Some(&line), r, w, first, rx, tell) => d, _ = crate::sound::listen(line.clone(), eye.clone()) => unreachable!(), _ = crate::screen::watch(line.clone(), eye.clone(), wake.clone()) => Err(anyhow::anyhow!("the connection ended")) };
    line.close(0u32.into(), b"");
    done
}

async fn hold(line: Option<&Connection>, r: impl AsyncRead + Unpin, mut w: impl AsyncWrite + Unpin, first: &mut First, rx: &mut UnboundedReceiver<Option<Value>>, tell: &impl Fn(News)) -> Result<Refused> {
    let mut inbox = Inbox::new(r, LINE);
    let v = timeout(WAIT, inbox.next()).await.context("no answer")??.context("no answer")?;
    if let Some(e) = v["error"].as_str() { return Ok(Refused(e.into())) }
    let h = v.get("hello").context("that is not Dome")?;
    let pc = Pc { at: line.map(place), name: h["computer"].as_str().filter(|n| !n.is_empty()).unwrap_or("PC").into() };
    if line.is_some() { *first = First::Known(pc.clone()) }
    while rx.try_recv().is_ok() {}
    tell(News::Up(pc));
    tell(News::Heard(json!({"rights": h["rights"]})));
    let (mut beat, mut look) = (interval(PING), interval(LOOK));
    let (mut waiting, mut direct, mut seen) = (None::<Instant>, None, SystemTime::now());
    let (told, mut copied) = unbounded_channel::<Value>();
    let mut copies = tokio::task::JoinSet::new();
    let limit = if line.is_some() { WAIT } else { PING * 2 };
    loop {
        tokio::select! {
            v = inbox.next() => {
                let v = v?.context("the connection ended")?;
                waiting = None;
                if let Some(e) = v["error"].as_str() { if e.contains("not paired") { return Ok(Refused(e.into())) } bail!("{e}") }
                if v["hidden"] == false { beat = interval(PING) }
                if v.get("pong").is_none() { tell(News::Heard(v)) }
            }
            m = rx.recv() => match m {
                Some(Some(v)) => { if v["call"]["name"] == "hide" { beat = interval(if v["call"]["args"]["on"] == true { HIDDEN } else { PING }) } match (v.get("copy").or(v.get("clipped")), line) {
                    (Some(c), Some(line)) if v.get("clipped").is_some() => { copies.spawn(crate::clip::send(line.clone(), c.clone())); }
                    (Some(c), Some(line)) => { copies.spawn(crate::files::copy(line.clone(), c.clone(), told.clone())); }
                    _ => put(&mut w, &v).await?,
                } },
                Some(None) => {}
                None => return Ok(Refused(String::new())),
            },
            Some(v) = copied.recv() => tell(News::Heard(v)),
            _ = beat.tick() => { put(&mut w, &json!({"ping": true})).await?; waiting.get_or_insert_with(Instant::now); }
            _ = look.tick() => {
                ensure!(waiting.is_none_or(|t| t.elapsed() < limit), "no answer");
                if SystemTime::now().duration_since(std::mem::replace(&mut seen, SystemTime::now())).is_ok_and(|d| d > SLEPT) { beat.reset_immediately() }
                let now = line.is_none_or(net::direct);
                if direct.replace(now) != Some(now) { tell(News::Path(now)) }
            }
        }
    }
}

async fn rest(pause: Duration, rx: &mut UnboundedReceiver<Option<Value>>) -> bool {
    let (began, wall) = (Instant::now(), SystemTime::now());
    let mut moved = END.get().map(|(e, _)| e.watch_addr());
    let mut look = interval(LOOK);
    loop {
        tokio::select! {
            m = rx.recv() => match m { None => return false, Some(None) => return true, Some(Some(_)) => {} },
            _ = async { match &mut moved { Some(m) => { let _ = m.updated().await; } None => std::future::pending().await } } => return true,
            _ = look.tick() => if began.elapsed() >= pause || wall.elapsed().is_ok_and(|d| d > began.elapsed() + SLEPT) { return true },
        }
    }
}

pub fn start(mut first: First, eye: Eye, news: Sender<News>, wake: Arc<dyn Fn() + Send + Sync>) -> Line {
    let (tx, mut rx) = unbounded_channel();
    RUN.spawn(async move {
        let tell = |n: News| { let _ = news.send(n); wake() };
        let mut pause = SOON;
        loop {
            let began = Instant::now();
            match talk(&mut first, &eye, &wake, &mut rx, &tell).await {
                Ok(Refused(why)) => return tell(News::Unpaired(why)),
                Err(e) if matches!(first, First::Pair { .. }) => return tell(News::Unpaired(e.to_string())),
                Err(_) => tell(News::Down),
            }
            if began.elapsed() > LONGEST { pause = SOON }
            if !rest(pause, &mut rx).await { return }
            pause = (pause * 2).min(LONGEST);
        }
    });
    tx
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use dome_remote::{Gate, keys::Keys, rights::Rights};
    use std::{os::unix::fs::PermissionsExt, sync::mpsc::{Receiver, channel}};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[test]
    fn the_computer_is_kept_for_this_user_only() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("dome");
        let pc = |name: &str| Pc { at: Some(EndpointAddr::new(SecretKey::generate().public())), name: name.into() };
        let (a, b) = (pc("a"), pc("b"));
        for one in [&b, &a, &a] { save(&own, one).unwrap() }
        assert_eq!(std::fs::metadata(file(&own, &a).unwrap()).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(load(&own), [a.clone(), b.clone()]);
        forget(&own, &a);
        assert_eq!(load(&own), [b]);
    }

    pub struct Server { pub keys: Keys, pub dir: PathBuf, end: Endpoint }
    impl Server {
        pub fn pc(&self) -> Pc { Pc { at: Some(self.end.addr()), name: "Home".into() } }
        pub fn paired(&self) -> Pc {
            let me = RUN.block_on(end()).unwrap().0.id().to_string();
            let d = self.keys.pair(&self.keys.code().unwrap(), "laptop", &me, None).unwrap();
            self.keys.allow(&d.id, Rights::all()).unwrap();
            self.pc()
        }
        pub fn stop(self) { RUN.block_on(self.end.close()) }
    }

    pub fn server(dir: &Path) -> Server { server_at(dir, 0) }

    fn server_at(dir: &Path, port: u16) -> Server {
        let (sock, daemon, keys) = (dir.join("a.sock"), dir.join("d.sock"), dir.join("keys"));
        let _ = (std::fs::remove_file(&sock), std::fs::remove_file(&daemon));
        let end = RUN.block_on(async {
            let agent = tokio::net::UnixListener::bind(&sock).unwrap();
            tokio::spawn(async move {
                while let Ok((s, _)) = agent.accept().await {
                    tokio::spawn(async move {
                        let (r, mut w) = s.into_split();
                        let mut lines = BufReader::new(r).lines();
                        while let Ok(Some(l)) = lines.next_line().await {
                            let v: Value = serde_json::from_str(&l).unwrap();
                            let events = if v.get("sub").is_some() { vec![json!({"ev": "session", "session": "s1", "turns": []})] }
                                else if v.get("ask").is_some() { vec![json!({"ev": "ask", "id": 1, "from": "shell", "text": v["ask"]["text"]}), json!({"ev": "confirm", "id": 1, "from": "shell", "q": "Sure?"})] }
                                else { vec![json!({"ev": "answered", "id": 1, "yes": v["confirm"]["yes"]}), json!({"ev": "end", "id": 1, "end": "completed", "text": ""})] };
                            for e in events { let _ = w.write_all(format!("{e}\n").as_bytes()).await; }
                        }
                    });
                }
            });
            let desk = tokio::net::UnixListener::bind(&daemon).unwrap();
            tokio::spawn(async move {
                while let Ok((s, _)) = desk.accept().await {
                    let (r, mut w) = s.into_split();
                    let Ok(Some(l)) = BufReader::new(r).lines().next_line().await else { continue };
                    let v: Value = serde_json::from_str(&l).unwrap();
                    let query = v["call"]["args"]["query"].as_str();
                    let rows = query.map(|q| json!({"id": 7, "title": q, "text": q, "note": "", "pinned": false, "editable": true}));
                    let _ = w.write_all(format!("{}\n", json!({"ok": true, "result": {"rows": rows.into_iter().collect::<Vec<_>>()}})).as_bytes()).await;
                }
            });
            let bound = async || Endpoint::builder(iroh::endpoint::presets::Minimal).relay_mode(iroh::RelayMode::Disabled).secret_key(net::identity(&keys).unwrap()).alpns(vec![net::ALPN.to_vec()]).bind_addr((std::net::Ipv4Addr::UNSPECIFIED, port)).unwrap().bind().await;
            let mut end = bound().await;
            for _ in 0..40 { if end.is_ok() { break } sleep(Duration::from_millis(50)).await; end = bound().await }
            let end = end.unwrap();
            tokio::spawn(dome_remote::serve(Arc::new(Gate { keys: Keys::new(keys.clone()), agent: sock, daemon: yudae_client::Client::new(daemon), name: "Home".into(), screen: "".into(), sessions: Default::default(), shells: Default::default() }), end.clone()));
            end
        });
        Server { keys: Keys::new(keys.clone()), dir: keys, end }
    }

    fn next(news: &Receiver<News>) -> News {
        loop { match news.recv_timeout(Duration::from_secs(8)).expect("news") { News::Heard(v) if v.get("agent").is_none() => {} News::Path(true) => {} n => return n } }
    }

    #[test]
    fn a_removed_computer_is_cut_off() {
        let dir = tempfile::tempdir().unwrap();
        let s = server(dir.path());
        let (tx, news) = channel();
        let line = start(First::Known(s.paired()), Eye::default(), tx.clone(), Arc::new(|| {}));
        assert!(matches!(next(&news), News::Up(pc) if pc.name == "Home" && pc.at.as_ref().is_some_and(|a| !a.addrs.is_empty())));
        assert!(matches!(next(&news), News::Heard(v) if v["agent"]["ev"] == "session"));
        drop(line);
        assert!(matches!(next(&news), News::Unpaired(why) if why.is_empty()));
        let _line = start(First::Known(s.pc()), Eye::default(), tx, Arc::new(|| {}));
        assert!(matches!(next(&news), News::Up(_)));
        next(&news);
        for d in s.keys.devices().unwrap() { s.keys.forget(&d.id).unwrap(); }
        assert!(matches!(next(&news), News::Unpaired(why) if why.contains("not paired")));
    }

    #[test]
    fn a_pc_that_comes_back_is_found_again() {
        let dir = tempfile::tempdir().unwrap();
        let s = server(dir.path());
        let port = s.end.bound_sockets().iter().find(|a| a.is_ipv4()).unwrap().port();
        let (tx, news) = channel();
        let line = start(First::Known(s.paired()), Eye::default(), tx, Arc::new(|| {}));
        assert!(matches!(next(&news), News::Up(_)));
        s.stop();
        while !matches!(next(&news), News::Down) {}
        let _s = server_at(dir.path(), port);
        line.send(None).unwrap();
        assert!(matches!(next(&news), News::Up(pc) if pc.name == "Home"));
    }
}
