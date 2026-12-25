use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{io::Write, os::unix::fs::OpenOptionsExt, path::{Path, PathBuf}, sync::{Arc, mpsc::Sender}, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, split}, net::TcpStream, sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel}, time::{interval, timeout}};
use tokio_rustls::{TlsConnector, rustls::{ClientConfig, RootCertStore, crypto::aws_lc_rs, pki_types::ServerName}};

const PORT: u16 = 4719;
const LINE: usize = 16 << 20;
const WAIT: Duration = Duration::from_secs(12);
const AGAIN: Duration = Duration::from_secs(8);
const SOON: Duration = Duration::from_secs(2);
const PATIENCE: Duration = Duration::from_secs(45);
const PING: Duration = Duration::from_secs(25);

trait Pipe: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Pipe for T {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pc { pub address: String, pub key: String, pub name: String }

#[derive(Debug)]
pub enum News { Up(Pc), Heard(Value), Down, Unpaired(String) }

pub enum First { Pair { address: String, code: String, name: String }, Known(Pc) }

pub type Line = UnboundedSender<Option<Value>>;

pub fn file() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| std::env::home_dir().map(|h| h.join(".config")));
    base.unwrap_or_default().join("lupa/pc.json")
}

pub const HERE: &str = "localhost";

pub fn here() -> Option<String> {
    let beside = std::env::current_exe().ok()?.with_file_name("lupa-server");
    let out = std::process::Command::new(if beside.is_file() { beside } else { "lupa-server".into() }).arg("code").stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|c| !c.is_empty())
}

pub fn load(p: &Path) -> Option<Pc> { serde_json::from_slice(&std::fs::read(p).ok()?).ok() }

pub fn save(p: &Path, pc: &Pc) -> Result<()> {
    std::fs::create_dir_all(p.parent().context("no folder")?)?;
    let new = p.with_extension("new");
    let _ = std::fs::remove_file(&new);
    std::fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(&new)?.write_all(&serde_json::to_vec(pc)?)?;
    Ok(std::fs::rename(new, p)?)
}

pub fn pasted(text: &str) -> Option<(String, String)> {
    let (address, code) = text.trim().trim_start_matches("https://").trim_end_matches('/').rsplit_once('/')?;
    (!code.is_empty() && place(address).is_ok()).then(|| (address.into(), code.into()))
}

pub fn place(address: &str) -> Result<(String, u16, bool)> {
    let a = address.trim().trim_start_matches("https://").trim_end_matches('/');
    let (host, port) = match a.rsplit_once(':') { Some((h, p)) => (h, Some(p.parse().ok().context("That address does not look right")?)), None => (a, None) };
    ensure!(!host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'), "That address does not look right");
    let here = host == "localhost" || host == "127.0.0.1";
    Ok((host.into(), port.unwrap_or(if here { PORT } else { 443 }), !here))
}

async fn dial(address: &str) -> Result<Box<dyn Pipe>> {
    let (host, port, safe) = place(address)?;
    let s = TcpStream::connect((host.as_str(), port)).await?;
    s.set_nodelay(true)?;
    if !safe { return Ok(Box::new(s)) }
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider())).with_safe_default_protocol_versions()?.with_root_certificates(roots).with_no_client_auth();
    Ok(Box::new(TlsConnector::from(Arc::new(config)).connect(ServerName::try_from(host)?, s).await?))
}

struct Inbox<R> { r: BufReader<R>, buf: Vec<u8> }

impl<R: AsyncRead + Unpin> Inbox<R> {
    async fn next(&mut self) -> Result<Value> {
        let room = (LINE - self.buf.len()) as u64;
        (&mut self.r).take(room).read_until(b'\n', &mut self.buf).await?;
        ensure!(self.buf.last() == Some(&b'\n'), "the connection ended");
        let v = serde_json::from_slice(&self.buf);
        self.buf.clear();
        Ok(v?)
    }
}

struct Refused(String);

async fn talk(first: &mut First, rx: &mut UnboundedReceiver<Option<Value>>, tell: &impl Fn(News)) -> Result<Refused> {
    let (address, hello) = match first {
        First::Pair { address, code, name } => (address.clone(), json!({"pair": {"code": code, "name": name}})),
        First::Known(pc) => (pc.address.clone(), json!({"key": pc.key})),
    };
    let s = timeout(WAIT, dial(&address)).await.context("no answer")??;
    let (r, mut w) = split(s);
    let mut inbox = Inbox { r: BufReader::new(r), buf: vec![] };
    w.write_all(format!("{hello}\n").as_bytes()).await?;
    let v = timeout(WAIT, inbox.next()).await.context("no answer")??;
    if let Some(e) = v["error"].as_str() { return Ok(Refused(e.into())) }
    let h = v.get("hello").context("that is not Lupa")?;
    let key = match first { First::Known(pc) => pc.key.clone(), First::Pair { .. } => h["key"].as_str().context("that is not Lupa")?.into() };
    let pc = Pc { address, key, name: h["computer"].as_str().filter(|n| !n.is_empty()).unwrap_or("PC").into() };
    *first = First::Known(pc.clone());
    while rx.try_recv().is_ok() {}
    tell(News::Up(pc));
    let mut beat = interval(PING);
    let mut waiting = false;
    loop {
        tokio::select! {
            v = inbox.next() => {
                let v = v?;
                waiting = false;
                if let Some(e) = v["error"].as_str() { if e.contains("not paired") { return Ok(Refused(e.into())) } bail!("{e}") }
                if v.get("pong").is_none() { tell(News::Heard(v)) }
            }
            m = rx.recv() => match m {
                Some(Some(v)) => timeout(WAIT, w.write_all(format!("{v}\n").as_bytes())).await.context("no answer")??,
                Some(None) => {}
                None => return Ok(Refused(String::new())),
            },
            _ = beat.tick() => {
                ensure!(!std::mem::replace(&mut waiting, true), "no answer");
                timeout(WAIT, w.write_all(b"{\"ping\":true}\n")).await.context("no answer")??;
            }
        }
    }
}

pub fn start(mut first: First, news: Sender<News>, wake: Arc<dyn Fn() + Send + Sync>) -> Line {
    let (tx, mut rx) = unbounded_channel();
    std::thread::spawn(move || {
        let tell = |n: News| { let _ = news.send(n); wake() };
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() { Ok(rt) => rt, Err(e) => return tell(News::Unpaired(e.to_string())) };
        rt.block_on(async {
            let began = std::time::Instant::now();
            loop {
                match talk(&mut first, &mut rx, &tell).await {
                    Ok(Refused(why)) => return tell(News::Unpaired(why)),
                    Err(e) => match first { First::Pair { ref address, .. } if address == HERE || began.elapsed() > PATIENCE => return tell(News::Unpaired(e.to_string())), First::Pair { .. } => { if let Ok(None) = timeout(SOON, rx.recv()).await { return } continue } First::Known(_) => tell(News::Down) },
                }
                loop {
                    match timeout(AGAIN, rx.recv()).await { Ok(None) => return, Ok(Some(Some(_))) => {} Ok(Some(None)) | Err(_) => break }
                }
            }
        });
    });
    tx
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, sync::mpsc::channel};

    #[test]
    fn only_this_computer_is_reached_without_encryption() {
        assert_eq!(place("https://pc.example.com/").unwrap(), ("pc.example.com".into(), 443, true));
        assert_eq!(place("192.168.1.4:4719").unwrap(), ("192.168.1.4".into(), 4719, true));
        assert_eq!(place(" localhost ").unwrap(), ("localhost".into(), PORT, false));
        assert!(place("localhost.example.com").unwrap().2);
        for bad in ["", "a b", "pc:port", "user@pc", "pc/x"] { assert!(place(bad).is_err(), "{bad}") }
    }

    #[test]
    fn the_key_is_kept_for_this_user_only() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("lupa/pc.json");
        let pc = Pc { address: "a".into(), key: "k".into(), name: "n".into() };
        for _ in 0..2 { save(&p, &pc).unwrap() }
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(load(&p), Some(pc));
    }

    pub fn server(dir: &Path) -> (tokio::runtime::Runtime, u16, lupa_server::keys::Keys) {
        let (keys, sock, daemon) = (dir.join("keys"), dir.join("a.sock"), dir.join("d.sock"));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let port = rt.block_on(async {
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
                            for e in events { w.write_all(format!("{e}\n").as_bytes()).await.unwrap() }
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
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = l.local_addr().unwrap().port();
            tokio::spawn(lupa_server::serve(Arc::new(lupa_server::Gate { keys: lupa_server::keys::Keys::new(keys.clone()), agent: sock, daemon: yudae_client::Client::new(daemon), name: "Home".into() }), l));
            port
        });
        (rt, port, lupa_server::keys::Keys::new(keys))
    }

    #[test]
    #[ignore = "opens a real address on opentunnel.xyz"]
    fn another_computer_reaches_lupa_through_the_tunnel() {
        let dir = tempfile::tempdir().unwrap();
        let (rt, port, keys) = server(dir.path());
        let away = lupa_server::away::Away::new(dir.path().join("keys"));
        away.open().unwrap();
        rt.spawn(away.clone().keep(port));
        let address = rt.block_on(away.ready()).unwrap();
        let (tx, news) = channel();
        let _line = start(First::Pair { address: address.clone(), code: keys.code().unwrap(), name: "laptop".into() }, tx, Arc::new(|| {}));
        let up = news.recv_timeout(Duration::from_secs(20));
        away.close().unwrap();
        let client = opentunnel::Client::new(opentunnel::ClientOptions { storage: Some(opentunnel::Storage::at(dir.path().join("keys/tunnel"))), ..Default::default() });
        rt.block_on(client.remove("lupa")).unwrap();
        assert!(matches!(up, Ok(News::Up(pc)) if pc.address == address && place(&address).unwrap().2));
    }

    #[test]
    fn a_removed_computer_is_cut_off() {
        let dir = tempfile::tempdir().unwrap();
        let (_rt, port, keys) = server(dir.path());
        let (tx, news) = channel();
        let next = || news.recv_timeout(Duration::from_secs(5)).unwrap();
        let begin = |first| start(first, tx.clone(), Arc::new(|| {}));
        let line = begin(First::Pair { address: format!("127.0.0.1:{port}"), code: keys.code().unwrap(), name: "laptop".into() });
        let News::Up(pc) = next() else { panic!() };
        assert_eq!((pc.name.as_str(), pc.key.len()), ("Home", 64));
        assert!(matches!(next(), News::Heard(v) if v["agent"]["ev"] == "session"));
        drop(line);
        assert!(matches!(next(), News::Unpaired(_)));
        let _line = begin(First::Known(pc));
        assert!(matches!(next(), News::Up(_)));
        next();
        keys.forget(&keys.devices().unwrap()[0].id).unwrap();
        assert!(matches!(next(), News::Unpaired(why) if why.contains("not paired")));
    }
}
