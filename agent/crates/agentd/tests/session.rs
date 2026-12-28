use agentd::{Daemon, Parts, config::Session};
use dome_agent::Scripted;
use dome_core::*;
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
    unsafe {
        std::env::set_var("HOME", h);
        std::env::set_var("XDG_STATE_HOME", h.join(".local/state"));
        std::env::set_var("XDG_CONFIG_HOME", h.join(".config"));
        std::env::set_var("XDG_DATA_HOME", h.join(".local/share"));
    }
    let model = Arc::new(Scripted(Mutex::new(vec![
        call("bash", json!({"command":"echo hello"})),
        call("say", json!({"text":"It says hello."})),
        call("bash", json!({"command":"touch made.txt","change":true})),
        say("Done."),
        call("bash", json!({"command":"touch nope.txt","change":true})),
        call("memory", json!({"do":"save","kind":"skill","title":"move pdfs","body":"move $DOWNLOAD/*.pdf to $DOCUMENTS/PDFs"})),
        say("done"),
    ])));
    let mem = dome_memory::Store::ram();
    let d = Daemon::new(Session { idle_secs: 1, ..Default::default() },
        Parts { budget: Default::default(), model, tools: registry(), mem: mem.clone(), screen: None, input: None, screens: vec![Rect { x: 0, y: 0, w: 1920, h: 1080 }] });
    let sock = h.join("agent.sock");
    let server = tokio::spawn(agentd::serve(d.clone(), tokio::net::UnixListener::bind(&sock).unwrap()));

    let mut ui = tokio::io::BufReader::new(tokio::net::UnixStream::connect(&sock).await.unwrap());
    { use tokio::io::AsyncWriteExt; ui.get_mut().write_all(b"{\"sub\":true}\n").await.unwrap(); }
    tokio::time::sleep(Duration::from_millis(50)).await;

    for (line, want) in [("{\"plan\":true}\n", vec![r#""ev":"open","url":"https://auth.openai.com/"#, r#""plan":"waiting""#]), ("{\"plan\":false}\n", vec![r#""plan":"out""#])] {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        ui.get_mut().write_all(line.as_bytes()).await.unwrap();
        let mut seen = String::new();
        while !want.iter().all(|w| seen.contains(w)) { tokio::time::timeout(Duration::from_secs(5), ui.read_line(&mut seen)).await.expect(want[0]).unwrap(); }
    }

    let ask = |t: &'static str, yes: bool| { let sock = sock.clone(); async move {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let r = lupa::ask(&sock, t, Some(dome_core::home()), &mut out, &mut err, &mut |_| yes).await.unwrap();
        (r, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }};

    let (r, out, err) = ask("say hello", true).await;
    assert_eq!(r, "It says hello.");
    assert!(out.contains("It says hello.") && err.contains("echo hello"), "streamed reply and status: {out} / {err}");

    let (_, _, err) = ask("make a file", true).await;
    assert!(err.contains("touch made.txt"), "{err}");
    assert!(h.join("made.txt").exists(), "typed yes ran the confirm tool");
    ask("make another", false).await;
    assert!(!h.join("nope.txt").exists(), "typed no cancelled it");

    ask("learn this", true).await;
    { use tokio::io::AsyncWriteExt; ui.get_mut().write_all(b"{\"new\":true}\n").await.unwrap(); }
    let mut seen = String::new();
    { use tokio::io::AsyncBufReadExt;
      let mut l = String::new();
      while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(100), ui.read_line(&mut l)).await { if n == 0 { break } seen.push_str(&l); l.clear(); } }
    assert!(seen.contains(r#""ev":"state","s":"thinking""#) && seen.contains(r#""ev":"confirm""#), "{seen}");
    assert!(seen.trim_end().ends_with(r#""turns":[]}"#), "a new talk starts empty: {seen}");

    tokio::time::timeout(Duration::from_secs(10), server).await.expect("session closed when idle").unwrap();
    assert_eq!(mem.search("pdfs", dome_memory::Find { kinds: &["skill"], limit: 3, ..Default::default() }).await.unwrap()[0].title, "move pdfs");
}
