use crate::{Parts, Set, Value};
use serde_json::{Map, json};
use std::{collections::VecDeque, io::{BufRead, BufReader, Write}, os::unix::net::UnixStream, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}, mpsc::{Receiver, RecvTimeoutError, Sender, channel}}, thread, time::{Duration, Instant}};

pub type Reply = Result<Value, String>;
type Then = Box<dyn FnOnce(Reply) + Send>;

pub enum Update<D> { Up, Down, Set(Vec<Set<D>>), Bad(String) }

pub enum Order { Say(Value), Command { target: String, body: Value }, Call { target: String, method: String, args: Value, then: Then } }

#[derive(Clone)]
pub struct Link(Sender<Order>);

impl Link {
    pub fn command(&self, target: &str, body: impl Into<Value>) { let _ = self.0.send(Order::Command { target: target.into(), body: body.into() }); }
    pub fn say(&self, line: impl Into<Value>) { let _ = self.0.send(Order::Say(line.into())); }
    pub fn call(&self, target: &str, method: &str, args: impl Into<Value>, then: impl FnOnce(Reply) + Send + 'static) {
        if let Err(e) = self.0.send(Order::Call { target: target.into(), method: method.into(), args: args.into(), then: Box::new(then) }) && let Order::Call { then, .. } = e.0 { then(Err("the source is gone".into())) }
    }
}

type Answer<D> = Box<dyn FnMut(&mut D, &str, &Value) -> Reply + Send>;
type Beat<D> = (Duration, Box<dyn FnMut(&mut D) + Send>);

pub struct Fake<D> { data: D, answer: Option<Answer<D>>, beat: Option<Beat<D>> }

impl<D: Parts> Fake<D> {
    pub fn new(data: D) -> Self { Self { data, answer: None, beat: None } }
    pub fn sample() -> Self { Self::new(D::sample()) }
    pub fn answer(mut self, f: impl FnMut(&mut D, &str, &Value) -> Reply + Send + 'static) -> Self { self.answer = Some(Box::new(f)); self }
    pub fn every(mut self, time: Duration, f: impl FnMut(&mut D) + Send + 'static) -> Self { self.beat = Some((time, Box::new(f))); self }

    fn run(mut self, orders: Receiver<Order>, tell: impl Fn(Update<D>)) {
        let send = |d: &D| { let d = d.clone(); tell(Update::Set(vec![Box::new(move |to: &mut D| *to = d)])) };
        tell(Update::Up);
        send(&self.data);
        let mut due = self.beat.as_ref().map(|(t, _)| Instant::now() + *t);
        loop {
            let next = match due { Some(at) => orders.recv_timeout(at.saturating_duration_since(Instant::now())), None => orders.recv().map_err(|_| RecvTimeoutError::Disconnected) };
            match next {
                Ok(order) => {
                    let (name, body, then) = match order { Order::Say(body) => (String::new(), body, None), Order::Command { target, body } => (target, body, None), Order::Call { target, method, args, then } => (format!("{target}.{method}"), args, Some(then)) };
                    let before = self.data.clone();
                    let reply = self.answer.as_mut().map_or(Ok(Value::Null), |f| f(&mut self.data, &name, &body));
                    if self.data != before { send(&self.data); }
                    if let Some(then) = then { then(reply) }
                }
                Err(RecvTimeoutError::Timeout) => if let Some((time, f)) = &mut self.beat { f(&mut self.data); send(&self.data); due = Some(Instant::now() + *time) },
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

pub enum Source<D> { Socket(PathBuf), Fake(Fake<D>), Filled(PathBuf, Fake<D>, &'static [&'static str]) }

static PRETEND: AtomicBool = AtomicBool::new(false);

static STILL: AtomicBool = AtomicBool::new(false);

pub fn still() { STILL.store(true, Relaxed) }

pub fn pretends() -> bool { PRETEND.load(Relaxed) }
pub fn pretend() { PRETEND.store(true, Relaxed) }

impl<D: Parts> Source<D> {
    pub fn runtime_socket(name: &str) -> PathBuf { PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into())).join(name) }
    pub fn pick(socket: PathBuf, fake: impl FnOnce() -> Fake<D>) -> Self {
        match std::env::var("SHELL_SOURCE").as_deref() { Ok("fake") => Self::Fake(fake()), Ok(path) if !path.is_empty() => Self::Socket(path.into()), _ if PRETEND.load(Relaxed) => Self::Fake(fake()), _ => Self::Socket(socket) }
    }
    pub fn fill(self, fake: impl FnOnce() -> Fake<D>, parts: &'static [&'static str]) -> Self { match self { Self::Socket(path) => Self::Filled(path, fake(), parts), other => other } }
    pub fn open(self, tell: impl Fn(Update<D>) + Send + 'static) -> Link {
        let (send, orders) = channel();
        let (path, parts) = match self {
            Self::Socket(path) => (path, None),
            Self::Fake(mut fake) => {
                if STILL.load(Relaxed) { fake.beat = None }
                thread::spawn(move || fake.run(orders, tell));
                return Link(send);
            }
            Self::Filled(path, fake, parts) => (path, Some((fake, parts))),
        };
        let wire = Arc::new(Mutex::new(Wire::default()));
        let out = wire.clone();
        let tell = Arc::new(Mutex::new(tell));
        let skip = parts.as_ref().map_or(&[][..], |(_, parts)| *parts);
        let made = parts.map(|(fake, parts)| {
            let ((made, orders), tell) = (channel(), tell.clone());
            thread::spawn(move || fake.run(orders, |update| if let Update::Set(sets) = update {
                (tell.lock().unwrap())(Update::Set(sets.into_iter().map(|set| -> Set<D> { Box::new(move |to| {
                    let mut all = D::default();
                    set(&mut all);
                    for part in parts { to.copy(part, &all) }
                }) }).collect()));
            }));
            made
        });
        thread::spawn(move || for order in orders {
            let ours = matches!(&order, Order::Command { target, .. } | Order::Call { target, .. } if skip.contains(&target.as_str()));
            match &made { Some(made) if ours => { let _ = made.send(order); } _ => Wire::order(&out, order) }
        });
        thread::spawn(move || keep(&path, &wire, &|update| (tell.lock().unwrap())(update), skip));
        Link(send)
    }
}

#[derive(Default)]
struct Wire { stream: Option<UnixStream>, waiting: VecDeque<Then> }

impl Wire {
    fn write(&mut self, line: &Value) -> bool {
        let mut bytes = line.to_string().into_bytes();
        bytes.push(b'\n');
        self.stream.as_mut().is_some_and(|s| s.write_all(&bytes).is_ok())
    }
    fn order(wire: &Mutex<Self>, order: Order) {
        let mut w = wire.lock().unwrap();
        match order {
            Order::Say(line) => { w.write(&line); }
            Order::Command { target, body } => { w.write(&json!({ "cmd": { target: body } })); }
            Order::Call { target, method, args, then } => {
                if w.write(&json!({ "call": { "target": target, "method": method, "args": args } })) { w.waiting.push_back(then) } else { drop(w); then(Err("not connected".into())) }
            }
        }
    }
}

const RETRY: [u64; 4] = [100, 250, 500, 1000];

fn keep<D: Parts>(path: &Path, wire: &Mutex<Wire>, tell: &impl Fn(Update<D>), skip: &[&str]) {
    let (mut tries, mut known) = (0, D::default());
    loop {
        if let Ok(stream) = UnixStream::connect(path) && let Ok(read) = stream.try_clone() {
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
            wire.lock().unwrap().stream = Some(stream);
            if listen(read, wire, tell, &mut known, skip) { tries = 0 }
            let left = { let mut w = wire.lock().unwrap(); w.stream = None; std::mem::take(&mut w.waiting) };
            for then in left { then(Err("the connection was lost".into())) }
            tell(Update::Down);
        }
        thread::sleep(Duration::from_millis(RETRY[tries.min(RETRY.len() - 1)]));
        tries += 1;
    }
}

fn listen<D: Parts>(read: UnixStream, wire: &Mutex<Wire>, tell: &impl Fn(Update<D>), known: &mut D, skip: &[&str]) -> bool {
    let mut bad = false;
    let sync = || wire.lock().unwrap().write(&json!({ "sync": true, "delta": true }));
    let (mut base, mut asked, mut seen, mut up) = (None, sync(), Map::new(), false);
    for line in BufReader::new(read).split(b'\n') {
        let Ok(line) = line else { break };
        if line.is_empty() { continue }
        let mut message = match serde_json::from_slice(&line) { Ok(Value::Object(m)) => m, Ok(_) => continue, Err(e) => { bad = true; tell(Update::Bad(e.to_string())); continue } };
        if let Some(ok) = message.get("ok").and_then(Value::as_bool) {
            let then = wire.lock().unwrap().waiting.pop_front();
            let text = message.get("error").and_then(Value::as_str).unwrap_or("failed").to_string();
            if let Some(then) = then { then(if ok { Ok(message.remove("result").unwrap_or(Value::Null)) } else { Err(text) }) }
            continue;
        }
        let kind = message.remove("t");
        let changes = match kind.as_ref().and_then(Value::as_str) {
            Some("part") => match (message.remove("key"), message.remove("value")) { (Some(Value::String(k)), Some(v)) => Map::from_iter([(k, v)]), _ => continue },
            Some("delta") if base.is_none() || message.get("base") != base.as_ref() => { if !asked { asked = sync() } continue }
            Some("delta") | None => { base = message.get("rev").cloned(); asked = false; message }
            Some(name) if D::NAMES.contains(&name) => Map::from_iter([(name.to_string(), Value::Object(message))]),
            Some(_) => continue,
        };
        let (mut sets, mut fine) = (Vec::new(), false);
        for (name, value) in changes {
            if !D::NAMES.contains(&name.as_str()) || skip.contains(&name.as_str()) || seen.get(&name) == Some(&value) { continue }
            match known.read(&name, value.clone()) { Some(Ok(set)) => { fine = true; seen.insert(name, value); sets.extend(set) } Some(Err(e)) => { bad = true; tell(Update::Bad(e)) } None => {} }
        }
        let first = !std::mem::replace(&mut up, true);
        if first { tell(Update::Up) }
        if first && !bad || !sets.is_empty() || fine && std::mem::take(&mut bad) { tell(Update::Set(sets)) }
    }
    up
}
