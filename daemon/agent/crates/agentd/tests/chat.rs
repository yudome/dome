use agentd::{Daemon, Parts, config::Session};
use dome_core::*;
use serde_json::{Value, json};
use std::{sync::{Arc, Mutex}, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines}, net::{UnixListener, UnixStream, unix::{OwnedReadHalf, OwnedWriteHalf}}};

struct Fake(Mutex<Vec<Option<Turn>>>);
impl Model for Fake {
    fn turn<'a>(&'a self, _: &'a str, _: &'a [Msg], _: &'a [Spec], on_text: &'a (dyn Fn(&str) + Sync)) -> futures::future::BoxFuture<'a, Result<Turn>> {
        Box::pin(async move {
            let next = self.0.lock().unwrap().remove(0);
            match next { Some(t) => { if !t.text.is_empty() { on_text(&t.text) } Ok(t) } None => std::future::pending().await }
        })
    }
}

struct Peer(Lines<BufReader<OwnedReadHalf>>, OwnedWriteHalf);
impl Peer {
    async fn new(sock: &std::path::Path) -> Self {
        let (r, w) = UnixStream::connect(sock).await.unwrap().into_split();
        let mut p = Peer(BufReader::new(r).lines(), w);
        p.send(json!({"sub": true})).await;
        p
    }
    async fn send(&mut self, v: Value) { self.1.write_all(format!("{v}\n").as_bytes()).await.unwrap() }
    async fn until(&mut self, ev: &str) -> (Value, Vec<Value>) {
        let mut seen = vec![];
        loop {
            let l = tokio::time::timeout(Duration::from_secs(5), self.0.next_line()).await.expect(ev).unwrap().expect("open");
            let v: Value = serde_json::from_str(&l).unwrap();
            if v["ev"] == ev { return (v, seen) }
            seen.push(v);
        }
    }
}

fn say(t: &str) -> Option<Turn> { Some(Turn { calls: vec![Call { id: "s".into(), name: "say".into(), args: json!({"text": t, "about": "asked_for"}) }], ..Default::default() }) }

#[tokio::test(flavor = "multi_thread")]
async fn shell_peer_chats_cancels_confirms_and_resyncs() {
    dome_tools::link();
    let dir = tempfile::tempdir().unwrap();
    let bash = Some(Turn { calls: vec![Call { id: "1".into(), name: "bash".into(), args: json!({"command": "touch nope", "change": true}) }], ..Default::default() });
    let model = Arc::new(Fake(Mutex::new(vec![say("Hello."), None, bash, say("Left it.")])));
    let d = Daemon::new(Session { idle_secs: 60, ..Default::default() }, Parts { budget: Default::default(), model, tools: registry(),
        mem: dome_memory::Store::ram(), screen: None, input: None, screens: vec![Rect { x: 0, y: 0, w: 1920, h: 1080 }] });
    let sock = dir.path().join("agent.sock");
    tokio::spawn(agentd::serve(d, UnixListener::bind(&sock).unwrap()));
    let mut p = Peer::new(&sock).await;
    let (hello, _) = p.until("session").await;
    assert_eq!(hello["turns"], json!([]));

    p.send(json!({"ask": {"text": "hi", "from": "shell"}})).await;
    let (end, seen) = p.until("end").await;
    assert_eq!((&end["id"], &end["end"], &end["text"]), (&json!(1), &json!("completed"), &json!("Hello.")));
    assert_eq!(seen.iter().filter(|v| v["ev"] == "reply" && v["text"] == "Hello.").count(), 1, "a subscribed peer gets each reply once");
    assert_eq!(seen.iter().find(|v| v["ev"] == "ask").unwrap()["from"], "shell");

    p.send(json!({"ask": {"text": "think forever", "from": "voice"}})).await;
    p.until("ask").await;
    while p.until("state").await.0["s"] != "thinking" {}
    p.send(json!({"ask": {"text": "queued", "from": "shell"}})).await;
    p.until("ask").await;
    p.send(json!({"stop": true})).await;
    assert_eq!(p.until("end").await.0["end"], "cancelled");
    assert_eq!(p.until("end").await.0["end"], "cancelled", "stop also drops what was queued behind it");

    p.send(json!({"ask": {"text": "make a file", "from": "shell", "cwd": dir.path()}})).await;
    let (c, _) = p.until("confirm").await;
    let mut other = Peer::new(&sock).await;
    let (shown, before) = other.until("confirm").await;
    assert_eq!((&shown, before.len()), (&c, 3), "a question that waits is shown to who comes later");
    p.send(json!({"confirm": {"id": c["id"], "yes": false}})).await;
    assert_eq!(p.until("answered").await.0["yes"], false);
    p.until("end").await;
    assert!(!dir.path().join("nope").exists());

    let mut late = Peer::new(&sock).await;
    let (again, _) = late.until("session").await;
    assert_eq!(again["session"], hello["session"]);
    assert_eq!(again["turns"].as_array().unwrap().len(), 4);
    assert_eq!(again["turns"][1]["from"], "voice");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_from_the_terminal_comes_back_for_the_shell_after_a_restart() {
    dome_tools::link();
    let dir = tempfile::tempdir().unwrap();
    let ask = Turn { calls: vec![Call { id: "1".into(), name: "ask".into(), args: json!({"question": "Send it to Ana?"}) }], ..Default::default() };
    let d = Daemon::new(Session { idle_secs: 60, ..Default::default() }, Parts { budget: Default::default(), model: Arc::new(Fake(Mutex::new(vec![say("Sent.")]))), tools: registry(),
        mem: dome_memory::Store::ram(), screen: None, input: None, screens: vec![Rect { x: 0, y: 0, w: 1920, h: 1080 }] });
    let parked = agentd::park::Parked { at: 0, ask: Ask { text: "send it".into(), from: Front::Cli, cwd: None, local: false, answers: true }, task: "s1/1".into(), row: 1, tried: false,
        work: vec![Msg::User("send it".into())], left: Some(ask), log: Default::default() };
    let sock = dir.path().join("agent.sock");
    tokio::spawn(agentd::serve(d.clone(), UnixListener::bind(&sock).unwrap()));
    let going = tokio::spawn(async move { d.go_on(parked).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut p = Peer::new(&sock).await;
    let (c, _) = p.until("confirm").await;
    assert_eq!((&c["q"], &c["from"]), (&json!("Send it to Ana?"), &json!("shell")));
    p.send(json!({"confirm": {"id": c["id"], "yes": true}})).await;
    p.until("answered").await;
    assert_eq!(going.await.unwrap().unwrap(), "Sent.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_planned_job_waits_for_a_yes_and_one_yes_ends_it() {
    dome_tools::link();
    let dir = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("XDG_STATE_HOME", dir.path()) }
    let send = || Some(Turn { calls: vec![Call { id: "1".into(), name: "ask".into(), args: json!({"question": "Send it to Ana?"}) }], ..Default::default() });
    let said = vec![send(), say("Which one?"), send(), say("Sent."), send(), send(), say("Hello."), say("What?")];
    let d = Daemon::new(Session { idle_secs: 60, ..Default::default() }, Parts { budget: Default::default(), model: Arc::new(Fake(Mutex::new(said))), tools: registry(),
        mem: dome_memory::Store::ram(), screen: None, input: None, screens: vec![Rect { x: 0, y: 0, w: 1920, h: 1080 }] });
    let sock = dir.path().join("agent.sock");
    tokio::spawn(agentd::serve(d.clone(), UnixListener::bind(&sock).unwrap()));
    let mut p = Peer::new(&sock).await;
    let kept = |n: u64| dome_tools::jobs::waiting(&state_dir(), n);
    let job = |n: u64| json!({"ask": {"text": "write to Ana", "from": "job", "job": n}});
    let talk = |t: &str| json!({"ask": {"text": t, "from": "shell"}});

    p.send(job(7)).await;
    p.until("end").await;
    p.send(json!({"ask": {"text": "yes", "from": "shell", "answers": false}})).await;
    assert_eq!(p.until("end").await.0["text"], "Which one?");
    assert!(kept(7).exists(), "a yes from a computer that may not answer does not count");

    p.send(job(7)).await;
    let (end, before) = p.until("end").await;
    assert!(end["end"] == "partial" && end["text"].as_str().unwrap().contains("Send it to Ana?"), "{end}");
    assert!(!before.iter().any(|e| e["ev"] == "confirm") && kept(7).exists(), "nobody is asked, the place is kept");
    p.send(talk("yes")).await;
    let (end, before) = p.until("end").await;
    assert!(end["end"] == "completed" && end["text"] == "Sent." && !before.iter().any(|e| e["ev"] == "confirm"), "one yes is enough: {end} {before:?}");
    assert!(!kept(7).exists());

    p.send(job(7)).await;
    p.until("end").await;
    p.send(talk("no")).await;
    assert_eq!(p.until("end").await.0["end"], "completed");
    assert!(!kept(7).exists(), "a no forgets it");

    p.send(job(8)).await;
    p.until("end").await;
    p.send(talk("tell me a joke")).await;
    assert_eq!(p.until("end").await.0["text"], "Hello.");
    p.send(talk("yes")).await;
    p.until("end").await;
    assert!(kept(8).exists(), "a yes to something else never starts it");
}
