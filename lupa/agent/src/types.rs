use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lupa_core::ids::{AgentId, ElementId};
use lupa_core::proto::{InputOp, op};
use lupa_eyes::{ElementIndex, ElementKind, Rect};
use lupa_hands::motion::Preset;
use lupa_mind::{DaemonCatalog, ElementMark, Image, Scene, Usage};

pub const PALETTE_COUNT: u8 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerStatus {
    Idle,
    Thinking,
    Acting,
    Verifying,
    AwaitingConfirm,
    Paused,
    Locked,
    Done,
    Denied,
    BudgetExceeded,
    Cancelled,
    Stopped,
    Killed,
    Timeout,
    Error,
}

impl WorkerStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Thinking => "thinking",
            Self::Acting => "acting",
            Self::Verifying => "verifying",
            Self::AwaitingConfirm => "awaiting_confirm",
            Self::Paused => "paused",
            Self::Locked => "locked",
            Self::Done => "done",
            Self::Denied => "denied",
            Self::BudgetExceeded => "budget_exceeded",
            Self::Cancelled => "cancelled",
            Self::Stopped => "stopped",
            Self::Killed => "killed",
            Self::Timeout => "timeout",
            Self::Error => "error",
        }
    }
}

impl fmt::Display for WorkerStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CursorState {
    pub x: f32,
    pub y: f32,
    pub visible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub max_steps: u32,
    pub max_tokens: u64,
    pub max_wall_ms: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_steps: 16,
            max_tokens: 200_000,
            max_wall_ms: 600_000,
        }
    }
}

pub const HARD_MAX_STEPS: u32 = 10_000;
pub const HARD_MAX_TOKENS: u64 = 50_000_000;
pub const HARD_MAX_WALL_MS: u64 = 3_600_000;

impl Budget {
    pub fn for_request(base: Self, request: &str) -> Self {
        let text = request.to_ascii_lowercase();
        let mut budget = base;
        if let Some(ms) = parse_duration_ms(&text) {
            let ms = ms.min(HARD_MAX_WALL_MS);
            budget.max_wall_ms = budget.max_wall_ms.max(ms);
            let steps = (ms / 250).min(u64::from(HARD_MAX_STEPS)) as u32;
            budget.max_steps = budget.max_steps.max(steps);
            budget.max_tokens = budget.max_tokens.max(ms.saturating_mul(20));
        } else if is_open_ended(&text) {
            budget.max_wall_ms = HARD_MAX_WALL_MS;
            budget.max_steps = HARD_MAX_STEPS;
            budget.max_tokens = HARD_MAX_TOKENS;
        }
        budget.max_steps = budget.max_steps.min(HARD_MAX_STEPS);
        budget.max_tokens = budget.max_tokens.min(HARD_MAX_TOKENS);
        budget.max_wall_ms = budget.max_wall_ms.min(HARD_MAX_WALL_MS);
        budget
    }
}

pub(crate) fn parse_duration_ms(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        let Ok(value) = text[start..index].parse::<u64>() else {
            continue;
        };
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let unit_start = index;
        while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
            index += 1;
        }
        let factor = match &text[unit_start..index] {
            "s" | "sec" | "secs" | "second" | "seconds" => 1_000,
            "m" | "min" | "mins" | "minute" | "minutes" => 60_000,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3_600_000,
            _ => continue,
        };
        return Some(value.saturating_mul(factor));
    }
    None
}

fn is_open_ended(text: &str) -> bool {
    const MARKERS: &[&str] = &[
        "until",
        "play",
        "game",
        "keep ",
        "loop",
        "repeat",
        "forever",
        "nonstop",
        "continuous",
        "as long as",
        "while ",
        "every ",
        "balloon",
        "lit square",
        "sentence",
        "2048",
        "watch",
        "monitor",
    ];
    MARKERS.iter().any(|marker| text.contains(marker))
}

pub trait Delegator: Send + Sync {
    fn delegate(&self, task: &str, agent: AgentId, window: u64, color: u8);
}

pub trait Pointer: Send + Sync {
    fn point(
        &self,
        query: &str,
        agent: AgentId,
        window: u64,
        cursor: CursorState,
    ) -> Option<Rect>;
}

pub trait ToolToggle: Send + Sync {
    fn tool(&self, id: &str, on: bool);
}

pub trait Opener: Send + Sync {
    fn open(&self, app: &str, timeout: Duration) -> Result<(), String>;
}

pub trait DaemonBridge: Send + Sync {
    fn catalog(&self) -> Arc<DaemonCatalog>;
    fn execute(&self, name: &str, args: &str) -> Result<(), String>;
}

pub trait Clock: Send + Sync {
    fn now_ns(&self) -> u64;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameStamp {
    pub revision: u64,
    pub quiet_ms: u64,
}

pub trait FrameSignal: Send + Sync {
    fn frame_stamp(&self, window: u64) -> Option<FrameStamp>;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ns(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0)
    }
}

pub type Logger = Arc<dyn Fn(&str) + Send + Sync>;
pub type TaskFinished = Arc<dyn Fn(&str, &str) + Send + Sync>;

pub struct Config {
    pub budget: Budget,
    pub confirm_timeout_ms: u64,
    pub verify_timeout_ms: u32,
    pub pause_all_on_touch: bool,
    pub motion: Preset,
    pub max_workers: usize,
    pub delegator: Option<Arc<dyn Delegator>>,
    pub pointer: Option<Arc<dyn Pointer>>,
    pub tool: Option<Arc<dyn ToolToggle>>,
    pub opener: Option<Arc<dyn Opener>>,
    pub daemon: Option<Arc<dyn DaemonBridge>>,
    pub open_timeout_ms: u64,
    pub clock: Arc<dyn Clock>,
    pub frames: Option<Arc<dyn FrameSignal>>,
    pub logger: Option<Logger>,
    pub task_finished: Option<TaskFinished>,
}

impl Clone for Config {
    fn clone(&self) -> Self {
        Self {
            budget: self.budget,
            confirm_timeout_ms: self.confirm_timeout_ms,
            verify_timeout_ms: self.verify_timeout_ms,
            pause_all_on_touch: self.pause_all_on_touch,
            motion: self.motion,
            max_workers: self.max_workers,
            delegator: self.delegator.clone(),
            pointer: self.pointer.clone(),
            tool: self.tool.clone(),
            opener: self.opener.clone(),
            daemon: self.daemon.clone(),
            open_timeout_ms: self.open_timeout_ms,
            clock: self.clock.clone(),
            frames: self.frames.clone(),
            logger: self.logger.clone(),
            task_finished: self.task_finished.clone(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            budget: Budget::default(),
            confirm_timeout_ms: 5000,
            verify_timeout_ms: 1500,
            pause_all_on_touch: false,
            motion: Preset::Fast,
            max_workers: 16,
            delegator: None,
            pointer: None,
            tool: None,
            opener: None,
            daemon: None,
            open_timeout_ms: 10_000,
            clock: Arc::new(SystemClock),
            frames: None,
            logger: None,
            task_finished: None,
        }
    }
}

pub trait InputOpSink: Send + Sync {
    fn emit(&self, op: InputOp);
    fn try_emit(&self, op: InputOp) -> Result<(), String> {
        self.emit(op);
        Ok(())
    }
}

impl<F> InputOpSink for F
where
    F: Fn(InputOp) + Send + Sync,
{
    fn emit(&self, op: InputOp) {
        self(op);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowSummary {
    pub id: u64,
    pub title: String,
    pub app: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerPlan {
    pub request: String,
    pub window: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub workers: Vec<WorkerPlan>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ElementInfo {
    pub id: ElementId,
    pub rect: Rect,
    pub kind: ElementKind,
    pub text: Option<String>,
    pub icon_label: Option<String>,
}

impl ElementInfo {
    pub fn label(&self) -> Option<&str> {
        self.text.as_deref().or(self.icon_label.as_deref())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Observation {
    pub window: u64,
    pub window_title: String,
    pub window_app: String,
    pub scene: Scene,
    pub elements: Vec<ElementInfo>,
    pub changed: Vec<Rect>,
    pub image: Option<Arc<Image>>,
    pub focused_composer: bool,
    pub frame_revision: Option<u64>,
}

pub fn observe(index: &ElementIndex, window: u64, screen_text: &str) -> Observation {
    observe_changed(index, window, screen_text, Vec::new())
}

pub fn observe_changed(
    index: &ElementIndex,
    window: u64,
    screen_text: &str,
    changed: Vec<Rect>,
) -> Observation {
    let mut marks = String::new();
    index.render_marks(window, &mut marks);
    let scene_text = if screen_text.is_empty() {
        marks
    } else {
        screen_text.to_owned()
    };
    let mut elements = Vec::new();
    let mut scene_elements = Vec::new();
    for el in index.elements(window) {
        elements.push(ElementInfo {
            id: el.id,
            rect: el.rect,
            kind: el.kind,
            text: el.text.clone(),
            icon_label: el.icon_label.clone(),
        });
        let text = el
            .text
            .clone()
            .or_else(|| el.icon_label.clone())
            .unwrap_or_else(|| el.kind.to_string());
        scene_elements.push(ElementMark { id: el.id.0, text });
    }
    Observation {
        window,
        window_title: String::new(),
        window_app: String::new(),
        scene: Scene {
            screen_text: scene_text,
            elements: scene_elements,
        },
        elements,
        changed,
        image: None,
        focused_composer: false,
        frame_revision: None,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeldInputs {
    pub keys: BTreeSet<u32>,
    pub buttons: BTreeSet<u32>,
}

impl HeldInputs {
    pub fn track(&mut self, op: &InputOp) {
        match op.kind {
            op::KEY_DOWN => {
                self.keys.insert(op.code);
            }
            op::KEY_UP => {
                self.keys.remove(&op.code);
            }
            op::BUTTON_DOWN => {
                self.buttons.insert(op.code);
            }
            op::BUTTON_UP => {
                self.buttons.remove(&op.code);
            }
            _ => {}
        }
    }

    pub fn release_ops(
        &mut self,
        agent: AgentId,
        window: u64,
        cursor: CursorState,
    ) -> Vec<InputOp> {
        let mut ops = Vec::new();
        for code in std::mem::take(&mut self.keys) {
            ops.push(raw_op(op::KEY_UP, agent, window, cursor, code));
        }
        for code in std::mem::take(&mut self.buttons) {
            ops.push(raw_op(op::BUTTON_UP, agent, window, cursor, code));
        }
        ops
    }
}

fn raw_op(kind: u32, agent: AgentId, window: u64, cursor: CursorState, code: u32) -> InputOp {
    InputOp {
        kind,
        agent,
        flags: 0,
        window,
        timestamp_ns: 0,
        x: cursor.x,
        y: cursor.y,
        code,
        reserved: 0,
        payload: [0; 24],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerReport {
    pub agent: AgentId,
    pub color: u8,
    pub status: WorkerStatus,
    pub steps: u32,
    pub tokens: Usage,
}
