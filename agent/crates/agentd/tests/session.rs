use agentd::{Daemon, Parts, config::Session};
use dome_core::{agent::Scripted, *};
use serde_json::json;
use std::{sync::{Arc, Mutex}, time::Duration};

fn call(name: &str, args: serde_json::Value) -> Turn {
    Turn { calls: vec![Call { id: name.into(), name: name.into(), args }], ..Default::default() }
}
fn say(t: &str) -> Turn { Turn { text: t.into(), ..Default::default() } }

#[tokio::test(flavor = "multi_thread")]
async fn v0_session_over_socket() {
    dome_tools::link();
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let bin = h.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("xdg-open"), format!("#!/bin/sh\necho \"$1\" > {}/opened\n", h.display())).unwrap();
    std::process::Command::new("chmod").args(["+x", bin.join("xdg-open").to_str().unwrap()]).status().unwrap();
    unsafe {
        std::env::set_var("HOME", h);
        std::env::set_var("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()));
        std::env::set_var("XDG_STATE_HOME", h.join(".local/state"));
        std::env::set_var("XDG_CONFIG_HOME", h.join(".config"));
        std::env::set_var("XDG_DATA_HOME", h.join(".local/share"));
    }
    for (d, f) in [("Pictures/Screenshots", "old.png"), ("Pictures/Screenshots", "new.png"), ("Downloads", "a.pdf"), ("Downloads", "b.pdf"), ("Downloads", "keep.png")] {
        std::fs::create_dir_all(h.join(d)).unwrap();
        std::fs::write(h.join(d).join(f), f).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }

    let model = Arc::new(Scripted(Mutex::new(vec![
        call("find", json!({"dir":"$PICTURES","name":"*.png","newest":true,"limit":1})),
        call("open", json!({"target":"~/Pictures/Screenshots/new.png"})),
        say("Opened your newest screenshot."),
        call("move", json!({"from":["$DOWNLOAD/*.pdf"],"to":"$DOCUMENTS/PDFs"})),
        say("Moved 2 PDFs."),
        call("undo", json!({})),
        say("Undone."),
        call("bash", json!({"cmd":"touch made.txt"})),
        say("Made it."),
        call("bash", json!({"cmd":"touch nope.txt"})),
        say("Cancelled."),
        call("memory_write", json!({"kind":"skill","title":"move pdfs","body":"move $DOWNLOAD/*.pdf to $DOCUMENTS/PDFs"})),
        say("done"),
    ])));
    let mem = Arc::new(dome_memory::Store::open(h.join(".local/share/dome/memory")).unwrap());
    let d = Daemon::new(Session { idle_secs: 1, ..Default::default() },
        Parts { model, tools: registry(), mem: mem.clone(), screen: None, input: None, screen_rect: Rect { x: 0, y: 0, w: 1920, h: 1080 } });
    let sock = h.join("agent.sock");
    let server = tokio::spawn(agentd::serve(d.clone(), tokio::net::UnixListener::bind(&sock).unwrap()));

    let mut ui = tokio::io::BufReader::new(tokio::net::UnixStream::connect(&sock).await.unwrap());
    { use tokio::io::AsyncWriteExt; ui.get_mut().write_all(b"{\"sub\":true}\n").await.unwrap(); }
    tokio::time::sleep(Duration::from_millis(50)).await;

    let ask = |t: &'static str, yes: bool| { let sock = sock.clone(); async move {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let r = dome_ask::ask(&sock, t, Some(dome_core::home()), &mut out, &mut err, &mut |_| yes).await.unwrap();
        (r, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }};

    let (r, out, err) = ask("open my newest screenshot", true).await;
    assert_eq!(r, "Opened your newest screenshot.");
    assert!(out.contains("Opened your newest") && err.contains("find *.png"), "streamed reply and status: {out} / {err}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(std::fs::read_to_string(h.join("opened")).unwrap().trim().ends_with("Screenshots/new.png"));

    ask("put the PDFs in Downloads into Documents/PDFs", true).await;
    assert!(h.join("Documents/PDFs/a.pdf").exists() && h.join("Downloads/keep.png").exists());
    ask("undo that", true).await;
    assert!(h.join("Downloads/a.pdf").exists() && !h.join("Documents").exists());

    let (_, _, err) = ask("make a file", true).await;
    assert!(err.contains("touch made.txt"), "{err}");
    assert!(h.join("made.txt").exists(), "typed yes ran the confirm tool");
    ask("make another", false).await;
    assert!(!h.join("nope.txt").exists(), "typed no cancelled it");

    let mut seen = String::new();
    { use tokio::io::AsyncBufReadExt;
      let mut l = String::new();
      while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(100), ui.read_line(&mut l)).await { if n == 0 { break } seen.push_str(&l); l.clear(); } }
    assert!(seen.contains(r#""ev":"state","s":"thinking""#) && seen.contains(r#""ev":"confirm""#), "{seen}");

    tokio::time::timeout(Duration::from_secs(10), server).await.expect("session closed when idle").unwrap();
    assert_eq!(mem.search("pdfs", None, 3)[0].title, "move pdfs");
}
