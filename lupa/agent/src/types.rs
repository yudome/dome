use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use lupa_core::ids::{AgentId, ElementId};
use lupa_core::proto::{InputOp, op};
use lupa_eyes::{ElementIndex, ElementKind, Rect};
use lupa_hands::motion::Preset;
use lupa_mind::{ElementMark, Scene};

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

pub trait Clock: Send + Sync {
    fn now_ns(&self) -> u64;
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
    pub clock: Arc<dyn Clock>,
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
            clock: self.clock.clone(),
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
            clock: Arc::new(SystemClock),
        }
    }
}

pub trait InputOpSink: Send + Sync {
    fn emit(&self, op: InputOp);
}

impl<F> InputOpSink for F
where
    F: Fn(InputOp) + Send + Sync,
{
    fn emit(&self, op: InputOp) {
        self(op);
    }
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
    pub scene: Scene,
    pub elements: Vec<ElementInfo>,
    pub changed: Vec<Rect>,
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
        scene: Scene {
            screen_text: scene_text,
            elements: scene_elements,
        },
        elements,
        changed,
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
    pub tokens: u64,
}
