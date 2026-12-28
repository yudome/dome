#![allow(dead_code)]
use dome_remote::{Gate, keys::Keys, net::{self, Reach}, rights::{Preset, Rights}, serve};
use iroh::{Endpoint, EndpointAddr, SecretKey, endpoint::Connection};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader}, net::UnixListener, sync::mpsc};

pub struct App { inbox: net::Inbox<Box<dyn AsyncRead + Unpin + Send>>, w: Box<dyn AsyncWrite + Unpin + Send>, pub line: Option<(Connection, Endpoint)> }
impl App {
    pub async fn new(to: EndpointAddr, me: &SecretKey, first: Value) -> Self {
        let end = net::bind(me.clone(), &Reach::Near).await.unwrap();
        let line = end.connect(to, net::ALPN).await.unwrap();
        let (w, r) = line.open_bi().await.unwrap();
        let mut a = App { inbox: net::Inbox::new(Box::new(r), 16 << 20), w: Box::new(w), line: Some((line, end)) };
        a.send(first).await;
        a
    }
    pub async fn send(&mut self, v: Value) { self.w.write_all(format!("{v}\n").as_bytes()).await.unwrap() }
    pub async fn wait(&mut self) -> Option<Value> { self.inbox.next().await.ok().flatten() }
    pub async fn next(&mut self) -> Option<Value> { tokio::time::timeout(Duration::from_secs(5), self.inbox.next()).await.expect("an answer").ok().flatten() }
}

pub fn fake(sock: &Path, answer: impl Fn(&Value) -> Option<Value> + Send + Sync + 'static) -> mpsc::UnboundedReceiver<Value> {
    let (tx, rx) = mpsc::unbounded_channel();
    let (l, answer) = (UnixListener::bind(sock).unwrap(), Arc::new(answer));
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let (tx, answer) = (tx.clone(), answer.clone());
            tokio::spawn(async move {
                let (r, mut w) = s.into_split();
                let mut lines = BufReader::new(r).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let v: Value = serde_json::from_str(&l).unwrap();
                    if let Some(a) = answer(&v) { if a.is_null() { tx.send(v).unwrap(); return } w.write_all(format!("{a}\n").as_bytes()).await.unwrap() }
                    tx.send(v).unwrap();
                }
            });
        }
    });
    rx
}

pub struct Bench { pub alert: Arc<std::sync::atomic::AtomicBool>, gate: Arc<Gate>, pub dir: tempfile::TempDir, pub pc: EndpointAddr, pub sessions: tokio::sync::watch::Sender<Vec<dome_remote::Session>>, pub agent: mpsc::UnboundedReceiver<Value>, pub daemon: mpsc::UnboundedReceiver<Value> }
impl Bench {
    pub async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (a, d) = (dir.path().join("a.sock"), dir.path().join("d.sock"));
        let agent = fake(&a, |v| if v.get("stop").is_some() { Some(Value::Null) } else { v.get("sub").map(|_| json!({"ev": "session", "session": "1", "turns": []})) });
        let alert = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let on = alert.clone();
        let daemon = fake(&d, move |v| Some(if v["call"]["target"] == "files" && v["call"]["method"] == "plan" { json!({"ok": true, "result": {"plan": 7}}) } else if v["call"]["method"] == "place" { let p = &v["call"]["args"]["path"]; if p.as_str().unwrap().contains("private") { json!({"ok": false, "error": "Protected"}) } else { json!({"ok": true, "result": {"path": p}}) } } else if v["call"]["method"] == "alerts" && on.load(std::sync::atomic::Ordering::Relaxed) { json!({"ok": true, "result": [{"id": "disk /", "at": 5, "text": "The disk / is 96% full."}, {"id": "disk /", "at": 5, "text": "again"}]}) } else { json!({"ok": true, "result": {"rows": [1]}}) }));
        let end = net::bind(SecretKey::generate(), &Reach::Near).await.unwrap();
        let pc = end.addr();
        let sessions = tokio::sync::watch::Sender::default();
        let gate = Arc::new(Gate { keys: Keys::new(dir.path().join("keys")), agent: a, daemon: yudae_client::Client::new(d), name: "Home".into(), screen: dir.path().join("screen"), sessions: sessions.clone(), shells: Default::default() });
        tokio::spawn(serve(gate.clone(), end));
        Bench { alert, gate, dir, pc, sessions, agent, daemon }
    }
    pub fn keys(&self) -> Keys { Keys::new(self.dir.path().join("keys")) }
    pub async fn paired(&mut self) -> (App, SecretKey) {
        let code = self.keys().code().unwrap();
        let me = SecretKey::generate();
        let mut app = App::new(self.pc.clone(), &me, json!({"v": 1, "pair": {"code": code.to_lowercase(), "name": "laptop"}})).await;
        let hello = app.next().await.unwrap()["hello"].clone();
        assert_eq!(hello["computer"], "Home");
        assert_eq!(hello["rights"]["preset"], "view");
        self.keys().allow(hello["id"].as_str().unwrap(), Preset::Full.rights()).unwrap();
        assert_eq!(app.next().await.unwrap()["rights"]["preset"], "full");
        assert_eq!(app.next().await.unwrap()["agent"]["ev"], "session");
        assert_eq!(self.agent.recv().await.unwrap(), json!({"sub": true}));
        (app, me)
    }
    pub async fn here(&self) -> App {
        let ((mine, theirs), gate) = (tokio::io::duplex(1 << 20), self.gate.clone());
        tokio::spawn(async move { let (r, w) = tokio::io::split(theirs); let _ = gate.here(r, w).await; });
        let (r, w) = tokio::io::split(mine);
        let mut app = App { inbox: net::Inbox::new(Box::new(r), 16 << 20), w: Box::new(w), line: None };
        assert_eq!(app.next().await.unwrap()["hello"]["rights"]["preset"], "full");
        app
    }
    pub async fn with(&mut self, rights: Rights) -> App {
        for d in self.keys().devices().unwrap() { self.keys().forget(&d.id).unwrap(); }
        let me = SecretKey::generate();
        let d = self.keys().pair(&self.keys().code().unwrap(), "laptop", &me.public().to_string(), None).unwrap();
        self.keys().allow(&d.id, rights).unwrap();
        let mut app = App::new(self.pc.clone(), &me, json!({"v": 1})).await;
        assert_eq!(app.next().await.unwrap()["hello"]["rights"]["preset"], rights.preset());
        app
    }
}
