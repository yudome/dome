pub mod agent;
pub mod code;
pub mod more;
pub mod fault;
pub mod front;
pub mod tool;

pub use agent::{Agent, DENIED, Done, compact};
pub use fault::{Fault, Kind};
pub use tool::{DynTool, Each, Reg, Run, Spec, Tool, registry, stat};
pub use {inventory, schemars, serde_json};

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::{broadcast, watch};

pub type Result<T> = anyhow::Result<T>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier { Auto, Undo, Confirm }

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect { pub x: i32, pub y: i32, pub w: i32, pub h: i32 }

impl Rect {
    pub fn on(&self, w: Rect) -> Rect { Rect { x: self.x + w.x, y: self.y + w.y, ..*self } }
    pub fn center(&self) -> (i32, i32) { (self.x + self.w / 2, self.y + self.h / 2) }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Out { pub text: String, pub target: Option<Rect>, pub verified: bool, pub doubt: bool }

impl Out { pub fn sure(text: impl Into<String>) -> Self { Out { text: text.into(), verified: true, ..Default::default() } }
    pub fn doubtful(text: impl Into<String>) -> Self { Out { text: text.into(), doubt: true, ..Default::default() } } }

impl<S: Into<String>> From<S> for Out { fn from(s: S) -> Self { Out { text: s.into(), ..Default::default() } } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Front { Cli, Voice, Shell, Job }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask { pub text: String, pub from: Front, #[serde(default)] pub cwd: Option<PathBuf>, #[serde(default)] pub local: bool, #[serde(default = "yes")] pub answers: bool }

fn yes() -> bool { true }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State { Idle, Thinking, Looking, Acting, Closed }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End { Completed, Cancelled, TimedOut, Refused, Partial, Failed }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Choice { pub label: String, #[serde(default, skip_serializing_if = "Option::is_none")] pub at: Option<Rect> }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query { pub q: String, pub at: Option<Rect>, pub choices: Vec<Choice>, pub fill: bool }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnLog { pub id: u64, pub from: Front, pub text: String, pub reply: String, pub end: Option<End> }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Plan { Off, Out, Waiting, In }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Offer { pub id: String, pub name: String, pub by: String, pub from: String, pub local: bool }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Login { pub id: String, pub name: String, pub mine: bool, pub set: bool }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Talk { pub session: String, pub title: String, pub at: i64, pub turns: usize }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ev", rename_all = "snake_case")]
pub enum Event {
    State { s: State },
    Reply { text: String, done: bool, #[serde(skip_serializing_if = "Option::is_none")] at: Option<Rect> },
    Status { text: String },
    Error { text: String },
    Confirm { id: u64, q: String, from: Front, #[serde(default, skip_serializing_if = "Option::is_none")] at: Option<Rect>, #[serde(default, skip_serializing_if = "Vec::is_empty")] choices: Vec<Choice>, #[serde(default, skip_serializing_if = "std::ops::Not::not")] fill: bool },
    Answered { id: u64, yes: bool, #[serde(default, skip_serializing_if = "String::is_empty")] text: String },
    Show { text: String, at: Rect, #[serde(default, skip_serializing_if = "Option::is_none")] to: Option<Rect> },
    Session { session: String, turns: Vec<TurnLog> },
    Ask { id: u64, from: Front, text: String },
    End { id: u64, end: End, text: String },
    Usage { turn: Usage, session: Usage, today: Usage },
    Models { now: Offer, loaded: bool, plan: Plan },
    Offers { list: Vec<Offer> },
    Logins { list: Vec<Login> },
    Chats { list: Vec<Talk> },
    Open { url: String },
    Job { id: u64, text: String, done: bool },
    Window { kind: String, id: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Call { pub id: String, pub name: String, pub args: serde_json::Value }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Turn { pub text: String, pub calls: Vec<Call>, pub reasoning: Option<String>, pub thoughts: Vec<String>, pub usage: Usage, pub by: String, pub stop: Halt }

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Halt { #[default] Done, Cut, Refused }

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage { pub calls: u32, pub retries: u32, pub input: u64, pub cached: u64, pub output: u64 }

impl Usage {
    pub fn total(&self) -> u64 { self.input + self.output }
    pub fn charged(&self) -> u64 { self.total() - self.cached.min(self.input) * 9 / 10 }
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, o: Self) { self.calls += o.calls; self.retries += o.retries; self.input += o.input; self.cached += o.cached; self.output += o.output }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Msg { User(String), Assistant(Turn), Tool { id: String, name: String, out: String } }

pub trait Model: Send + Sync {
    fn id(&self) -> String { String::new() }
    fn local(&self) -> bool { false }
    fn context(&self) -> u32 { 128_000 }
    fn cost(&self, _: &Usage) -> Option<f64> { None }
    fn now(&self) -> Offer { Offer { id: self.id(), name: self.id(), local: self.local(), ..Default::default() } }
    fn offers(&self) -> Vec<Offer> { vec![self.now()] }
    fn logins(&self) -> Vec<Login> { vec![] }
    fn keep(&self, id: &str, _key: Option<&str>) -> Result<()> { anyhow::bail!("no provider {id}") }
    fn refresh(&self) -> BoxFuture<'_, ()> { Box::pin(async {}) }
    fn choose(&self, name: &str) -> Result<()> { anyhow::bail!("no model {name}") }
    fn loaded(&self) -> bool { false }
    fn ready(&self) -> bool { true }
    fn room(&self) -> BoxFuture<'_, ()> { Box::pin(async {}) }
    fn load(&self) -> BoxFuture<'_, Result<()>> { Box::pin(async { Ok(()) }) }
    fn unload(&self) -> BoxFuture<'_, ()> { Box::pin(async {}) }
    fn pick(&self, _local: bool) -> Result<Arc<dyn Model>> { anyhow::bail!("one model") }
    fn guess<'a>(&'a self, _sys: &'a str, _text: &'a str, _lead: &'a str) -> BoxFuture<'a, Result<Option<(String, f64)>>> { Box::pin(async { Ok(None) }) }
    fn turn<'a>(&'a self, sys: &'a str, hist: &'a [Msg], tools: &'a [Spec], on_text: &'a (dyn Fn(&str) + Sync))
        -> BoxFuture<'a, Result<Turn>>;
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Window { pub id: String, pub class: String, pub title: String, pub at: Rect, #[serde(default)] pub focused: bool }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Element { pub id: u32, pub kind: String, pub label: String, pub at: Rect, pub sure: f32, #[serde(default)] pub changed: bool }

#[derive(Clone, Debug, PartialEq)]
pub struct View { pub frame: u64, pub win: Window, pub els: Vec<Element>, pub changed: bool }

pub trait Screen: Send + Sync {
    fn windows(&self) -> BoxFuture<'_, Result<Vec<Window>>>;
    fn find<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Window>>;
    fn look<'a>(&'a self, win: Option<&'a str>) -> BoxFuture<'a, Result<View>>;
    fn next<'a>(&'a self, win: &'a str, _wait: u64, _settled: bool) -> BoxFuture<'a, Result<View>> { self.look(Some(win)) }
    fn appears(&self, _wait: u64) -> BoxFuture<'_, ()> { Box::pin(async {}) }
}

pub trait Input: Send + Sync {
    fn send<'a>(&'a self, cx: &'a Ctx, win: &'a str, steps: serde_json::Value) -> BoxFuture<'a, Result<()>>;
    fn paste<'a>(&'a self, cx: &'a Ctx, win: &'a str, text: &'a str) -> BoxFuture<'a, Result<()>>;
}

pub trait Confirm: Send + Sync {
    fn ask<'a>(&'a self, from: Front, q: &'a str) -> BoxFuture<'a, bool>;
    fn query(&self, from: Front, query: Query) -> BoxFuture<'_, Option<String>> { Box::pin(async move { self.ask(from, &query.q).await.then(String::new) }) }
}

pub fn ask_query<'a>(c: &'a dyn Confirm, from: Front, q: &'a str) -> BoxFuture<'a, bool> { Box::pin(async move { c.query(from, Query { q: q.into(), ..Default::default() }).await.is_some() }) }

#[derive(Clone)]
pub struct Stop(Arc<watch::Sender<u64>>);
impl Default for Stop { fn default() -> Self { Stop(Arc::new(watch::Sender::new(0))) } }
impl Stop {
    pub fn now(&self) -> u64 { *self.0.borrow() }
    pub fn all(&self) { self.0.send_modify(|n| *n += 1) }
    pub async fn after(&self, since: u64) { let _ = self.0.subscribe().wait_for(|n| *n != since).await; }
}

#[derive(Default)]
pub struct Steer(std::sync::Mutex<Vec<String>>);
impl Steer {
    pub fn say(&self, text: impl Into<String>) { self.0.lock().unwrap().push(text.into()) }
    pub fn take(&self) -> Vec<String> { std::mem::take(&mut *self.0.lock().unwrap()) }
}

#[derive(Default)]
pub struct Park { pub on: Stop, cut: std::sync::atomic::AtomicBool, pub state: std::sync::Mutex<Option<serde_json::Value>>, pub left: std::sync::Mutex<Option<Option<Turn>>> }
impl Park {
    pub fn now(&self) { self.on.all() }
    pub fn is_on(&self) -> bool { self.on.now() > 0 }
    pub async fn asked(&self) { self.on.after(0).await }
    pub(crate) fn unasked(&self) -> bool { self.cut.swap(false, std::sync::atomic::Ordering::SeqCst) }
}

pub struct Shared {
    pub mem: dome_memory::Store,
    pub events: broadcast::Sender<Event>,
    pub confirm: Arc<dyn Confirm>,
    pub screen: Option<Arc<dyn Screen>>,
    pub input: Option<Arc<dyn Input>>,
    pub state_dir: PathBuf,
    pub stop: Stop,
    pub park: Park,
    pub steer: Steer,
}

impl Shared {
    pub fn apart(&self, confirm: Arc<dyn Confirm>, park: Park) -> Shared {
        Shared { mem: self.mem.clone(), events: self.events.clone(), confirm, screen: self.screen.clone(), input: self.input.clone(), state_dir: self.state_dir.clone(), stop: self.stop.clone(), park, steer: Default::default() }
    }
}

#[derive(Clone)]
pub struct Ctx { pub s: Arc<Shared>, pub cwd: PathBuf, pub from: Front, pub since: u64, pub task: String, pub private: bool, pub log: Arc<std::sync::Mutex<Log>> }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Act { pub tool: String, pub args: serde_json::Value, pub out: String, pub ok: bool, pub verified: bool, pub denied: bool, pub reads: bool, pub at: i64, pub ms: u64 }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Log { pub acts: Vec<Act>, pub used: Vec<u64>, pub leave: Option<String>, pub did: Vec<String>, pub read: Vec<String>, pub asks: Vec<String>, #[serde(default)] pub doubt: Option<String> }

impl Ctx {
    #[allow(clippy::too_many_arguments)]
    pub async fn remember(&self, tool: &str, args: &serde_json::Value, n: usize, at: i64, state: &str, out: &str, ms: u64) {
        let what = args["do"].as_str().or(args["action"].as_str()).unwrap_or("");
        let shown = if tool == "clipboard" { serde_json::json!({"do": what}) } else { args.clone() };
        let r = dome_memory::Record {
            kind: "action".into(), app: "lupa".into(), at, title: format!("{tool} {what}").trim().into(), text: shown.to_string().chars().take(2000).collect(),
            source: format!("act:{}/{n}/{tool}", self.task), session: self.task.split('/').next().and_then(|s| s.trim_start_matches('s').parse().ok()).unwrap_or(0),
            body: serde_json::json!({"state": state, "out": if tool == "clipboard" { String::new() } else { out.chars().take(1000).collect() }, "ms": ms, "task": self.task}), ..Default::default()
        };
        if let Err(e) = self.s.mem.add(r).await { eprintln!("memory: {e}") }
    }
    pub fn emit(&self, e: Event) { let _ = self.s.events.send(e); }
    pub fn status(&self, t: impl Into<String>) { self.emit(Event::Status { text: t.into() }) }
    async fn uncut<T>(&self, asked: impl Future<Output = T>) -> Option<T> {
        tokio::select! {
            said = asked => Some(said),
            _ = self.s.park.asked() => { self.s.park.cut.store(true, std::sync::atomic::Ordering::SeqCst); None }
        }
    }
    pub async fn confirm(&self, q: &str) -> bool { self.uncut(self.s.confirm.ask(self.from, q)).await.unwrap_or(false) }
    pub async fn query(&self, query: Query) -> Option<String> { self.uncut(self.s.confirm.query(self.from, query)).await.flatten() }
    pub fn stopped(&self) -> bool { self.s.stop.now() != self.since }
    pub async fn cancelled(&self) { self.s.stop.after(self.since).await }
    pub fn screen(&self) -> Result<&Arc<dyn Screen>> { self.s.screen.as_ref().ok_or_else(|| anyhow::anyhow!("the screen cannot be seen here")) }
    pub fn input(&self) -> Result<&Arc<dyn Input>> { self.s.input.as_ref().ok_or_else(|| anyhow::anyhow!("there is no input here")) }
}

pub fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
        .unwrap_or_else(|| home().join(fallback))
}
pub fn home() -> PathBuf { std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into()) }
pub fn expand(p: &std::path::Path) -> PathBuf { p.strip_prefix("~").map_or_else(|_| p.to_path_buf(), |r| home().join(r)) }
pub fn data_dir() -> PathBuf { xdg("XDG_DATA_HOME", ".local/share").join("dome") }
pub fn state_dir() -> PathBuf { xdg("XDG_STATE_HOME", ".local/state").join("dome") }
pub fn config_dir() -> PathBuf { xdg("XDG_CONFIG_HOME", ".config").join("dome") }
pub fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("dome")
}

pub fn trace(phase: &str, since: std::time::Instant, more: impl FnOnce() -> serde_json::Value) {
    static ON: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> = std::sync::OnceLock::new();
    let on = ON.get_or_init(|| {
        std::env::var_os("DOME_TRACE")?;
        std::fs::create_dir_all(state_dir()).ok()?;
        std::fs::OpenOptions::new().create(true).append(true).open(state_dir().join("trace.jsonl")).ok().map(Into::into)
    });
    if let Some(f) = on {
        let line = serde_json::json!({"phase": phase, "ms": (since.elapsed().as_secs_f64() * 1e4).round() / 10.0, "at": dome_memory::now_ms(), "more": more()});
        let _ = std::io::Write::write_all(&mut *f.lock().unwrap(), format!("{line}\n").as_bytes());
    }
}

pub fn clip(s: &str, max: usize) -> String {
    let lines: Vec<&str> = s.lines().collect();
    if lines.len() <= max { return s.trim_end().to_string() }
    let h = max / 2;
    format!("{}\n… {} lines hidden …\n{}", lines[..h].join("\n"), lines.len() - max, lines[lines.len() - (max - h)..].join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clip_keeps_head_and_tail() {
        let s: String = (1..=10).map(|i| format!("{i}\n")).collect();
        assert_eq!(clip(&s, 4), "1\n2\n… 6 lines hidden …\n9\n10");
        assert_eq!(clip("a\nb", 4), "a\nb");
    }
    #[test]
    fn events_are_compact_json() {
        let e = Event::Reply { text: "hi".into(), done: false, at: None };
        assert_eq!(serde_json::to_string(&e).unwrap(), r#"{"ev":"reply","text":"hi","done":false}"#);
    }
}
