mod bench;

use bench::{App, Bench};
use dome_remote::{keys::Keys, net};
use iroh::SecretKey;
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, net::UnixListener};

#[tokio::test]
async fn strangers_get_nothing_and_a_code_works_once() {
    let mut b = Bench::new().await;
    let me = SecretKey::generate();
    for first in [json!({"v": 1}), json!({"v": 1, "key": "00"}), json!({"sub": true}), json!({"v": 1, "pair": {"code": "AAAA-AAAA", "name": "x"}})] {
        let mut app = App::new(b.pc.clone(), &me, first).await;
        assert!(app.next().await.unwrap()["error"].is_string());
        assert_eq!(app.next().await, None);
    }
    assert!(b.agent.try_recv().is_err(), "nothing reached Lupa");
    let code = b.keys().code().unwrap();
    b.keys().pair(&code, "one", &me.public().to_string(), None).unwrap();
    assert!(b.keys().pair(&code, "two", "cd", None).is_err());
    assert_eq!(App::new(b.pc.clone(), &me, json!({"v": 1})).await.next().await.unwrap()["hello"]["computer"], "Home");
    let mut other = App::new(b.pc.clone(), &SecretKey::generate(), json!({"v": 1})).await;
    assert!(other.next().await.unwrap()["error"].is_string(), "the key of the connection counts, not what is said");
    let list = b.dir.path().join("keys/devices.json");
    assert_eq!(std::fs::metadata(&list).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(!std::fs::read_to_string(b.dir.path().join("keys/devices.json")).unwrap().contains(&code));
}

#[tokio::test]
async fn another_version_is_told_plainly() {
    let mut b = Bench::new().await;
    let (_, me) = b.paired().await;
    for (v, who) in [(json!(2), "Update dome on this computer"), (json!(0), "Update the Dome app"), (Value::Null, "Update the Dome app")] {
        let e = App::new(b.pc.clone(), &me, json!({"v": v})).await.next().await.unwrap()["error"].as_str().unwrap().to_string();
        assert!(e.starts_with(who), "{e}");
    }
}

#[tokio::test]
async fn sessions_say_who_is_here_and_how() {
    let mut b = Bench::new().await;
    let (app, _) = b.paired().await;
    let mut seen = b.sessions.subscribe();
    let now = seen.wait_for(|s| s.iter().any(|s| s.direct)).await.unwrap().clone();
    assert_eq!((now.len(), now[0].name.as_str()), (1, "laptop"));
    app.line.as_ref().unwrap().0.close(0u32.into(), b"");
    tokio::time::timeout(Duration::from_secs(5), seen.wait_for(|s| s.is_empty())).await.unwrap().unwrap();
}

#[test]
fn an_old_computer_keeps_its_place_when_it_pairs_again() {
    let dir = tempfile::tempdir().unwrap();
    let k = Keys::new(dir.path().into());
    let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    std::fs::write(dir.path().join("devices.json"), json!([{"id": "aa", "name": "old", "hash": hash, "added": 1}]).to_string()).unwrap();
    assert!(k.open("").is_err() && k.open("abc").is_err(), "an old key opens nothing");
    let d = k.pair(&k.code().unwrap(), "laptop", "ab", Some("abc")).unwrap();
    assert_eq!((d.id.as_str(), d.rights.preset(), k.devices().unwrap().len()), ("aa", "view", 1));
    k.allow("aa", dome_remote::rights::Rights::all()).unwrap();
    let again = k.pair(&k.code().unwrap(), "laptop", "ab", None).unwrap();
    assert_eq!((again.rights.preset(), k.devices().unwrap().len()), ("view", 1), "pairing again starts with looking only");
}

#[test]
fn a_link_is_ready_at_once_and_reads_back() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (net::identity(dir.path()).unwrap(), net::identity(dir.path()).unwrap());
    assert_eq!(first.public(), second.public(), "the key never changes");
    assert_eq!(std::fs::metadata(dir.path().join("identity")).unwrap().permissions().mode() & 0o777, 0o600);
    let start = std::time::Instant::now();
    let link = net::link(dir.path()).unwrap();
    assert!(start.elapsed() < Duration::from_millis(100), "{:?}", start.elapsed());
    let (pc, code) = net::read_link(&format!("  {link}\n")).unwrap();
    assert_eq!(pc, first.public());
    Keys::new(dir.path().into()).pair(&code, "x", "ab", None).unwrap();
    for bad in ["", "dome://", "dome://zz/AAAA-AAAA", "https://a/b", &link.replace("dome://", "http://"), &format!("dome://{}/", first.public())] { assert!(net::read_link(bad).is_none(), "{bad}") }
    std::fs::write(dir.path().join("identity"), "short").unwrap();
    assert!(net::identity(dir.path()).is_err(), "a damaged identity is never replaced in silence");
}

#[test]
fn a_code_dies_after_five_wrong_tries_or_in_time() {
    let dir = tempfile::tempdir().unwrap();
    let k = Keys::new(dir.path().into());
    let code = k.code().unwrap();
    for _ in 0..5 { assert_eq!(k.pair("0000-0000", "x", "ab", None).unwrap_err().to_string(), "wrong code"); }
    assert_eq!(k.pair(&code, "x", "ab", None).unwrap_err().to_string(), "no code is open");
    let late = k.code_for(0).unwrap();
    assert_eq!(k.pair(&late, "x", "ab", None).unwrap_err().to_string(), "no code is open");
    std::fs::write(dir.path().join("devices.json"), "{").unwrap();
    let code = k.code().unwrap();
    assert!(k.pair(&code, "x", "ab", None).is_err() && k.open("").is_err(), "a damaged list lets nobody in");
    assert_eq!(std::fs::read_to_string(dir.path().join("devices.json")).unwrap(), "{");
}

#[tokio::test]
async fn a_paired_computer_talks_but_only_within_bounds() {
    let mut b = Bench::new().await;
    let (mut app, _) = b.paired().await;
    app.send(json!({"ask": {"text": " hi ", "from": "job", "job": 3, "cwd": "/etc"}})).await;
    assert_eq!(b.agent.recv().await.unwrap(), json!({"ask": {"text": "hi", "from": "shell", "local": false, "answers": true}}));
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
    assert!(App::new(b.pc.clone(), &key, json!({"v": 1})).await.next().await.unwrap()["error"].is_string());
}

#[tokio::test]
async fn a_disconnected_computer_stays_out_until_it_is_let_in() {
    let mut b = Bench::new().await;
    let (mut app, me) = b.paired().await;
    b.keys().stop().unwrap();
    while app.next().await.is_some() {}
    assert!(b.sessions.borrow().is_empty());
    let mut again = App::new(b.pc.clone(), &me, json!({"v": 1})).await;
    assert!(again.next().await.unwrap()["error"].as_str().unwrap().contains("unlock"));
    b.keys().let_in().unwrap();
    let mut again = App::new(b.pc.clone(), &me, json!({"v": 1})).await;
    assert_eq!(again.next().await.unwrap()["hello"]["computer"], "Home");
}

#[tokio::test]
async fn a_session_that_took_the_controls_says_so_until_it_ends() {
    let mut b = Bench::new().await;
    let (mut app, _) = b.paired().await;
    assert!(!b.sessions.borrow()[0].hands);
    app.send(json!({"input": {"take": "DP-1"}})).await;
    let mut seen = b.sessions.subscribe();
    tokio::time::timeout(std::time::Duration::from_secs(5), seen.wait_for(|all| all[0].hands)).await.unwrap().unwrap();
    app.send(json!({"input": null})).await;
    app.send(json!({"ping": true})).await;
    while app.next().await.unwrap().get("pong").is_none() {}
    assert!(b.sessions.borrow()[0].hands);
}

#[tokio::test]
async fn the_computer_remembers_who_was_here_and_what_they_did() {
    let mut b = Bench::new().await;
    let (mut app, _) = b.paired().await;
    app.send(json!({"call": {"n": 1, "name": "end", "args": {"pid": 5, "started": 9, "force": false}}})).await;
    while app.next().await.unwrap()["answer"]["n"] != 1 {}
    app.send(json!({"ask": {"text": "a secret"}})).await;
    app.line.as_ref().unwrap().0.close(0u32.into(), b"");
    let mut seen = b.sessions.subscribe();
    seen.wait_for(|s| s.is_empty()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let d = b.keys().devices().unwrap().remove(0);
    b.keys().forget(&d.id).unwrap();
    let log = b.keys().log().unwrap();
    assert_eq!(log.iter().map(|n| n.what.as_str()).collect::<Vec<_>>(), ["paired", "connected", "got the rights full", "ended", "left", "was removed"]);
    assert!(d.seen > 0 && log.iter().all(|n| n.who == "laptop" && n.at > 0));
}

#[tokio::test]
async fn silent_strangers_leave_no_room_for_more_of_them() {
    let b = Bench::new().await;
    let end = net::bind(SecretKey::generate(), &net::Reach::Near).await.unwrap();
    let mut open = vec![];
    for _ in 0..16 { open.push(end.connect(b.pc.clone(), net::ALPN).await.unwrap()) }
    let late = end.connect(b.pc.clone(), net::ALPN).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), late.closed()).await.expect("no room for a stranger");
    let me = SecretKey::generate();
    b.keys().pair(&b.keys().code().unwrap(), "laptop", &me.public().to_string(), None).unwrap();
    let mut mine = App::new(b.pc.clone(), &me, json!({"v": net::VERSION})).await;
    assert!(mine.next().await.unwrap()["hello"].is_object(), "a paired computer has its own place");
    open.clear();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(end.connect(b.pc.clone(), net::ALPN).await.is_ok());
}

#[tokio::test]
async fn a_message_without_end_is_refused() {
    let b = Bench::new().await;
    let mut app = App::new(b.pc.clone(), &SecretKey::generate(), json!({"v": 1, "key": "x".repeat(8000)})).await;
    assert_eq!(app.next().await.unwrap()["error"], "the message is too long");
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
