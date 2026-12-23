pub mod agent;
pub mod tool;

pub use agent::{Agent, compact};
pub use tool::{DynTool, Reg, Run, Spec, Tool, registry, stat};
pub use {inventory, schemars, serde_json};

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::{Arc, atomic::{AtomicBool, Ordering}}};
use tokio::sync::broadcast;

pub type Result<T> = anyhow::Result<T>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier { Auto, Undo, Confirm }

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect { pub x: i32, pub y: i32, pub w: i32, pub h: i32 }

impl Rect {
    pub fn center(&self) -> (i32, i32) { (self.x + self.w / 2, self.y + self.h / 2) }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Img { pub mime: String, pub b64: String }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Out { pub text: String, pub image: Option<Img>, pub target: Option<Rect> }

impl<S: Into<String>> From<S> for Out { fn from(s: S) -> Self { Out { text: s.into(), ..Default::default() } } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Front { Cli, Voice }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask { pub text: String, pub from: Front, #[serde(default)] pub cwd: Option<PathBuf> }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State { Idle, Listening, Thinking, Acting, Closed }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ev", rename_all = "snake_case")]
pub enum Event {
    State { s: State },
    Level { v: f32 },
    Reply { text: String, done: bool, #[serde(skip_serializing_if = "Option::is_none")] at: Option<Rect> },
    Status { text: String },
    Confirm { id: u64, q: String, from: Front },
    Ask { ask: Ask },
    Job { id: u64, text: String, done: bool },
    Window { kind: String, id: String },
    Daemon { name: String, data: serde_json::Value },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Call { pub id: String, pub name: String, pub args: serde_json::Value }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Turn { pub text: String, pub calls: Vec<Call>, pub reasoning: Option<String>, pub thoughts: Vec<String>, pub tokens: (u32, u32) }

#[derive(Clone, Debug, PartialEq)]
pub enum Msg { User(String), Assistant(Turn), Tool { id: String, name: String, out: String }, Shot(Img) }

pub trait Model: Send + Sync {
    fn decides(&self) -> bool { false }
    fn turn<'a>(&'a self, sys: &'a str, hist: &'a [Msg], tools: &'a [Spec], on_text: &'a (dyn Fn(&str) + Sync))
        -> BoxFuture<'a, Result<Turn>>;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window { pub id: String, pub class: String, pub title: String, pub at: Rect, #[serde(default)] pub focused: bool }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Element { pub id: u32, pub kind: String, pub label: String, pub at: Rect }

pub trait Screen: Send + Sync {
    fn windows(&self) -> BoxFuture<'_, Result<Vec<Window>>>;
    fn look<'a>(&'a self, win: Option<&'a str>) -> BoxFuture<'a, Result<(Img, Vec<Element>, Window)>>;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Act {
    Click { x: i32, y: i32, #[serde(default)] button: u8 },
    Type { text: String },
    Key { combo: String },
    Scroll { x: i32, y: i32, dy: i32 },
    Focus,
    Border { color: Option<String> },
}

pub trait Input: Send + Sync {
    fn act<'a>(&'a self, win: &'a str, act: Act) -> BoxFuture<'a, Result<()>>;
}

pub trait Confirm: Send + Sync {
    fn ask<'a>(&'a self, from: Front, q: &'a str) -> BoxFuture<'a, bool>;
}

pub struct Shared {
    pub mem: Arc<dome_memory::Store>,
    pub events: broadcast::Sender<Event>,
    pub confirm: Arc<dyn Confirm>,
    pub screen: Option<Arc<dyn Screen>>,
    pub input: Option<Arc<dyn Input>>,
    pub state_dir: PathBuf,
    pub stop: AtomicBool,
}

#[derive(Clone)]
pub struct Ctx { pub s: Arc<Shared>, pub cwd: PathBuf, pub from: Front }

impl Ctx {
    pub fn emit(&self, e: Event) { let _ = self.s.events.send(e); }
    pub fn status(&self, t: impl Into<String>) { self.emit(Event::Status { text: t.into() }) }
    pub async fn confirm(&self, q: &str) -> bool { self.s.confirm.ask(self.from, q).await }
    pub fn stopped(&self) -> bool { self.s.stop.load(Ordering::Relaxed) }
    pub fn screen(&self) -> Result<&Arc<dyn Screen>> { self.s.screen.as_ref().ok_or_else(|| anyhow::anyhow!("no screen: dome-hypr not loaded")) }
    pub fn input(&self) -> Result<&Arc<dyn Input>> { self.s.input.as_ref().ok_or_else(|| anyhow::anyhow!("no input: dome-hypr not loaded")) }
}

pub fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
        .unwrap_or_else(|| home().join(fallback))
}
pub fn home() -> PathBuf { std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into()) }
pub fn data_dir() -> PathBuf { xdg("XDG_DATA_HOME", ".local/share").join("dome") }
pub fn state_dir() -> PathBuf { xdg("XDG_STATE_HOME", ".local/state").join("dome") }
pub fn config_dir() -> PathBuf { xdg("XDG_CONFIG_HOME", ".config").join("dome") }
pub fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("dome")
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
        let a: Act = serde_json::from_str(r#"{"do":"click","x":3,"y":4}"#).unwrap();
        assert_eq!(a, Act::Click { x: 3, y: 4, button: 0 });
    }
}
