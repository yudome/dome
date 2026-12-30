mod bench;

use bench::{App, Bench};
use dome_remote::{calls::FORBIDDEN, clip::{self, Clip}, net::Inbox, rights::{Right, Rights}, sound};
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, time::Duration};
use tokio::time::{sleep, timeout};

const FAKE: &str = r#"#!/bin/sh
echo "$1 begun" >> "$0.log"
if [ "$1" = sound ]; then printf '{"sound":{"n":3,"at":77,"len":3}}\nabc'
else printf '{"clip":{"kind":"text","len":5}}\nhello'; fi
cat >> "$0.log"
echo "$1 over" >> "$0.log"
"#;

fn program(b: &Bench) {
    let at = b.dir.path().join("screen");
    std::fs::write(&at, FAKE).unwrap();
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
}

async fn logged(b: &Bench, what: &str) {
    let log = b.dir.path().join("screen.log");
    for _ in 0..100 { if std::fs::read_to_string(&log).is_ok_and(|t| t.contains(what)) { return } sleep(Duration::from_millis(50)).await }
    panic!("never: {what}");
}

async fn trouble(app: &mut App, of: &str) -> Value { loop { let v = app.next().await.expect("open"); if !v[of].is_null() { return v[of]["trouble"].clone() } } }

#[tokio::test]
async fn sound_needs_its_right_and_arrives_as_datagrams() {
    let mut b = Bench::new().await;
    program(&b);
    let mut app = b.with(Rights::all().with(Right::Sound, false)).await;
    app.send(json!({"sound": 5})).await;
    assert_eq!(trouble(&mut app, "sound").await, FORBIDDEN);
    let mut app = b.with(Rights::none().with(Right::Sound, true)).await;
    app.send(json!({"sound": 5})).await;
    let got = timeout(Duration::from_secs(5), app.line.as_ref().unwrap().0.read_datagram()).await.unwrap().unwrap();
    assert_eq!(sound::unpack(&got), Some((sound::Head { run: 5, n: 3, at: 77 }, &b"abc"[..])));
    let id = b.keys().devices().unwrap()[0].id.clone();
    b.keys().allow(&id, Rights::none()).unwrap();
    assert_eq!(trouble(&mut app, "sound").await, FORBIDDEN);
}

#[tokio::test]
async fn copies_go_both_ways_only_while_shared() {
    let mut b = Bench::new().await;
    program(&b);
    let mut app = b.with(Rights::all().with(Right::Clipboard, false)).await;
    app.send(json!({"clip": true})).await;
    assert_eq!(trouble(&mut app, "clip").await, FORBIDDEN);
    let mut app = b.with(Rights::none().with(Right::Clipboard, true)).await;
    let line = app.line.as_ref().unwrap().0.clone();
    assert!(timeout(Duration::from_millis(500), line.accept_uni()).await.is_err(), "nothing leaves before it is asked for");
    app.send(json!({"clip": true})).await;
    let mut inbox = Inbox::new(timeout(Duration::from_secs(5), line.accept_uni()).await.unwrap().unwrap(), 4096);
    let head = inbox.next().await.unwrap().unwrap();
    assert_eq!(Clip::read(&head["clip"], &mut inbox).await.unwrap(), Clip { image: false, data: b"hello".into() });
    clip::send(&line, &Clip { image: true, data: b"picture".into() }).await.unwrap();
    logged(&b, "\"kind\":\"image\"").await;
    logged(&b, "picture").await;
    app.send(json!({"clip": false})).await;
    logged(&b, "clip over").await;
}
