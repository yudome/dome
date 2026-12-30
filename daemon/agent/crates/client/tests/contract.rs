use serde_json::{Value, json};
use std::{path::Path, sync::{Arc, atomic::{AtomicUsize, Ordering}}, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, net::{UnixListener, unix::OwnedWriteHalf}};
use yudae_client::{Catalog, Client, Error, Op, Prepared, Reply};

const WIRE: &str = include_str!("../../../../../daemon/src/core/fixtures/catalog.json");

fn catalog() -> Catalog { Catalog::parse(&serde_json::from_str(WIRE).unwrap()).unwrap() }

fn serve<F: Fn(usize, String) -> Vec<String> + Send + Sync + 'static>(sock: &Path, f: F) -> Arc<AtomicUsize> {
    let (l, n, f) = (UnixListener::bind(sock).unwrap(), Arc::new(AtomicUsize::new(0)), Arc::new(f));
    let count = n.clone();
    tokio::spawn(async move { loop {
        let (r, mut w) = l.accept().await.unwrap().0.into_split();
        let (f, count) = (f.clone(), count.clone());
        tokio::spawn(async move {
            let mut lines = BufReader::new(r).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                let out = f(count.fetch_add(1, Ordering::SeqCst), l);
                if out.iter().any(|o| o == "hangup") { return }
                for o in out { put(&mut w, &o).await }
            }
        });
    }});
    n
}
async fn put(w: &mut OwnedWriteHalf, s: &str) { let _ = w.write_all(format!("{s}\n").as_bytes()).await; }

fn client(sock: &Path) -> Client { Client { connect: Duration::from_millis(300), answer: Duration::from_millis(300), ..Client::new(sock.into()) } }

#[test]
fn reads_every_form_the_daemon_writes() {
    let c = catalog();
    assert!(c.rejected.is_empty(), "{:?}", c.rejected);
    assert!(!c.commands.contains_key("disk.secret"), "hidden stays hidden");
    let ok = |n: &str, v: Value| c.commands[n].check(&v).is_ok();
    assert!(ok("disk.search", json!({"query":"a"})));
    for bad in [json!({}), json!({"query":1}), json!({"query":"a","extra":1}), json!("a"), json!(null)] { assert!(!ok("disk.search", bad)) }
    assert!(ok("disk.bounds", json!({"steps":0,"least":1,"most":0.5})));
    assert!(ok("disk.bounds", json!({"steps":200,"least":9,"most":-1,"level":1})));
    for bad in [json!({"steps":201,"least":1,"most":0}), json!({"steps":1.5,"least":1,"most":0}), json!({"steps":1,"least":0,"most":0}),
        json!({"steps":1,"least":1,"most":0.6}), json!({"steps":1,"least":1,"most":0,"level":2})] { assert!(!ok("disk.bounds", bad)) }
    assert!(ok("disk.shapes", json!({"layout":{},"value":[1]})));
    assert!(!ok("disk.shapes", json!({"layout":[],"value":1})) && !ok("disk.shapes", json!({"layout":{},"value":null})));
    let dns = &c.commands["disk.dns"];
    assert!(dns.check(&json!({"action":"show","mode":"b"})).is_ok() && dns.check(&json!({"action":"drop"})).is_err());
    assert!(!dns.needs_confirm(&json!({"action":"show"})) && dns.needs_confirm(&json!({"action":"set"})) && dns.needs_confirm(&json!({})));
    assert!(c.commands["disk.clean"].wants_flag() && c.commands["disk.clean"].help()["args"].get("confirm").is_none());
}

#[test]
fn unclear_permissions_make_a_command_unavailable() {
    let e = |args: Value, safety: Value, hidden: Value| json!({"name":"a.b","summary":"","args":args,"safety":safety,"hidden":hidden});
    for bad in [e(json!({}), json!("maybe"), json!(false)), e(json!({}), json!(null), json!(false)), e(json!({}), json!("safe"), json!(null)),
        e(json!({"x":"text"}), json!("safe"), json!(false)), e(json!({"x":"string:a=ask"}), json!("safe"), json!(false)),
        e(json!({"x":"integer:1-2"}), json!("safe"), json!(false)), e(json!({"x":"boolean:yes"}), json!("safe"), json!(false))] {
        let c = Catalog::parse(&json!([bad])).unwrap();
        assert!(c.commands.is_empty() && c.rejected.contains_key("a.b"));
    }
    assert!(Catalog::parse(&json!({"commands":[]})).is_err());
}

#[tokio::test]
async fn sends_the_documented_requests_past_unrelated_traffic() {
    let d = tempfile::tempdir().unwrap();
    let sock = d.path().join("s");
    serve(&sock, |n, l| {
        let noise = [r#"{"rev":1,"ts":1,"disk":{}}"#, r#"{"rev":2,"ts":2,"t":"delta","base":1,"disk":{}}"#, r#"{"t":"gaze","x":0.5,"y":0.1}"#].map(String::from);
        let v: Value = serde_json::from_str(&l).unwrap();
        let reply = if n == 0 {
            assert_eq!(v, json!({"call":{"target":"daemon","method":"commands","args":{}}}));
            format!("{{\"ok\":true,\"result\":{}}}", WIRE.trim())
        } else {
            assert_eq!(v["call"]["target"], "disk");
            match v["call"]["method"].as_str().unwrap() { "search" => r#"{"ok":true,"result":["report.pdf"]}"#, "shapes" => r#"{"ok":true,"result":{}}"#, _ => r#"{"ok":false,"error":"Busy"}"# }.into()
        };
        noise.into_iter().chain([reply]).collect()
    });
    let c = client(&sock);
    let cat = c.commands().await.unwrap();
    let call = async |n: &str, v: Value| c.call(&cat.commands[n], &v).await;
    assert_eq!(call("disk.search", json!({"query":"report"})).await, Ok(Reply::Value(json!(["report.pdf"]))));
    assert_eq!(call("disk.shapes", json!({"layout":{},"value":1})).await, Ok(Reply::Acknowledged));
    assert_eq!(call("disk.clean", json!({"paths":[],"confirm":true})).await, Err(Error::Refused("Busy".into())));
    assert!(matches!(call("disk.search", json!({})).await, Err(Error::Invalid(_))));
}

#[tokio::test]
async fn an_uncertain_mutation_is_sent_once() {
    for answer in [vec![], vec!["hangup".to_string()], vec!["not json".to_string()], vec![r#"{"ok":"yes"}"#.to_string()]] {
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join("s");
        let sent = serve(&sock, move |_, _| answer.clone());
        let r = client(&sock).call(&catalog().commands["disk.clean"], &json!({"paths":["a"],"confirm":true})).await;
        assert!(matches!(r, Err(Error::Unknown(_))), "{r:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(sent.load(Ordering::SeqCst), 1);
    }
    let d = tempfile::tempdir().unwrap();
    assert!(matches!(client(&d.path().join("none")).commands().await, Err(Error::Unavailable(_))));
}

#[tokio::test]
async fn a_lost_answer_is_asked_for_again_under_the_same_id() {
    let d = tempfile::tempdir().unwrap();
    let sock = d.path().join("s");
    let ids = Arc::new(std::sync::Mutex::new(vec![]));
    let log = ids.clone();
    serve(&sock, move |n, l| {
        log.lock().unwrap().push(serde_json::from_str::<Value>(&l).unwrap()["call"]["op"]["id"].clone());
        if n == 0 { vec!["hangup".into()] } else { vec![r#"{"ok":true,"result":{"freed":3}}"#.into()] }
    });
    let op = |id: &str| Op { id: id.into(), task: "s/1".into(), at: Prepared { target: "host".into(), generation: 1, confirm: true, reads: false, blocked: "".into() }, confirmed_ms: 1 };
    let (cat, args) = (catalog(), json!({"paths":["a"],"confirm":true}));
    let r = client(&sock).act(&cat.commands["disk.clean"], &args, &op("s/1/9")).await;
    assert_eq!(r, Ok(Reply::Value(json!({"freed":3}))));
    assert_eq!(*ids.lock().unwrap(), ["s/1/9", "s/1/9"]);

    let silent = d.path().join("t");
    let sent = serve(&silent, |_, _| vec![]);
    let r = client(&silent).act(&cat.commands["disk.clean"], &args, &op("s/1/10")).await;
    assert!(matches!(r, Err(Error::Unknown(_))));
    assert_eq!(sent.load(Ordering::SeqCst), 3, "bounded");
}

#[tokio::test]
async fn a_long_operation_is_waited_for_while_it_runs_and_not_for_ever() {
    let d = tempfile::tempdir().unwrap();
    let op = Op { id: "s/1/1".into(), task: "s/1".into(), at: Prepared { target: "host".into(), generation: 1, confirm: true, reads: false, blocked: "".into() }, confirmed_ms: 1 };
    let (cat, args) = (catalog(), json!({"paths":["a"],"confirm":true}));
    let running = || vec![r#"{"ok":false,"error":"StillRunning"}"#.to_string()];
    let sock = d.path().join("s");
    serve(&sock, move |n, _| if n < 5 { running() } else { vec![r#"{"ok":true,"result":{"freed":3}}"#.into()] });
    assert_eq!(client(&sock).act(&cat.commands["disk.clean"], &args, &op).await, Ok(Reply::Value(json!({"freed":3}))));
    let sock = d.path().join("t");
    serve(&sock, move |_, _| running());
    let short = Client { longest: Duration::from_millis(500), ..client(&sock) };
    assert_eq!(short.act(&cat.commands["disk.clean"], &args, &op).await, Err(Error::Unknown("StillRunning".into())));
}

#[tokio::test]
async fn watch_applies_deltas_and_resyncs_on_a_gap() {
    let d = tempfile::tempdir().unwrap();
    let sock = d.path().join("s");
    let syncs = serve(&sock, |n, l| {
        assert_eq!(serde_json::from_str::<Value>(&l).unwrap(), json!({"sync":true,"delta":true}));
        if n == 0 { [r#"{"rev":4,"ts":1,"t":"delta","base":3,"a":{"n":9}}"#, r#"{"rev":5,"ts":1,"a":{"n":1},"b":{"n":1}}"#,
            r#"{"rev":4,"ts":1,"t":"delta","base":3,"a":{"n":9}}"#, r#"{"rev":7,"ts":1,"t":"delta","base":5,"b":{"n":2}}"#,
            r#"{"t":"part","key":"a","value":{"n":9}}"#, r#"{"rev":12,"ts":1,"t":"delta","base":10,"b":{"n":3}}"#].map(String::from).to_vec() }
        else { vec![r#"{"rev":12,"ts":1,"a":{"n":4},"b":{"n":3}}"#.into()] }
    });
    let mut w = client(&sock).watch().await.unwrap();
    assert_eq!(Value::Object(w.state.clone()), json!({"a":{"n":1},"b":{"n":1}}));
    assert_eq!(w.next().await.unwrap(), ["b"]);
    assert_eq!(w.state["b"]["n"], 2);
    w.next().await.unwrap();
    assert_eq!(Value::Object(w.state.clone()), json!({"a":{"n":4},"b":{"n":3}}), "a stale base is never merged");
    assert_eq!(syncs.load(Ordering::SeqCst), 2);
}

#[tokio::test]
#[ignore = "needs a running yudaemond in a VM or sandbox"]
async fn live_daemon_answers_discovery_and_a_read() {
    let c = Client::new(Path::new(&std::env::var("XDG_RUNTIME_DIR").unwrap()).join("yudaemond.sock"));
    let cat = c.commands().await.unwrap();
    assert!(cat.rejected.is_empty(), "{:?}", cat.rejected);
    assert!(matches!(c.call(&cat.commands["disk.caches"], &json!({})).await, Ok(Reply::Value(_))));
    let search = c.call(&cat.commands["disk.search"], &json!({"query":"report"})).await;
    assert!(matches!(&search, Ok(_)) || search == Err(Error::Refused("NoCache".into())), "{search:?}");
    let at = c.prepare(&cat.commands["apps.open"], &json!({"open":"no-such-app"})).await.unwrap();
    assert_eq!((at.target.as_str(), at.reads, at.blocked.as_str()), ("host", false, ""));
    let op = |id: &str, at: Prepared| Op { id: format!("{id}{}", std::process::id()), task: "live/1".into(), at, confirmed_ms: 0 };
    let args = json!({"open":"no-such-app"});
    assert_eq!(c.act(&cat.commands["apps.open"], &args, &op("a", at.clone())).await, Ok(Reply::Acknowledged));
    let stale = Prepared { generation: at.generation + 1, ..at.clone() };
    assert_eq!(c.act(&cat.commands["apps.open"], &args, &op("b", stale)).await, Err(Error::Refused("TargetChanged".into())));
    let elsewhere = Prepared { target: "vm:x".into(), ..at.clone() };
    assert_eq!(c.act(&cat.commands["apps.open"], &args, &op("c", elsewhere)).await, Err(Error::Refused("WrongTarget".into())));
    assert_eq!(c.act(&cat.commands["notifications.dismissAll"], &json!({"dismissAll":true}), &op("d", at)).await, Err(Error::Refused("NeedsConfirm".into())));
    c.watch().await.unwrap();
}
