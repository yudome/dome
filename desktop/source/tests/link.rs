use source::{Fake, Live, Sample, Source, Update, Value, json};
use std::{collections::BTreeMap, io::{BufRead, BufReader, Write}, os::unix::net::{UnixListener, UnixStream}, path::PathBuf, sync::mpsc::{Receiver, channel}, time::{Duration, Instant}};

source::data! {
    pub parts Data { clock: Clock, audio: Audio, note: Option<String>, spot: Spot, long_name = "longName": String }
    pub struct Spot { x: f32, y: f32 }
    pub struct Clock { time: String, unix: i64 }
    pub struct Audio { volume: f64, muted: bool, kind: Kind, nodes: Vec<Node>, levels: BTreeMap<String, f32> }
    pub struct Node { full_name: String, id: u32 }
    pub enum Kind { Speaker, Headphones }
}

struct Peer { read: BufReader<UnixStream>, write: UnixStream }

impl Peer {
    fn meet(at: &UnixListener) -> Self { let (s, _) = at.accept().unwrap(); s.set_read_timeout(Some(Duration::from_secs(5))).unwrap(); Self { read: BufReader::new(s.try_clone().unwrap()), write: s } }
    fn hears(&mut self) -> Value { let mut line = String::new(); self.read.read_line(&mut line).unwrap(); serde_json::from_str(&line).unwrap() }
    fn says(&mut self, v: Value) { writeln!(self.write, "{v}").unwrap() }
}

struct Client { live: Live<Data>, news: Receiver<Update<Data>> }

impl Client {
    fn next(&mut self) { let u = self.news.recv_timeout(Duration::from_secs(5)).expect("an update"); self.live.take(u) }
    fn quiet(&self) { assert!(self.news.recv_timeout(Duration::from_millis(120)).is_err(), "nothing changed, nothing is told") }
}

fn at(name: &str) -> PathBuf { let p = std::env::temp_dir().join(format!("source-{}-{name}.sock", std::process::id())); let _ = std::fs::remove_file(&p); p }

fn join(path: PathBuf) -> (Client, source::Link) {
    let (tell, news) = channel();
    let link = Source::Socket(path).open(move |u| { let _ = tell.send(u); });
    (Client { live: Live::default(), news }, link)
}

const ASK: fn() -> Value = || json!({ "sync": true, "delta": true });

#[test]
fn full_updates_and_small_changes() {
    let path = at("changes");
    let door = UnixListener::bind(&path).unwrap();
    let (mut c, _link) = join(path);
    let mut p = Peer::meet(&door);
    assert_eq!(p.hears(), ASK());
    p.says(json!({ "rev": 4, "ts": 1, "clock": { "time": "10:00", "unix": 5 }, "audio": { "volume": 0.25, "kind": "headphones", "nodes": [{ "fullName": "Desk", "id": 9 }] }, "unknown": {} }));
    c.next(); c.next();
    assert!(c.live.up);
    assert_eq!((c.live.data.clock.time.as_str(), c.live.data.audio.volume, c.live.data.audio.kind), ("10:00", 0.25, Kind::Headphones));
    assert_eq!(c.live.data.audio.nodes, [Node { full_name: "Desk".into(), id: 9 }]);
    p.says(json!({ "rev": 5, "t": "delta", "base": 4, "clock": { "time": "10:01", "unix": 6 } }));
    c.next();
    assert_eq!((c.live.data.clock.time.as_str(), c.live.data.audio.volume), ("10:01", 0.25));
    p.says(json!({ "rev": 6, "t": "delta", "base": 5, "clock": { "time": "10:01", "unix": 6 } }));
    p.says(json!({ "rev": 7, "t": "delta", "base": 6, "clock": { "time": "10:01", "unix": 6, "unread": 3 } }));
    p.says(json!({ "t": "gaze", "x": 1, "y": 2 }));
    c.quiet();
    p.says(json!({ "t": "part", "key": "note", "value": "hi" }));
    c.next();
    assert_eq!(c.live.data.note.as_deref(), Some("hi"));
}

#[test]
fn a_missed_change_asks_for_everything_once() {
    let path = at("missed");
    let door = UnixListener::bind(&path).unwrap();
    let (mut c, _link) = join(path);
    let mut p = Peer::meet(&door);
    p.hears();
    p.says(json!({ "rev": 1, "note": "a" }));
    c.next(); c.next();
    p.says(json!({ "rev": 9, "t": "delta", "base": 8, "note": "lost" }));
    p.says(json!({ "rev": 10, "t": "delta", "base": 9, "note": "lost" }));
    assert_eq!(p.hears(), ASK());
    p.says(json!({ "rev": 11, "note": "b" }));
    c.next();
    assert_eq!(c.live.data.note.as_deref(), Some("b"));
    p.write.set_read_timeout(Some(Duration::from_millis(120))).unwrap();
    assert!(p.read.read_line(&mut String::new()).is_err(), "it asked only once");
}

#[test]
fn a_wrong_part_is_named_and_the_rest_still_arrives() {
    let path = at("wrong");
    let door = UnixListener::bind(&path).unwrap();
    let (mut c, _link) = join(path);
    let mut p = Peer::meet(&door);
    p.hears();
    p.says(json!({ "rev": 1, "audio": { "volume": "loud" } }));
    c.next();
    assert!(c.live.trouble.as_deref().unwrap().starts_with("audio: "), "{:?}", c.live.trouble);
    c.next();
    writeln!(p.write, "not json").unwrap();
    c.next();
    p.says(json!({ "rev": 2, "note": "fine" }));
    c.next();
    assert_eq!((c.live.data.note.as_deref(), c.live.trouble.as_deref()), (Some("fine"), None));
}

#[test]
fn commands_and_answers() {
    let path = at("orders");
    let door = UnixListener::bind(&path).unwrap();
    let (_c, link) = join(path);
    let mut p = Peer::meet(&door);
    p.hears();
    link.command("audio", json!({ "volume": 0.5 }));
    assert_eq!(p.hears(), json!({ "cmd": { "audio": { "volume": 0.5 } } }));
    let (tell, heard) = channel();
    let (one, two, three) = (tell.clone(), tell.clone(), tell);
    link.call("audio", "nodes", json!({}), move |r| one.send((1, r)).unwrap());
    link.call("audio", "nope", Value::Null, move |r| two.send((2, r)).unwrap());
    assert_eq!(p.hears(), json!({ "call": { "target": "audio", "method": "nodes", "args": {} } }));
    p.hears();
    p.says(json!({ "ok": true, "result": [1, 2] }));
    p.says(json!({ "ok": false, "error": "NoMethod" }));
    let wait = Duration::from_secs(5);
    assert_eq!(heard.recv_timeout(wait).unwrap(), (1, Ok(json!([1, 2]))));
    assert_eq!(heard.recv_timeout(wait).unwrap(), (2, Err("NoMethod".into())));
    link.call("audio", "slow", Value::Null, move |r| three.send((3, r)).unwrap());
    p.hears();
    drop(p);
    assert_eq!(heard.recv_timeout(wait).unwrap(), (3, Err("the connection was lost".into())));
}

#[test]
fn it_comes_back_by_itself() {
    let path = at("back");
    let (mut c, link) = join(path.clone());
    let (tell, heard) = channel();
    link.call("audio", "early", Value::Null, move |r| tell.send(r).unwrap());
    assert_eq!(heard.recv_timeout(Duration::from_secs(5)).unwrap(), Err("not connected".into()));
    for round in 0..3 {
        let _ = std::fs::remove_file(&path);
        let door = UnixListener::bind(&path).unwrap();
        let started = Instant::now();
        let mut p = Peer::meet(&door);
        assert!(started.elapsed() < Duration::from_millis(1500));
        assert_eq!(p.hears(), ASK());
        p.says(json!({ "rev": 1, "clock": { "unix": round } }));
        c.next(); c.next();
        assert_eq!((c.live.up, c.live.data.clock.unix), (true, round));
        drop((p, door));
        c.next();
        assert_eq!((c.live.up, c.live.data.clock.unix), (false, round), "the last data stays on screen");
    }
}

#[test]
fn fake_data_covers_every_type_and_answers() {
    let d = Data::sample();
    assert_ne!(d.clock, Clock::default());
    assert!(d.note.is_some() && d.audio.nodes.len() == 3 && d.audio.levels.len() == 2 && d.audio.muted);
    let (tell, news) = channel();
    let link = Source::Fake(Fake::new(d.clone()).answer(|d: &mut Data, what, body| { if what == "audio" { d.audio.volume = body["volume"].as_f64().unwrap() } Ok(json!(what)) }).every(Duration::from_millis(400), |d| d.clock.unix += 1)).open(move |u| { let _ = tell.send(u); });
    let mut c = Client { live: Live::default(), news };
    c.next(); c.next();
    assert_eq!((c.live.up, &c.live.data), (true, &d));
    link.command("audio", json!({ "volume": 0.9 }));
    c.next();
    assert_eq!(c.live.data.audio.volume, 0.9);
    c.next();
    assert_eq!(c.live.data.clock.unix, d.clock.unix + 1);
    let (tell, heard) = channel();
    link.call("audio", "nodes", Value::Null, move |r| tell.send(r).unwrap());
    assert_eq!(heard.recv_timeout(Duration::from_secs(5)).unwrap(), Ok(json!("audio.nodes")));
}

#[test]
fn a_message_named_like_a_part_sets_it() {
    let path = at("named");
    let server = UnixListener::bind(&path).unwrap();
    let (mut client, _link) = join(path);
    let mut daemon = Peer::meet(&server);
    daemon.hears();
    daemon.says(json!({ "t": "delta", "rev": 1, "longName": "a" }));
    daemon.says(json!({ "rev": 2, "longName": "b" }));
    client.next();
    client.next();
    assert_eq!(client.live.data.long_name, "b");
    daemon.says(json!({ "t": "spot", "x": 4.5, "y": -2 }));
    client.next();
    assert_eq!(client.live.data.spot, Spot { x: 4.5, y: -2.0 });
    daemon.says(json!({ "t": "other", "x": 1 }));
    client.quiet();
}

#[test]
fn a_filled_socket_takes_some_parts_from_the_fake() {
    let path = at("filled");
    let server = UnixListener::bind(&path).unwrap();
    let mut data = Data::default();
    data.audio.volume = 0.1;
    data.clock.unix = 99;
    let (tell, news) = channel();
    let link = Source::Socket(path).fill(|| Fake::new(data).answer(|d: &mut Data, _, body| { d.audio.volume = body["volume"].as_f64().unwrap(); Ok(Value::Null) }), &["audio"]).open(move |u| { let _ = tell.send(u); });
    let mut c = Client { live: Live::default(), news };
    c.next();
    assert_eq!((c.live.up, c.live.data.audio.volume, c.live.data.clock.unix), (false, 0.1, 0));
    let mut p = Peer::meet(&server);
    p.hears();
    p.says(json!({ "rev": 1, "clock": { "time": "10:00", "unix": 5 }, "audio": { "volume": 0.7 } }));
    c.next(); c.next();
    assert_eq!((c.live.up, c.live.data.audio.volume, c.live.data.clock.unix), (true, 0.1, 5));
    link.command("audio", json!({ "volume": 0.4 }));
    c.next();
    assert_eq!((c.live.data.audio.volume, c.live.data.clock.unix), (0.4, 5));
    link.command("clock", json!({ "wind": true }));
    assert_eq!(p.hears(), json!({ "cmd": { "clock": { "wind": true } } }));
}
