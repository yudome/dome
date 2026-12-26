use lupa_server::{Gate, keys::Keys, serve};
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, path::Path, sync::Arc, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines}, net::{TcpListener, TcpStream, UnixListener, tcp::{OwnedReadHalf, OwnedWriteHalf}}, sync::mpsc};

struct App(Lines<BufReader<OwnedReadHalf>>, OwnedWriteHalf);
impl App {
    async fn new(port: u16, first: Value) -> Self {
        let (r, w) = TcpStream::connect(("127.0.0.1", port)).await.unwrap().into_split();
        let mut a = App(BufReader::new(r).lines(), w);
        a.send(first).await;
        a
    }
    async fn send(&mut self, v: Value) { self.1.write_all(format!("{v}\n").as_bytes()).await.unwrap() }
    async fn next(&mut self) -> Option<Value> {
        let l = tokio::time::timeout(Duration::from_secs(5), self.0.next_line()).await.expect("an answer").ok().flatten()?;
        Some(serde_json::from_str(&l).unwrap())
    }
}

fn fake(sock: &Path, answer: impl Fn(&Value) -> Option<Value> + Send + Sync + 'static) -> mpsc::UnboundedReceiver<Value> {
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

struct Bench { dir: tempfile::TempDir, port: u16, agent: mpsc::UnboundedReceiver<Value>, daemon: mpsc::UnboundedReceiver<Value> }
impl Bench {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (a, d) = (dir.path().join("a.sock"), dir.path().join("d.sock"));
        let agent = fake(&a, |v| if v.get("stop").is_some() { Some(Value::Null) } else { v.get("sub").map(|_| json!({"ev": "session", "session": "1", "turns": []})) });
        let daemon = fake(&d, |_| Some(json!({"ok": true, "result": {"rows": [1]}})));
        let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(serve(Arc::new(Gate { keys: Keys::new(dir.path().join("keys")), agent: a, daemon: yudae_client::Client::new(d), name: "Home".into() }), l));
        Bench { dir, port, agent, daemon }
    }
    fn keys(&self) -> Keys { Keys::new(self.dir.path().join("keys")) }
    async fn paired(&mut self) -> (App, String) {
        let code = self.keys().code().unwrap();
        let mut app = App::new(self.port, json!({"pair": {"code": code.to_lowercase(), "name": "laptop"}})).await;
        let hello = app.next().await.unwrap()["hello"].clone();
        assert_eq!(hello["computer"], "Home");
        let key = hello["key"].as_str().unwrap().to_string();
        assert_eq!(app.next().await.unwrap()["agent"]["ev"], "session");
        assert_eq!(self.agent.recv().await.unwrap(), json!({"sub": true}));
        (app, key)
    }
}

#[tokio::test]
async fn strangers_get_nothing_and_a_code_works_once() {
    let mut b = Bench::new().await;
    for first in [json!({"key": ""}), json!({"key": "00"}), json!({"sub": true}), json!({"ask": {"text": "hi"}}), json!({"pair": {"code": "AAAA-AAAA", "name": "x"}})] {
        let mut app = App::new(b.port, first).await;
        assert!(app.next().await.unwrap()["error"].is_string());
        assert_eq!(app.next().await, None);
    }
    assert!(b.agent.try_recv().is_err(), "nothing reached Lupa");
    let code = b.keys().code().unwrap();
    let (_, key) = b.keys().pair(&code, "one").unwrap();
    assert!(b.keys().pair(&code, "two").is_err());
    let mut app = App::new(b.port, json!({"key": key})).await;
    assert!(app.next().await.unwrap()["hello"]["key"].is_null(), "the key is told only once");
    let list = b.dir.path().join("keys/devices.json");
    assert_eq!(std::fs::metadata(&list).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(!std::fs::read_to_string(&list).unwrap().contains(&key));
}

#[test]
fn a_code_dies_after_five_wrong_tries_or_in_time() {
    let dir = tempfile::tempdir().unwrap();
    let k = Keys::new(dir.path().into());
    let code = k.code().unwrap();
    for _ in 0..5 { assert_eq!(k.pair("0000-0000", "x").unwrap_err().to_string(), "wrong code"); }
    assert_eq!(k.pair(&code, "x").unwrap_err().to_string(), "no code is open");
    let late = k.code_for(0).unwrap();
    assert_eq!(k.pair(&late, "x").unwrap_err().to_string(), "no code is open");
    std::fs::write(dir.path().join("devices.json"), "{").unwrap();
    let code = k.code().unwrap();
    assert!(k.pair(&code, "x").is_err() && k.open("").is_err(), "a damaged list lets nobody in");
    assert_eq!(std::fs::read_to_string(dir.path().join("devices.json")).unwrap(), "{");
}

#[tokio::test]
async fn a_paired_computer_talks_but_only_within_bounds() {
    let mut b = Bench::new().await;
    let (mut app, _) = b.paired().await;
    app.send(json!({"ask": {"text": " hi ", "from": "job", "job": 3, "cwd": "/etc"}})).await;
    assert_eq!(b.agent.recv().await.unwrap(), json!({"ask": {"text": "hi", "from": "shell", "local": false}}));
    app.send(json!({"confirm": {"id": 7, "yes": true}})).await;
    assert_eq!(b.agent.recv().await.unwrap(), json!({"confirm": {"id": 7, "yes": true, "text": ""}}));
    for no in [json!({"plan": false}), json!({"load": 3}), json!({"confirm": {"id": 7}}), json!({"ask": {"text": " "}})] {
        app.send(no).await;
        assert!(app.next().await.unwrap()["refused"].is_string());
    }
    app.send(json!({"call": {"n": 1, "name": "shelf", "args": {"tab": "jobs"}}})).await;
    assert_eq!(app.next().await.unwrap(), json!({"answer": {"n": 1, "ok": {"rows": [1]}}}));
    assert_eq!(b.daemon.recv().await.unwrap()["call"], json!({"target": "lupa", "method": "shelf", "args": {"tab": "jobs"}}));
    app.send(json!({"call": {"n": 2, "name": "plan", "args": {"do": "usage"}}})).await;
    assert_eq!(app.next().await.unwrap()["answer"]["error"], "not allowed from here");
    assert!(b.daemon.try_recv().is_err());
    app.send(json!({"call": {"n": 3, "name": "forget", "args": {"id": 4, "ids": [5, 6]}}})).await;
    app.next().await.unwrap();
    assert_eq!(b.daemon.recv().await.unwrap()["call"], json!({"target": "memory", "method": "forget", "args": {"ids": [4]}}));
    app.send(json!({"load": null})).await;
    assert_eq!(b.agent.recv().await.unwrap(), json!({"load": null}));
    app.send(json!({"ping": true})).await;
    assert_eq!(app.next().await.unwrap(), json!({"pong": true}));
}

#[tokio::test]
async fn lupa_may_sleep_and_the_next_message_wakes_her() {
    let mut b = Bench::new().await;
    let (mut app, _) = b.paired().await;
    app.send(json!({"stop": true})).await;
    assert_eq!(b.agent.recv().await.unwrap(), json!({"stop": true}));
    assert_eq!(app.next().await.unwrap(), json!({"agent": {"ev": "state", "s": "closed"}}));
    app.send(json!({"ask": {"text": "hi"}})).await;
    assert_eq!(b.agent.recv().await.unwrap(), json!({"sub": true}));
    assert_eq!(b.agent.recv().await.unwrap()["ask"]["text"], "hi");
    assert_eq!(app.next().await.unwrap()["agent"]["ev"], "session");
}

#[tokio::test]
async fn a_forgotten_computer_is_cut_off_at_once() {
    let mut b = Bench::new().await;
    let (mut app, key) = b.paired().await;
    let id = b.keys().devices().unwrap()[0].id.clone();
    b.keys().forget(&id).unwrap();
    assert_eq!(app.next().await.unwrap()["error"], "this computer is not paired");
    assert_eq!(app.next().await, None);
    assert!(App::new(b.port, json!({"key": key})).await.next().await.unwrap()["error"].is_string());
}

#[tokio::test]
async fn a_message_without_end_is_refused() {
    let b = Bench::new().await;
    let mut app = App::new(b.port, json!({"key": "x".repeat(8000)})).await;
    assert_eq!(app.next().await, None);
}

#[tokio::test]
async fn the_microphone_of_a_paired_computer_is_heard_here() {
    let mut b = Bench::new().await;
    std::fs::remove_file(b.dir.path().join("d.sock")).unwrap();
    let desk = UnixListener::bind(b.dir.path().join("d.sock")).unwrap();
    tokio::spawn(async move {
        let (heard, _) = tokio::sync::watch::channel(json!({"id": 0, "state": "off", "text": "old"}));
        while let Ok((s, _)) = desk.accept().await {
            let (heard, (r, mut w)) = (heard.clone(), s.into_split());
            tokio::spawn(async move {
                let mut lines = BufReader::new(r).lines();
                let v: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
                if v.get("sync").is_some() {
                    let mut now = heard.subscribe();
                    for rev in 1.. {
                        let state = now.borrow_and_update().clone();
                        if w.write_all(format!("{}\n", json!({"rev": rev, "speech": {"remote": state}})).as_bytes()).await.is_err() || now.changed().await.is_err() { return }
                    }
                }
                let a = &v["call"]["args"];
                if a["mode"] == "start" {
                    let mut mic = tokio::net::UnixStream::connect(a["from"].as_str().unwrap()).await.unwrap();
                    let heard = heard.clone();
                    tokio::spawn(async move {
                        let mut raw = [0; 8];
                        tokio::io::AsyncReadExt::read_exact(&mut mic, &mut raw).await.unwrap();
                        assert_eq!(raw, [0.5f32.to_le_bytes(), (-1f32).to_le_bytes()].concat()[..]);
                        heard.send_replace(json!({"id": 9, "state": "on", "text": "sort my"}));
                    });
                } else { heard.send_replace(json!({"id": 9, "state": "done", "text": "Sort my files."})); }
                w.write_all(format!("{}\n", json!({"ok": true, "result": {"id": 9}})).as_bytes()).await.unwrap();
            });
        }
    });
    let (mut app, _) = b.paired().await;
    app.send(json!({"mic": "start"})).await;
    app.send(json!({"mic": {"pcm": "AEAAgA=="}})).await;
    assert_eq!(app.next().await.unwrap(), json!({"mic": {"state": "on", "text": "sort my"}}));
    app.send(json!({"mic": "stop"})).await;
    assert_eq!(app.next().await.unwrap(), json!({"mic": {"state": "done", "text": "Sort my files."}}));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!std::fs::read_dir(b.dir.path()).unwrap().any(|f| f.unwrap().file_name().to_string_lossy().starts_with("lupa-mic")));
}
