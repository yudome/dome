mod bench;

use bench::{App, Bench};
use dome_remote::{calls::CALLS, keys::Keys, rights::{Preset, Right, Rights}};
use serde_json::{Value, json};

fn sample(name: &str) -> Value {
    match name {
        "resources" => json!({"sort": "cpu", "query": "", "open": 3}),
        "end" => json!({"pid": 5, "started": 9, "force": false}),
        "power" => json!({"do": "lock"}),
        "hide" => json!({"on": true, "width": 1280, "height": 800}),
        "files" | "about" => json!({"path": "/home/user"}),
        "find" => json!({"query": "notes"}),
        "change" => json!({"do": "rename", "path": "/home/user/a", "name": "b"}),
        "apply" => json!({"plan": 7}),
        "undo" => json!({"id": 3}),
        "shelf" => json!({"tab": "jobs"}),
        "jobDrop" => json!({"id": 1}),
        "usage" => json!({"days": 7}),
        "plan" => json!({"do": "in"}),
        "pin" => json!({"id": 1, "pinned": true}),
        "correct" => json!({"id": 1, "text": "x"}),
        "forget" => json!({"id": 1}),
        _ => panic!("give {name} a sample, so its right is tested"),
    }
}

async fn asked(app: &mut App, n: u64, name: &str, args: Value) -> Value {
    app.send(json!({"call": {"n": n, "name": name, "args": args}})).await;
    loop {
        let v = app.next().await.unwrap();
        if v["answer"]["n"] == n { return v["answer"].clone() }
    }
}

#[tokio::test]
async fn each_call_needs_its_own_right() {
    let mut b = Bench::new().await;
    for (i, c) in CALLS.iter().enumerate() {
        let only = Rights::none().with(c.right, true);
        let mut app = b.with(only).await;
        if c.name == "apply" {
            assert_eq!(asked(&mut app, 90, "apply", sample("apply")).await["error"], "not allowed from here", "a change that this computer did not ask for");
            assert_eq!(asked(&mut app, 91, "change", sample("change")).await["ok"]["plan"], 7);
            assert!(b.daemon.recv().await.is_some());
        }
        assert!(asked(&mut app, i as u64, c.name, sample(c.name)).await.get("ok").is_some(), "{} with {:?}", c.name, c.right);
        assert!(b.daemon.recv().await.is_some());
        let mut app = b.with(Rights::all().with(c.right, false)).await;
        assert_eq!(asked(&mut app, i as u64, c.name, sample(c.name)).await["error"], "this computer may not do that", "{} without {:?}", c.name, c.right);
        assert!(b.daemon.try_recv().is_err(), "{} reached the daemon", c.name);
    }
}

#[tokio::test]
async fn a_call_not_on_the_list_is_refused_for_every_preset() {
    let mut b = Bench::new().await;
    for p in Preset::ALL {
        let mut app = b.with(p.rights()).await;
        for (n, name) in ["exec", "remote.rights", "rights", "remote", "settings.set", "", "Shelf"].into_iter().enumerate() {
            assert_eq!(asked(&mut app, n as u64, name, json!({"rights": "full"})).await["error"], "not allowed from here", "{name} for {p:?}");
        }
        app.send(json!({"rights": "full"})).await;
        while app.next().await.unwrap().get("refused").is_none() {}
    }
    assert!(b.daemon.try_recv().is_err());
}

#[tokio::test]
async fn lupa_is_heard_only_with_her_right_and_answered_only_with_its_own() {
    let mut b = Bench::new().await;
    let yes = json!({"confirm": {"id": 7, "yes": true, "text": ""}});
    let mut app = b.with(Rights::all().with(Right::Lupa, false).with(Right::Answer, false)).await;
    for v in [json!({"ask": {"text": "hi"}}), json!({"stop": true}), json!({"key": {"id": "x", "key": "y"}}), json!({"mic": "start"}), yes.clone()] {
        app.send(v.clone()).await;
        assert_eq!(app.next().await.unwrap()["refused"], "this computer may not do that", "{v}");
    }
    assert!(b.agent.try_recv().is_err(), "nothing reached Lupa, not even a listener");

    let mut app = b.with(Rights::none().with(Right::Lupa, true)).await;
    assert_eq!(app.next().await.unwrap()["agent"]["ev"], "session");
    b.agent.recv().await.unwrap();
    app.send(yes.clone()).await;
    assert_eq!(app.next().await.unwrap()["refused"], "this computer may not do that");
    app.send(json!({"ask": {"text": "yes"}})).await;
    assert_eq!(b.agent.recv().await.unwrap()["ask"]["answers"], false, "a typed yes does not answer either");

    let mut app = b.with(Rights::none().with(Right::Lupa, true).with(Right::Answer, true)).await;
    assert_eq!(app.next().await.unwrap()["agent"]["ev"], "session");
    b.agent.recv().await.unwrap();
    app.send(yes.clone()).await;
    assert_eq!(b.agent.recv().await.unwrap(), yes);
}

#[tokio::test]
async fn a_change_counts_in_a_running_session() {
    let mut b = Bench::new().await;
    let mut app = b.with(Preset::Full.rights()).await;
    assert_eq!(app.next().await.unwrap()["agent"]["ev"], "session");
    b.agent.recv().await.unwrap();
    let id = b.keys().devices().unwrap()[0].id.clone();
    b.keys().allow(&id, Preset::View.rights()).unwrap();
    app.send(json!({"ask": {"text": "hi"}})).await;
    let mut seen = vec![];
    while seen.len() < 2 { let v = app.next().await.unwrap(); if v.get("agent").is_none() { seen.push(v) } }
    assert!(seen.iter().any(|v| v["refused"] == "this computer may not do that"), "{seen:?}");
    assert!(seen.iter().any(|v| v["rights"]["preset"] == "view"), "{seen:?}");
    assert!(b.agent.try_recv().is_err());
}

#[test]
fn a_new_or_an_old_computer_can_only_look() {
    let dir = tempfile::tempdir().unwrap();
    let k = Keys::new(dir.path().into());
    let d = k.pair(&k.code().unwrap(), "laptop", "ab", None).unwrap();
    assert_eq!(d.rights, Preset::View.rights());
    std::fs::write(dir.path().join("devices.json"), r#"[{"id":"aa","name":"old","hash":"00","added":1}]"#).unwrap();
    assert_eq!(k.devices().unwrap()[0].rights, Preset::View.rights());
    assert!(k.allow("zz", Rights::all()).is_err());
}

#[test]
fn presets_match_the_plan_and_a_change_by_hand_is_custom() {
    use Right::*;
    let has = |p: Preset| Right::ALL.into_iter().filter(|r| p.rights().has(*r)).collect::<Vec<_>>();
    assert_eq!(has(Preset::Stats), [Resources]);
    assert_eq!(has(Preset::View), [Resources, Screen, Sound]);
    assert_eq!(has(Preset::Terminal), [Resources, Terminal]);
    assert_eq!(has(Preset::Full), Right::ALL);
    for p in Preset::ALL { assert_eq!(p.rights().preset(), p.name()); assert_eq!(Preset::named(p.name()), Some(p)); }
    let odd = Preset::View.rights().with(Input, true);
    assert_eq!(odd.preset(), "custom");
    assert_eq!(serde_json::to_value(odd).unwrap(), json!(["resources", "screen", "sound", "input"]));
    assert_eq!(serde_json::from_value::<Rights>(json!(["input", "screen", "sound", "resources"])).unwrap(), odd);
    assert!(serde_json::from_value::<Rights>(json!(["root"])).is_err());
}

#[tokio::test]
async fn rights_taken_away_and_given_back_are_told_each_time() {
    let mut b = Bench::new().await;
    let mut app = b.with(Preset::View.rights()).await;
    let id = b.keys().devices().unwrap()[0].id.clone();
    for (r, name) in [(Rights::none(), "custom"), (Preset::View.rights(), "view")] {
        b.keys().allow(&id, r).unwrap();
        assert_eq!(app.next().await.unwrap()["rights"]["preset"], name);
    }
}

const OWN: [(&str, &str); 8] = [("remote.alerts", "{}"), ("remote.log", "{}"), ("remote.status", "{}"), ("remote.set", r#"{"on":true}"#), ("remote.link", "{}"), ("remote.rights", r#"{"id":"ab","rights":["full"]}"#), ("remote.remove", r#"{"id":"ab"}"#), ("remote.devices", "{}")];

#[tokio::test]
async fn only_the_computer_itself_changes_who_may_connect() {
    let mut b = Bench::new().await;
    let mut far = b.with(Rights::all()).await;
    for (n, (name, args)) in OWN.into_iter().enumerate() {
        assert_eq!(asked(&mut far, n as u64, name, serde_json::from_str(args).unwrap()).await["error"], "not allowed from here", "{name}");
    }
    assert!(b.daemon.try_recv().is_err());
    let mut own = b.here().await;
    for (n, (name, args)) in OWN.into_iter().enumerate() {
        assert!(asked(&mut own, n as u64, name, serde_json::from_str(args).unwrap()).await.get("ok").is_some(), "{name}");
        assert!(b.daemon.recv().await.is_some());
    }
    for (name, args) in [("remote.set", json!({"on": "yes"})), ("remote.rights", json!({"id": "ab", "rights": [1]})), ("remote.rights", json!({"id": "ab", "rights": []})), ("remote.exec", json!({}))] {
        assert_eq!(asked(&mut own, 99, name, args).await["error"], "not allowed from here", "{name}");
    }
}

#[tokio::test]
async fn the_screen_needs_its_right_and_late_pictures_are_dropped() {
    use std::os::unix::fs::PermissionsExt;
    let mut b = Bench::new().await;
    let p = b.dir.path().join("screen");
    std::fs::write(&p, "#!/bin/sh\necho '{\"screen\":{\"w\":4,\"h\":2}}'\nprintf '{\"picture\":{\"n\":1,\"at\":5,\"key\":true,\"len\":3}}\\nabc'\nwhile read l; do echo \"$l\" >> \"$0.log\"; done\necho gone >> \"$0.log\"\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
    let ask = json!({"screen": {"fps": 60}});
    let mut app = b.with(Rights::all().with(Right::Screen, false)).await;
    app.send(ask.clone()).await;
    loop { if let Some(s) = app.next().await.unwrap().get("screen") { assert_eq!(s["trouble"], "this computer may not do that"); break } }

    let mut app = b.with(Rights::none().with(Right::Screen, true)).await;
    app.send(ask).await;
    assert_eq!(app.next().await.unwrap()["screen"]["w"], 4);
    let mut r = app.line.as_ref().unwrap().0.accept_uni().await.unwrap();
    let all = r.read_to_end(1 << 20).await.unwrap();
    let cut = all.iter().position(|b| *b == b'\n').unwrap();
    assert_eq!((serde_json::from_slice::<Value>(&all[..cut]).unwrap()["n"].as_u64(), &all[cut + 1..]), (Some(1), &b"abc"[..]));
    let log = b.dir.path().join("screen.log");
    for _ in 0..50 { if std::fs::read_to_string(&log).is_ok_and(|t| t.contains("\"done\":1")) { break } tokio::time::sleep(std::time::Duration::from_millis(50)).await }
    assert!(std::fs::read_to_string(&log).unwrap().contains("\"done\":1"));
    let id = b.keys().devices().unwrap()[0].id.clone();
    b.keys().allow(&id, Rights::none()).unwrap();
    loop { if let Some(s) = app.next().await.unwrap().get("screen") { assert_eq!(s["trouble"], "this computer may not do that"); break } }
}

#[tokio::test]
async fn power_is_logged_before_it_happens_and_only_known_words_pass() {
    let mut b = Bench::new().await;
    let mut app = b.with(Rights::none().with(Right::Power, true)).await;
    for (n, (word, target, method)) in [("sleep", "lockscreen", "turn"), ("restart", "lockscreen", "turn"), ("logout", "system", "logout")].into_iter().enumerate() {
        assert!(asked(&mut app, n as u64, "power", json!({"do": word})).await.get("ok").is_some());
        let call = b.daemon.recv().await.unwrap()["call"].clone();
        assert_eq!((call["target"].as_str(), call["method"].as_str()), (Some(target), Some(method)));
    }
    assert_eq!(asked(&mut app, 9, "power", json!({"do": "unlock"})).await["error"], "not allowed from here");
    assert!(b.keys().log().unwrap().iter().any(|n| n.what == "asked for restart"));
}

#[tokio::test]
async fn whoever_hid_the_screen_is_heard_until_the_right_is_gone() {
    let mut b = Bench::new().await;
    let mut app = b.with(Preset::Full.rights()).await;
    app.send(json!({"ping": true})).await;
    assert!(asked(&mut app, 1, "hide", json!({"on": true, "width": 1280, "height": 800, "by": 5})).await.get("ok").is_some());
    let call = b.daemon.recv().await.unwrap()["call"].clone();
    let me = b.sessions.borrow()[0].n;
    assert_eq!(call, json!({"target": "remote", "method": "hide", "args": {"on": true, "width": 1280, "height": 800, "by": me}}));
    app.send(json!({"ping": true})).await;
    assert_eq!(b.daemon.recv().await.unwrap()["call"], json!({"target": "remote", "method": "beat", "args": {"by": me}}));
    let id = b.keys().devices().unwrap()[0].id.clone();
    b.keys().allow(&id, Rights::all().with(Right::Hide, false)).unwrap();
    app.send(json!({"ping": true})).await;
    while app.next().await.unwrap().get("rights").is_none() {}
    app.send(json!({"ping": true})).await;
    while app.next().await.unwrap().get("pong").is_none() {}
    assert!(b.daemon.try_recv().is_err());
    let mut near = b.here().await;
    assert_eq!(asked(&mut near, 1, "hide", json!({"on": true})).await["error"], "not allowed from here");
}

#[tokio::test]
async fn an_alert_arrives_once_and_only_with_the_right_for_it() {
    let mut b = Bench::new().await;
    b.alert.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut without = b.with(Rights::none().with(Right::Power, true)).await;
    assert!(tokio::time::timeout(std::time::Duration::from_millis(3500), without.wait()).await.is_err(), "nothing is told without the right");
    let mut app = b.with(Rights::none().with(Right::Resources, true)).await;
    assert_eq!(app.next().await.unwrap()["alert"]["text"], "The disk / is 96% full.");
}

#[tokio::test]
async fn input_needs_its_right_and_a_cut_line_lets_the_worker_finish() {
    use std::os::unix::fs::PermissionsExt;
    let mut b = Bench::new().await;
    let p = b.dir.path().join("screen");
    std::fs::write(&p, "#!/bin/sh\necho \"$1\" >> \"$0.log\"\nwhile read l; do echo \"$l\" >> \"$0.log\"; done\necho released >> \"$0.log\"\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
    let log = b.dir.path().join("screen.log");
    let text = || std::fs::read_to_string(&log).unwrap_or_default();
    let until = async |what: &str, n: usize| { for _ in 0..80 { if text().matches(what).count() >= n { return; } tokio::time::sleep(std::time::Duration::from_millis(50)).await } panic!("no {what} {n}: {}", text()); };
    let mut app = b.with(Rights::all().with(Right::Input, false)).await;
    app.send(json!({"input": {"take": ""}})).await;
    loop { if let Some(i) = app.next().await.unwrap().get("input") { assert_eq!(i["trouble"], "this computer may not do that"); break } }
    app.send(json!({"input": {"key": [30, true]}})).await;
    drop(app);
    assert_eq!(text(), "");

    let only = Rights::none().with(Right::Input, true);
    for n in 1..=100 {
        let mut app = b.with(only).await;
        app.send(json!({"input": {"take": ""}})).await;
        app.send(json!({"input": {"key": [30, true]}})).await;
        until("\"key\":30", n).await;
        app.line.as_ref().unwrap().0.close(0u32.into(), b"cut");
        until("released", n).await;
    }
    let mut app = b.with(only).await;
    app.send(json!({"input": {"take": ""}})).await;
    app.send(json!({"input": {"key": [30, true]}})).await;
    until("\"key\":30", 101).await;
    for d in b.keys().devices().unwrap() { b.keys().allow(&d.id, Rights::none()).unwrap(); }
    until("released", 101).await;
}

#[tokio::test]
async fn picture_and_input_go_on_when_the_session_changes() {
    use std::os::unix::fs::PermissionsExt;
    let mut b = Bench::new().await;
    let p = b.dir.path().join("screen");
    std::fs::write(&p, "#!/bin/sh\necho \"$1\" >> \"$0.log\"\nif [ \"$1\" = hands ]; then read l; echo \"$l\" >> \"$0.log\"; sleep 1.1; exit 1; fi\nprintf '{\"picture\":{\"n\":1,\"at\":5,\"key\":true,\"len\":3}}\\nabc'\nread l; echo \"$l\" >> \"$0.log\"\necho '{\"trouble\":\"NoHyprland\"}'\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
    let log = b.dir.path().join("screen.log");
    let text = || std::fs::read_to_string(&log).unwrap_or_default();
    let mut app = b.with(Rights::none().with(Right::Screen, true).with(Right::Input, true)).await;
    app.send(json!({"screen": {"fps": 60, "run": 7}})).await;
    for n in 1..=3 {
        let all = app.line.as_ref().unwrap().0.accept_uni().await.unwrap().read_to_end(1 << 20).await.unwrap();
        let head: Value = serde_json::from_slice(&all[..all.iter().position(|b| *b == b'\n').unwrap()]).unwrap();
        assert_eq!((head["n"].as_u64(), head["run"].as_u64()), (Some(n), Some(7)), "one row of numbers over all workers");
    }
    assert_eq!(text().matches("\"done\":1").count(), text().matches("\"done\"").count(), "each worker hears its own number");
    app.send(json!({"input": {"take": ""}})).await;
    for n in 1..=3 {
        for _ in 0..40 { app.send(json!({"input": {"key": [30, true]}})).await; tokio::time::sleep(std::time::Duration::from_millis(50)).await; if text().matches("\"key\":30").count() >= n { break } }
        assert!(text().matches("\"key\":30").count() >= n, "{}", text());
    }
    assert!(tokio::time::timeout(std::time::Duration::from_millis(100), async { loop { let v = app.wait().await.unwrap(); assert!(!v.to_string().contains("trouble"), "{v}") } }).await.is_err(), "nothing is said about it");
}
