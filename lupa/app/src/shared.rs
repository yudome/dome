use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use lupa_agent::{
    CursorState, DaemonBridge, FrameSignal, FrameStamp, HeldInputs, InputOpSink, LupaState,
    Opener, Orchestrator, Pointer, StateSink, ToolToggle, WindowSummary, observe_changed,
};
use lupa_core::ids::{AgentId, ElementId};
use lupa_core::proto::{InputOp, op};
use lupa_engine::{Placements, VramStatus};
use lupa_eyes::a11y::{A11ySnapshot, A11yTarget, WindowQuery};
use lupa_eyes::{Detection, ElementIndex, ElementKind, Rect, Rgba, Source, WaitCondition, WaiterId};
use lupa_hands::motion::Point;
use lupa_ink::{InkBoard, Stroke as InkStroke};
use lupa_hands::{Batch, Button};
use lupa_mcp::{Ack, AgentHandle, ControlError, Elements, WaitOutcome, WindowInfo};
use lupa_mind::{DaemonCatalog, Image};
use serde_json::{Value, json};

use crate::a11y::{A11yAction, A11yProvider, filter_canvas};
use crate::capture::WindowSpec;
use crate::cursor::CursorPump;
use crate::daemon::DaemonLink;
use crate::diag;
use crate::engine::EngineHandle;
use crate::omni::DirectActions;
use crate::plugin::PluginLink;
use crate::point;
use crate::util::{Mailbox, Shutdown, truncate_bytes};

pub struct ExternalCursor {
    pub window: u64,
    pub cursor: CursorState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowSource {
    Ocr,
    A11y,
}

impl WindowSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ocr => "ocr",
            Self::A11y => "a11y",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Bubble {
    pub id: u64,
    pub agent: u64,
    pub kind: &'static str,
    pub text: String,
    pub ts_ms: u64,
}

struct AgentBubbleState {
    status: String,
    window: u64,
    last_emit: Option<Instant>,
}

#[derive(Clone, Debug)]
pub(crate) struct RequestInk {
    window: u64,
    strokes: Vec<InkStroke>,
    a11y_hits: Vec<Option<point::InkHit>>,
    text: String,
}

pub struct AppState {
    pub orchestrator: LupaState,
    pub external_cursors: BTreeMap<AgentId, ExternalCursor>,
    pub listening: bool,
    pub levels: [f64; 5],
    pub transcript: String,
    pub partial: String,
    pub target_window: String,
    pub target_agent: String,
    pub strokes: Vec<Value>,
    pub commands: Vec<Value>,
    pub commands_pending: bool,
    pub omni_loaded: bool,
    pub window_sources: BTreeMap<u64, WindowSource>,
    pub placements: Placements,
    pub vram: VramStatus,
    pub bubbles: Vec<Bubble>,
    pub active_tools: BTreeSet<String>,
    pub thinking: bool,
    pub memory_count: usize,
    pub memory_paused: bool,
    pub memory_items: Vec<Value>,
}

impl AppState {
    fn new() -> Self {
        Self {
            orchestrator: LupaState {
                agents: Vec::new(),
                confirm: None,
                autonomous: false,
            },
            external_cursors: BTreeMap::new(),
            listening: false,
            levels: [0.0; 5],
            transcript: String::new(),
            partial: String::new(),
            target_window: String::new(),
            target_agent: String::new(),
            strokes: Vec::new(),
            commands: Vec::new(),
            commands_pending: false,
            omni_loaded: false,
            window_sources: BTreeMap::new(),
            placements: Placements::default(),
            vram: VramStatus::default(),
            bubbles: Vec::new(),
            active_tools: BTreeSet::new(),
            thinking: false,
            memory_count: 0,
            memory_paused: false,
            memory_items: Vec::new(),
        }
    }
}

struct IndexState {
    index: ElementIndex,
    generation: u64,
    fired: Vec<WaiterId>,
}

pub struct IndexShared {
    state: Mutex<IndexState>,
    cv: Condvar,
}

struct LevelsGate {
    last_ns: Option<u64>,
    silent: Option<bool>,
}

impl LevelsGate {
    fn allow(&mut self, t_ns: u64, levels: &[f32; 5]) -> bool {
        let silent = levels.iter().all(|level| level.abs() < 0.005);
        if self.silent == Some(silent) && silent {
            return false;
        }
        if let Some(last) = self.last_ns
            && t_ns.saturating_sub(last) < 33_333_333
        {
            return false;
        }
        self.last_ns = Some(t_ns);
        self.silent = Some(silent);
        true
    }
}

struct HeldAgent {
    inputs: HeldInputs,
    cursor: CursorState,
    window: u64,
}

#[derive(Clone)]
struct WindowPerception {
    source: Option<WindowSource>,
    canvas: Option<Rect>,
    targets: BTreeMap<ElementId, (A11yTarget, ElementKind)>,
    generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PerceptionView {
    Pending,
    Ocr,
    A11y { canvas: Option<Rect> },
}

#[derive(Clone, Debug, Default)]
struct WindowMeta {
    pid: u32,
    title: String,
    app: String,
}

struct PendingClick {
    down: InputOp,
    up: Option<InputOp>,
    window: u64,
    target: A11yTarget,
    kind: ElementKind,
}

#[derive(Default)]
struct AgentA11yBatch {
    pending_click: Option<PendingClick>,
    text_ops: Vec<InputOp>,
    last_field: Option<(u64, A11yTarget, ElementKind)>,
}

enum A11yIntercept {
    Pass(InputOp),
    Suppress,
    Emit(Vec<InputOp>),
    Action(A11yAction),
}

pub struct Shared {
    pub(crate) plugin: PluginLink,
    pub(crate) daemon: DaemonLink,
    pub(crate) cursor: CursorPump,
    pub(crate) shutdown: Shutdown,
    engine: Mutex<Option<EngineHandle>>,
    state: Mutex<AppState>,
    state_push: Mutex<()>,
    index: IndexShared,
    windows: Mutex<BTreeSet<u64>>,
    windows_cv: Condvar,
    last_window: AtomicU64,
    held: Mutex<BTreeMap<AgentId, HeldAgent>>,
    next_agent_id: AtomicU16,
    next_color: AtomicU8,
    log_dir: PathBuf,
    capture_wake: Mailbox<()>,
    ink_wake: Mailbox<()>,
    gemma_generating: AtomicUsize,
    levels_gate: Mutex<LevelsGate>,
    ink: Mutex<InkBoard>,
    stroke_ttl: Mutex<Duration>,
    stroke_fade: Mutex<Duration>,
    point_radius: Mutex<f32>,
    target_windows: Mutex<BTreeSet<u64>>,
    window_sizes: Mutex<BTreeMap<u64, (u32, u32)>>,
    window_origins: Mutex<BTreeMap<u64, (i32, i32)>>,
    window_meta: Mutex<BTreeMap<u64, WindowMeta>>,
    latest_frames: Mutex<BTreeMap<u64, Arc<point::GroundFrame>>>,
    pending_ink: Mutex<BTreeSet<u64>>,
    active_ink: Mutex<Option<RequestInk>>,
    direct_actions: Mutex<Option<Arc<DirectActions>>>,
    focused_window: AtomicU64,
    last_marks: Mutex<BTreeMap<u64, String>>,
    perceptions: Mutex<BTreeMap<u64, WindowPerception>>,
    act_via_a11y: AtomicBool,
    input_lock: AtomicU8,
    input_cancel: AtomicU64,
    vision: AtomicBool,
    a11y_provider: Mutex<Option<Arc<dyn A11yProvider>>>,
    a11y_actions: Mutex<Option<Sender<A11yAction>>>,
    a11y_batches: Mutex<BTreeMap<AgentId, AgentA11yBatch>>,
    next_bubble: AtomicU64,
    bubble_tracker: Mutex<BTreeMap<u64, AgentBubbleState>>,
    bubble_status_interval: Mutex<Duration>,
    memory: Mutex<Option<Arc<crate::memory::MemoryService>>>,
    daemon_catalog: Mutex<Arc<DaemonCatalog>>,
}

const INPUT_UNKNOWN: u8 = 0;
const INPUT_LOCKED: u8 = 1;
const INPUT_UNLOCKED: u8 = 2;

fn is_release_op(op: InputOp) -> bool {
    op.kind == op::KEY_UP || op.kind == op::BUTTON_UP
}

const DISALLOWED_DAEMON_COMMANDS: [&str; 2] = ["lockscreen.unlock", "settings.set"];

fn daemon_command_allowed(name: &str) -> bool {
    let normalized = name.trim().to_ascii_lowercase();
    normalized != "lupa"
        && !normalized.starts_with("lupa.")
        && !DISALLOWED_DAEMON_COMMANDS.contains(&normalized.as_str())
}

pub(crate) fn redacted_args(raw: &str) -> String {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(map)) => {
            let mut redacted = serde_json::Map::new();
            for key in map.keys() {
                redacted.insert(key.clone(), Value::String("[redacted]".to_owned()));
            }
            Value::Object(redacted).to_string()
        }
        _ => "[redacted]".to_owned(),
    }
}

fn terminal_status(status: &str) -> bool {
    matches!(
        status,
        "done"
            | "stopped"
            | "killed"
            | "cancelled"
            | "denied"
            | "budget_exceeded"
            | "timeout"
            | "error"
    ) || status.starts_with("error:")
}

fn clamp_f32(value: f32) -> f64 {
    if value.is_finite() {
        (value as f64).clamp(-999_999.0, 999_999.0)
    } else {
        0.0
    }
}

fn duration_ns(duration: Duration) -> u64 {
    duration.as_nanos().min(u128::from(u64::MAX)) as u64
}

fn agent_thinking(state: &LupaState) -> bool {
    state
        .agents
        .iter()
        .any(|agent| matches!(agent.status.as_str(), "thinking" | "verifying"))
}

pub(crate) struct ThinkingGuard<'a> {
    shared: &'a Shared,
}

impl Drop for ThinkingGuard<'_> {
    fn drop(&mut self) {
        self.shared.gemma_end();
    }
}

fn normalize_phrase_text(text: &str) -> String {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ")
}

fn agent_json(agent: &lupa_agent::AgentState, window: u64, cursor: CursorState) -> Value {
    json!({
        "id": agent.id.0.to_string(),
        "name": truncate_bytes(&agent.name, 128),
        "color": u64::from(agent.color % 6),
        "status": truncate_bytes(&agent.status, 64),
        "action": agent.action.as_str(),
        "window": truncate_bytes(&window.to_string(), 128),
        "steps": agent.steps,
        "tokens": {
            "input": agent.tokens.input_tokens,
            "output": agent.tokens.output_tokens,
            "cached": agent.tokens.cached_tokens
        },
        "cursor": {
            "x": clamp_f32(cursor.x),
            "y": clamp_f32(cursor.y),
            "visible": cursor.visible
        }
    })
}

fn encode_png_image(frame: &Rgba) -> Option<Arc<Image>> {
    let expected = (frame.width as usize)
        .checked_mul(frame.height as usize)?
        .checked_mul(4)?;
    if frame.width == 0 || frame.height == 0 || frame.data.len() < expected {
        return None;
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, frame.width, frame.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&frame.data[..expected]).ok()?;
    writer.finish().ok()?;
    Some(Arc::new(Image::png(out)))
}

impl FrameSignal for Shared {
    fn frame_stamp(&self, window: u64) -> Option<FrameStamp> {
        Shared::frame_stamp(self, window)
    }
}

impl Shared {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        plugin: PluginLink,
        daemon: DaemonLink,
        cursor: CursorPump,
        shutdown: Shutdown,
        log_dir: PathBuf,
        capture_wake: Mailbox<()>,
        ink_wake: Mailbox<()>,
    ) -> Self {
        Self {
            plugin,
            daemon,
            cursor,
            shutdown,
            engine: Mutex::new(None),
            state: Mutex::new(AppState::new()),
            state_push: Mutex::new(()),
            index: IndexShared {
                state: Mutex::new(IndexState {
                    index: ElementIndex::new(),
                    generation: 0,
                    fired: Vec::new(),
                }),
                cv: Condvar::new(),
            },
            windows: Mutex::new(BTreeSet::new()),
            windows_cv: Condvar::new(),
            last_window: AtomicU64::new(0),
            held: Mutex::new(BTreeMap::new()),
            next_agent_id: AtomicU16::new(0x8000),
            next_color: AtomicU8::new(0),
            log_dir,
            capture_wake,
            ink_wake,
            gemma_generating: AtomicUsize::new(0),
            levels_gate: Mutex::new(LevelsGate {
                last_ns: None,
                silent: None,
            }),
            ink: Mutex::new(InkBoard::new()),
            stroke_ttl: Mutex::new(point::DEFAULT_STROKE_TTL),
            stroke_fade: Mutex::new(point::DEFAULT_STROKE_FADE),
            point_radius: Mutex::new(point::DEFAULT_POINT_RADIUS),
            target_windows: Mutex::new(BTreeSet::new()),
            window_sizes: Mutex::new(BTreeMap::new()),
            window_origins: Mutex::new(BTreeMap::new()),
            window_meta: Mutex::new(BTreeMap::new()),
            latest_frames: Mutex::new(BTreeMap::new()),
            pending_ink: Mutex::new(BTreeSet::new()),
            active_ink: Mutex::new(None),
            direct_actions: Mutex::new(None),
            focused_window: AtomicU64::new(0),
            last_marks: Mutex::new(BTreeMap::new()),
            perceptions: Mutex::new(BTreeMap::new()),
            act_via_a11y: AtomicBool::new(false),
            input_lock: AtomicU8::new(0),
            input_cancel: AtomicU64::new(0),
            vision: AtomicBool::new(false),
            a11y_provider: Mutex::new(None),
            a11y_actions: Mutex::new(None),
            a11y_batches: Mutex::new(BTreeMap::new()),
            next_bubble: AtomicU64::new(1),
            bubble_tracker: Mutex::new(BTreeMap::new()),
            bubble_status_interval: Mutex::new(Duration::from_millis(1500)),
            memory: Mutex::new(None),
            daemon_catalog: Mutex::new(Arc::new(DaemonCatalog::default())),
        }
    }

    pub fn set_daemon_catalog(&self, catalog: DaemonCatalog) {
        *self.daemon_catalog.lock().unwrap() = Arc::new(catalog);
    }

    pub fn daemon_catalog(&self) -> Arc<DaemonCatalog> {
        self.daemon_catalog.lock().unwrap().clone()
    }

    pub fn log_dir(&self) -> &Path {
        &self.log_dir
    }

    pub fn log_app(&self, message: &str) {
        diag::line(&self.log_dir, "lupa.log", message);
    }

    pub fn log_debug(&self, message: &str) {
        diag::debug(&self.log_dir, "lupa.log", message);
    }

    pub fn capture_wake_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.capture_wake.wake_fd()
    }

    pub fn take_capture_wake(&self) {
        self.capture_wake.clear_wake();
    }

    pub fn notify_capture(&self) {
        self.capture_wake.send(());
    }

    pub fn ink_wake_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.ink_wake.wake_fd()
    }

    pub fn take_ink_wake(&self) {
        self.ink_wake.clear_wake();
    }

    pub fn notify_ink(&self) {
        self.ink_wake.send(());
    }

    pub fn set_stroke_timing(&self, ttl: Duration, fade: Duration) {
        *self.stroke_ttl.lock().unwrap() = ttl;
        *self.stroke_fade.lock().unwrap() = fade;
    }

    pub fn set_point_radius(&self, radius: f32) {
        *self.point_radius.lock().unwrap() = radius;
    }

    pub fn set_latest_frame(&self, window: u64, image: Rgba, scale: f32) {
        if window == 0 || !scale.is_finite() || scale <= 0.0 {
            return;
        }
        let mut frames = self.latest_frames.lock().unwrap();
        let (revision, changed_at) = match frames.get(&window) {
            Some(old)
                if old.image.width == image.width
                    && old.image.height == image.height
                    && old.image.data == image.data =>
            {
                (old.revision, old.changed_at)
            }
            Some(old) => (old.revision.wrapping_add(1), Instant::now()),
            None => (1, Instant::now()),
        };
        frames.insert(
            window,
            Arc::new(point::GroundFrame {
                image,
                scale,
                revision,
                changed_at,
            }),
        );
    }

    pub fn set_vision(&self, vision: bool) {
        self.vision.store(vision, Ordering::Relaxed);
    }

    fn observation_image(&self, window: u64) -> Option<Arc<Image>> {
        if !self.vision.load(Ordering::Relaxed) {
            return None;
        }
        let frame = self.latest_frames.lock().unwrap().get(&window).cloned()?;
        encode_png_image(&frame.image)
    }

    pub(crate) fn set_direct_actions(&self, direct: Arc<DirectActions>) {
        *self.direct_actions.lock().unwrap() = Some(direct);
    }

    pub(crate) fn direct_actions(&self) -> Option<Arc<DirectActions>> {
        self.direct_actions.lock().unwrap().clone()
    }

    fn window_origin(&self, window: u64) -> (i32, i32) {
        self.window_origins
            .lock()
            .unwrap()
            .get(&window)
            .copied()
            .unwrap_or((0, 0))
    }

    fn screen_bounds(&self) -> Rect {
        let sizes = self.window_sizes.lock().unwrap();
        let origins = self.window_origins.lock().unwrap();
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;
        for (id, &(width, height)) in sizes.iter() {
            let (ox, oy) = origins.get(id).copied().unwrap_or((0, 0));
            min_x = min_x.min(ox);
            min_y = min_y.min(oy);
            max_x = max_x.max(ox.saturating_add(width as i32));
            max_y = max_y.max(oy.saturating_add(height as i32));
        }
        if min_x == i32::MAX {
            Rect::new(0, 0, 16_384, 16_384)
        } else {
            Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
        }
    }

    fn refresh_thinking(&self) {
        let changed = {
            let mut state = self.state.lock().unwrap();
            let next = self.gemma_generating.load(Ordering::Acquire) > 0
                || agent_thinking(&state.orchestrator);
            if state.thinking == next {
                false
            } else {
                state.thinking = next;
                true
            }
        };
        if changed {
            self.push_state();
        }
    }

    pub(crate) fn gemma_begin(&self) {
        self.gemma_generating.fetch_add(1, Ordering::AcqRel);
        self.refresh_thinking();
    }

    pub(crate) fn gemma_end(&self) {
        let _ = self
            .gemma_generating
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                Some(count.saturating_sub(1))
            });
        self.refresh_thinking();
    }

    pub(crate) fn thinking_guard(&self) -> ThinkingGuard<'_> {
        self.gemma_begin();
        ThinkingGuard { shared: self }
    }

    pub fn set_tool_active(&self, id: &str, on: bool) -> bool {
        let known = {
            let state = self.state.lock().unwrap();
            state.commands.iter().any(|command| {
                command.get("tool").and_then(Value::as_bool) == Some(true)
                    && command.get("id").and_then(Value::as_str) == Some(id)
            })
        };
        if !known {
            return false;
        }
        let changed = {
            let mut state = self.state.lock().unwrap();
            if on {
                state.active_tools.insert(id.to_owned())
            } else {
                state.active_tools.remove(id)
            }
        };
        if changed {
            self.push_state();
        }
        changed
    }

    pub fn toggle_tool_intent(&self, text: &str) -> bool {
        let normalized = normalize_phrase_text(text);
        let normalized = normalized.strip_prefix("lupa ").unwrap_or(&normalized);
        let commands = self.state.lock().unwrap().commands.clone();
        for command in commands {
            if command.get("tool").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let Some(id) = command.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(phrases) = command.get("phrases").and_then(Value::as_array) else {
                continue;
            };
            for phrase in phrases {
                let Some(phrase) = phrase.as_str() else {
                    continue;
                };
                let phrase = normalize_phrase_text(phrase);
                if phrase.is_empty()
                    || (normalized != phrase
                        && !normalized.ends_with(&format!(" {phrase}")))
                {
                    continue;
                }
                let off = phrase
                    .split_whitespace()
                    .next()
                    .is_some_and(|word| matches!(word, "stop" | "off" | "disable"));
                self.set_tool_active(id, !off);
                return true;
            }
        }
        false
    }

    pub fn add_user_stroke(&self, ink: &Value) -> bool {
        let screen = self.screen_bounds();
        let Some(points) = point::parse_user_ink(ink, screen) else {
            return false;
        };
        let now_ns = lupa_core::clock::now_ns();
        let ttl_ns = duration_ns(*self.stroke_ttl.lock().unwrap());
        let id = {
            let mut board = self.ink.lock().unwrap();
            let id = board.next_id();
            board.push(InkStroke {
                id,
                agent: None,
                points,
            });
            board.consume(&[id], now_ns, ttl_ns);
            id
        };
        self.pending_ink.lock().unwrap().insert(id);
        self.sync_strokes(now_ns);
        self.notify_ink();
        true
    }

    pub fn clear_lupa_strokes(&self) {
        let now_ns = lupa_core::clock::now_ns();
        let had = {
            let mut board = self.ink.lock().unwrap();
            let ids: Vec<u64> = board
                .iter()
                .filter(|entry| entry.stroke.agent.is_some())
                .map(|entry| entry.stroke.id)
                .collect();
            if ids.is_empty() {
                false
            } else {
                board.fade(&ids, now_ns, 0);
                board.expire(now_ns);
                true
            }
        };
        if had {
            self.sync_strokes(now_ns);
            self.notify_ink();
        }
    }

    pub(crate) fn prepare_request_ink(&self, window: u64) -> Option<RequestInk> {
        let window = if window != 0 {
            window
        } else {
            self.target_window()
        };
        let now_ns = lupa_core::clock::now_ns();
        let fade_ns = duration_ns(*self.stroke_fade.lock().unwrap());
        let strokes = {
            let mut board = self.ink.lock().unwrap();
            let pending = self.pending_ink.lock().unwrap().clone();
            let mut ids = Vec::new();
            let mut strokes = Vec::new();
            for id in pending {
                let Some(entry) = board.iter().find(|entry| entry.stroke.id == id) else {
                    continue;
                };
                if entry.stroke.agent.is_some() {
                    continue;
                }
                if entry
                    .fading_until
                    .is_some_and(|deadline| now_ns >= deadline)
                {
                    continue;
                }
                ids.push(id);
                strokes.push(entry.stroke.clone());
            }
            if !ids.is_empty() {
                board.fade(&ids, now_ns, fade_ns);
                let mut pending = self.pending_ink.lock().unwrap();
                for id in &ids {
                    pending.remove(id);
                }
            }
            strokes
        };
        if strokes.is_empty() {
            *self.active_ink.lock().unwrap() = None;
            return None;
        }
        let origin = self.window_origin(window);
        let elements = {
            let index = self.index.state.lock().unwrap();
            index.index.elements(window).to_vec()
        };
        let mut a11y_hits = Vec::with_capacity(strokes.len());
        let mut lines = Vec::with_capacity(strokes.len() + 1);
        lines.push("User ink context:".to_owned());
        for (index, stroke) in strokes.iter().enumerate() {
            let hit = point::element_under_stroke(&elements, &stroke.points, origin, false);
            let a11y = point::element_under_stroke(&elements, &stroke.points, origin, true);
            match &hit {
                Some(hit) => lines.push(format!(
                    "stroke {}: {} ({}) at {},{} {}x{}",
                    index + 1,
                    hit.label,
                    hit.kind,
                    hit.rect.x,
                    hit.rect.y,
                    hit.rect.w,
                    hit.rect.h
                )),
                None => lines.push(format!("stroke {}: no element", index + 1)),
            }
            a11y_hits.push(a11y);
        }
        let context = RequestInk {
            window,
            strokes,
            a11y_hits,
            text: lines.join("\n"),
        };
        *self.active_ink.lock().unwrap() = Some(context.clone());
        self.sync_strokes(now_ns);
        self.notify_ink();
        Some(context)
    }

    pub(crate) fn click_this_target(&self, text: &str, window: u64) -> Option<ElementId> {
        if !matches!(
            normalize_phrase_text(text).as_str(),
            "click this" | "click it" | "click that"
        ) {
            return None;
        }
        let context = self.active_ink.lock().unwrap().clone()?;
        if window != 0 && context.window != 0 && context.window != window {
            return None;
        }
        context
            .a11y_hits
            .iter()
            .flatten()
            .find(|hit| hit.source == Source::Accessibility)
            .map(|hit| hit.id)
    }

    pub(crate) fn clear_active_ink(&self) {
        *self.active_ink.lock().unwrap() = None;
    }

    pub(crate) fn gemma_context_text(&self) -> Option<String> {
        self.active_ink
            .lock()
            .unwrap()
            .as_ref()
            .map(|context| context.text.clone())
            .filter(|text| !text.is_empty())
    }

    pub(crate) fn composite_ink_frame(&self, window: u64) -> Option<Rgba> {
        let context = self.active_ink.lock().unwrap().clone()?;
        let target = if context.window != 0 {
            context.window
        } else {
            window
        };
        let frame = self.latest_frames.lock().unwrap().get(&target).cloned()?;
        let mut image = frame.image.clone();
        let origin = self.window_origin(target);
        point::composite_user_ink(&mut image, frame.scale, origin, &context.strokes);
        Some(image)
    }

    pub(crate) fn send_gemma_frame(&self, engine: &EngineHandle) -> Result<(), String> {
        let Some(frame) = self.composite_ink_frame(0) else {
            return Ok(());
        };
        engine.ensure_omni_loaded()?;
        engine.send_omni_frame(lupa_core::clock::now_ns(), &frame)
    }

    pub fn target_windows(&self) -> Vec<u64> {
        self.target_windows
            .lock()
            .unwrap()
            .iter()
            .copied()
            .collect()
    }

    pub fn note_target_window(&self, window: u64) {
        if window == 0 {
            return;
        }
        let mut windows = self.target_windows.lock().unwrap();
        if windows.insert(window) {
            drop(windows);
            self.notify_capture();
        }
    }

    pub fn note_focus(&self, window: u64) {
        if window != 0 {
            self.focused_window.store(window, Ordering::Relaxed);
        }
    }

    pub fn set_bubble_status_interval(&self, interval: Duration) {
        *self.bubble_status_interval.lock().unwrap() = interval;
    }

    pub fn push_bubble(&self, agent: u64, kind: &'static str, text: &str) -> bool {
        let changed = {
            let mut state = self.state.lock().unwrap();
            add_bubble(&mut state.bubbles, &self.next_bubble, agent, kind, text)
        };
        if changed && kind == "say" {
            let mut tracker = self.bubble_tracker.lock().unwrap();
            tracker
                .entry(agent)
                .or_insert_with(|| AgentBubbleState {
                    status: String::new(),
                    window: 0,
                    last_emit: None,
                })
                .last_emit = Some(Instant::now());
        }
        if changed {
            self.push_state();
        }
        changed
    }

    pub fn say(&self, agent: u64, text: &str) -> bool {
        let changed = self.push_bubble(agent, "say", text);
        if changed
            && let Some(engine) = self.engine()
            && engine.omni_loaded()
            && let Err(error) =
                engine.omni_text(lupa_core::clock::now_ns(), &format!("lupa: {text}"))
        {
            self.log_app(&format!("omni say: {error}"));
        }
        changed
    }

    pub fn say_for_current_thread(&self, text: &str) -> bool {
        let agent = std::thread::current()
            .name()
            .and_then(|name| name.strip_prefix("lupa-agent-"))
            .and_then(|value| value.parse::<usize>().ok())
            .and_then(|index| {
                let state = self.state.lock().unwrap();
                state
                    .orchestrator
                    .agents
                    .get(index.saturating_sub(1))
                    .map(|agent| agent.id.0 as u64)
            })
            .unwrap_or(0);
        self.say(agent, text)
    }

    fn resolve_point(&self, window: u64, query: &str) -> Option<(Rect, String)> {
        let query = query.trim();
        if query.is_empty() {
            return None;
        }
        let matched = {
            let index = self.index.state.lock().unwrap();
            point::match_a11y(index.index.elements(window), query)
        };
        if matched.is_some() {
            return matched;
        }
        let engine = self.engine()?;
        if !engine.omni_available() {
            return None;
        }
        let frame = self.latest_frames.lock().unwrap().get(&window).cloned()?;
        let mut image = frame.image.clone();
        if let Some(context) = self.active_ink.lock().unwrap().clone()
            && (context.window == 0 || context.window == window)
        {
            let origin = self.window_origin(window);
            point::composite_user_ink(&mut image, frame.scale, origin, &context.strokes);
        }
        engine.ensure_omni_loaded().ok()?;
        let _ = engine.send_omni_frame(lupa_core::clock::now_ns(), &image);
        let mut prompt = lupa_mind::grounding::prompt(query);
        if let Some(context) = self.gemma_context_text() {
            prompt.push_str("\n\n");
            prompt.push_str(&context);
        }
        let _thinking = self.thinking_guard();
        let (answer, _usage) = engine
            .ask_gemma(
                &prompt,
                Some(lupa_mind::grounding::GRAMMAR),
                1.0,
                true,
                point::GROUND_TIMEOUT,
            )
            .ok()?;
        drop(_thinking);
        let point = lupa_mind::grounding::parse(&answer)?;
        let (x, y) = lupa_mind::grounding::point_to_window(
            point,
            frame.image.width,
            frame.image.height,
            frame.scale,
        )?;
        let snapped = {
            let index = self.index.state.lock().unwrap();
            point::snap_element(index.index.elements(window), x, y)
        };
        if let Some((bounds, label)) = snapped {
            let label = if label.trim().is_empty() {
                query.to_owned()
            } else {
                label
            };
            return Some((bounds, label));
        }
        let radius = *self.point_radius.lock().unwrap();
        Some((point::point_bounds(x, y, radius), query.to_owned()))
    }

    pub fn point_out(
        &self,
        query: &str,
        agent: AgentId,
        window: u64,
        cursor: CursorState,
    ) -> Option<Rect> {
        let window = if window != 0 {
            window
        } else {
            self.target_window()
        };
        let trimmed = query.trim();
        let Some((bounds, label)) = self.resolve_point(window, trimmed) else {
            let text = if trimmed.is_empty() {
                "I can't find that".to_owned()
            } else {
                format!("I can't find {trimmed}")
            };
            self.say(agent.0 as u64, &text);
            return None;
        };
        let size = self.window_sizes.lock().unwrap().get(&window).copied();
        let text = point::bubble_text(&label, bounds, size);
        self.say(agent.0 as u64, &text);
        self.push_stroke(agent, bounds, cursor);
        Some(bounds)
    }

    fn push_stroke(&self, agent: AgentId, bounds: Rect, cursor: CursorState) {
        let now_ns = lupa_core::clock::now_ns();
        let ttl_ns = duration_ns(*self.stroke_ttl.lock().unwrap());
        let annotation = point::annotation_for(bounds, cursor);
        {
            let mut board = self.ink.lock().unwrap();
            let id = board.next_id();
            board.push(annotation.stroke(id, agent));
            board.consume(&[id], now_ns, ttl_ns);
        }
        self.sync_strokes(now_ns);
        self.notify_ink();
    }

    pub fn clear_strokes(&self) {
        let had = {
            let mut board = self.ink.lock().unwrap();
            if board.is_empty() {
                false
            } else {
                let ids: Vec<u64> = board.iter().map(|entry| entry.stroke.id).collect();
                board.consume(&ids, u64::MAX, 0);
                board.expire(u64::MAX);
                true
            }
        };
        self.pending_ink.lock().unwrap().clear();
        *self.active_ink.lock().unwrap() = None;
        if had {
            self.sync_strokes(lupa_core::clock::now_ns());
            self.notify_ink();
        }
    }

    pub(crate) fn sync_strokes(&self, now_ns: u64) -> Option<u64> {
        let fade_ns = duration_ns(*self.stroke_fade.lock().unwrap());
        let (strokes, next) = {
            let mut board = self.ink.lock().unwrap();
            board.expire(now_ns);
            let mut out = Vec::new();
            let mut next: Option<u64> = None;
            let mut live_user = BTreeSet::new();
            for entry in board.iter() {
                let fading = entry
                    .fading_until
                    .is_some_and(|deadline| now_ns.saturating_add(fade_ns) >= deadline);
                if let Some(deadline) = entry.fading_until {
                    let transition = if fading {
                        deadline
                    } else {
                        deadline.saturating_sub(fade_ns)
                    };
                    if transition > now_ns {
                        next = Some(next.map_or(transition, |current| current.min(transition)));
                    }
                }
                if entry.stroke.agent.is_none() {
                    live_user.insert(entry.stroke.id);
                }
                out.push(point::stroke_json(entry, fading));
            }
            self.pending_ink
                .lock()
                .unwrap()
                .retain(|id| live_user.contains(id));
            (out, next)
        };
        let changed = {
            let mut state = self.state.lock().unwrap();
            if state.strokes == strokes {
                false
            } else {
                state.strokes = strokes;
                true
            }
        };
        if changed {
            self.push_state();
        }
        next
    }

    fn status_bubbles(&self, state: &LupaState) -> Vec<(u64, String)> {
        let interval = *self.bubble_status_interval.lock().unwrap();
        let now = Instant::now();
        let mut tracker = self.bubble_tracker.lock().unwrap();
        let mut out = Vec::new();
        for agent in &state.agents {
            let id = agent.id.0 as u64;
            let entry = tracker.entry(id).or_insert_with(|| AgentBubbleState {
                status: String::new(),
                window: 0,
                last_emit: None,
            });
            let status = agent.status.as_str();
            let active = matches!(
                status,
                "thinking" | "acting" | "verifying" | "awaiting_confirm"
            );
            let step = active && entry.status != status;
            let target_changed =
                entry.window != 0 && agent.window != 0 && entry.window != agent.window;
            entry.status = status.to_owned();
            if agent.window != 0 {
                entry.window = agent.window;
            }
            if (step || target_changed)
                && entry
                    .last_emit
                    .is_none_or(|last| now.duration_since(last) >= interval)
            {
                entry.last_emit = Some(now);
                out.push((id, status_bubble_text(status)));
            }
        }
        out
    }

    pub fn set_memory(&self, service: Arc<crate::memory::MemoryService>) {
        let count = service.count();
        let paused = service.paused();
        let items = service.items_json();
        {
            let mut state = self.state.lock().unwrap();
            state.memory_count = count;
            state.memory_paused = paused;
            state.memory_items = items;
        }
        *self.memory.lock().unwrap() = Some(service);
    }

    pub fn memory(&self) -> Option<Arc<crate::memory::MemoryService>> {
        self.memory.lock().unwrap().clone()
    }

    pub fn set_engine(&self, handle: EngineHandle) {
        *self.engine.lock().unwrap() = Some(handle);
    }

    pub fn engine(&self) -> Option<EngineHandle> {
        self.engine.lock().unwrap().clone()
    }

    fn build_state_json(st: &AppState, include_commands: bool) -> Value {
        let mut agents = Vec::new();
        let mut target: Option<(u64, AgentId)> = None;
        for agent in &st.orchestrator.agents {
            if agents.len() >= 32 {
                break;
            }
            let (window, cursor) = match st.external_cursors.get(&agent.id) {
                Some(entry) => (entry.window, entry.cursor),
                None => (agent.window, agent.cursor),
            };
            agents.push(agent_json(agent, window, cursor));
            if !terminal_status(&agent.status) {
                target = Some((window, agent.id));
            }
        }
        if target.is_none()
            && let Some(agent) = st.orchestrator.agents.last()
        {
            let window = st
                .external_cursors
                .get(&agent.id)
                .map(|entry| entry.window)
                .unwrap_or(agent.window);
            target = Some((window, agent.id));
        }
        let (target_window, target_agent) = match target {
            Some((window, id)) => (window.to_string(), id.0.to_string()),
            None => (st.target_window.clone(), st.target_agent.clone()),
        };
        let target_source = target_window
            .parse::<u64>()
            .ok()
            .and_then(|window| st.window_sources.get(&window))
            .copied()
            .unwrap_or(WindowSource::Ocr);
        let windows: Vec<Value> = st
            .window_sources
            .iter()
            .map(|(window, source)| {
                json!({
                    "id": window.to_string(),
                    "source": source.as_str()
                })
            })
            .collect();
        let confirm = match &st.orchestrator.confirm {
            Some(confirm) => json!({
                "id": truncate_bytes(&confirm.id, 60),
                "agent": confirm.agent.0.to_string(),
                "action": truncate_bytes(&confirm.action, 120),
                "deadlineMs": confirm.deadline_ms
            }),
            None => Value::Null,
        };
        let placements = serde_json::to_value(st.placements).unwrap_or_else(|_| json!({}));
        let bubbles: Vec<Value> = st
            .bubbles
            .iter()
            .map(|bubble| {
                json!({
                    "id": bubble.id,
                    "agent": bubble.agent,
                    "kind": bubble.kind,
                    "text": truncate_bytes(&bubble.text, 280),
                    "ts_ms": bubble.ts_ms
                })
            })
            .collect();
        let tools: Vec<Value> = st
            .commands
            .iter()
            .filter_map(|command| {
                if command.get("tool").and_then(Value::as_bool) != Some(true) {
                    return None;
                }
                let id = command.get("id")?.as_str()?;
                Some(json!({
                    "id": id,
                    "label": command.get("label").and_then(Value::as_str).unwrap_or(id),
                    "icon": command.get("icon").and_then(Value::as_str).unwrap_or(""),
                    "active": st.active_tools.contains(id)
                }))
            })
            .collect();
        let mut value = json!({
            "running": true,
            "listening": st.listening,
            "levels": st.levels.to_vec(),
            "transcript": truncate_bytes(&st.transcript, 4000),
            "partial": truncate_bytes(&st.partial, 1000),
            "agents": agents,
            "target": {
                "window": truncate_bytes(&target_window, 128),
                "agent": truncate_bytes(&target_agent, 64),
                "source": target_source.as_str()
            },
            "windows": windows,
            "thinking": st.thinking,
            "tools": tools,
            "strokes": st.strokes.clone(),
            "confirm": confirm,
            "autonomous": st.orchestrator.autonomous,
            "omni": if st.omni_loaded { "loaded" } else { "idle" },
            "placements": placements,
            "vram": {
                "budget_mb": st.vram.budget_mb,
                "used_mb": st.vram.used_mb,
                "free_mb": st.vram.free_mb,
                "available_mb": st.vram.available_mb,
                "device_free_mb": st.vram.device_free_mb
            },
            "bubbles": bubbles,
            "memory": {
                "count": st.memory_count,
                "paused": st.memory_paused,
                "items": st.memory_items.clone()
            }
        });
        if include_commands && let Some(object) = value.as_object_mut() {
            object.insert("commands".to_owned(), Value::Array(st.commands.clone()));
        }
        value
    }

    pub fn update_levels(&self, levels: [f32; 5], t_ns: u64) {
        if !self.levels_gate.lock().unwrap().allow(t_ns, &levels) {
            return;
        }
        let values = levels.map(|level| f64::from(level.clamp(0.0, 1.0)));
        self.update_state(|state| {
            state.levels = values;
        });
    }

    pub fn update_state(&self, update: impl FnOnce(&mut AppState)) {
        let _push = self.state_push.lock().unwrap();
        let json = {
            let mut state = self.state.lock().unwrap();
            update(&mut state);
            let include_commands = state.commands_pending;
            state.commands_pending = false;
            Self::build_state_json(&state, include_commands)
        };
        self.daemon.push_state(json);
    }

    pub fn push_state(&self) {
        let _push = self.state_push.lock().unwrap();
        let json = {
            let mut state = self.state.lock().unwrap();
            let include_commands = state.commands_pending;
            state.commands_pending = false;
            Self::build_state_json(&state, include_commands)
        };
        self.daemon.push_state(json);
    }

    pub fn set_commands(&self, commands: Vec<Value>) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.commands == commands {
            return false;
        }
        state.commands = commands;
        state.commands_pending = true;
        true
    }

    pub fn update_commands(&self, commands: Vec<Value>) {
        if self.set_commands(commands) {
            self.push_state();
        }
    }

    pub fn set_transcript(&self, text: &str) {
        self.update_state(|state| {
            state.transcript = truncate_bytes(text, 4000).to_owned();
            state.partial.clear();
        });
    }

    pub fn listening(&self) -> bool {
        self.state.lock().unwrap().listening
    }

    pub fn wake_waiters(&self) {
        let _state = self.index.state.lock().unwrap();
        self.index.cv.notify_all();
    }

    pub fn set_a11y_config(&self, act_via_a11y: bool) {
        self.act_via_a11y.store(act_via_a11y, Ordering::Release);
    }

    pub fn set_a11y_provider(&self, provider: Option<Arc<dyn A11yProvider>>) {
        *self.a11y_provider.lock().unwrap() = provider;
    }

    pub fn a11y_provider(&self) -> Option<Arc<dyn A11yProvider>> {
        self.a11y_provider.lock().unwrap().clone()
    }

    pub fn set_a11y_actions(&self, sender: Sender<A11yAction>) {
        *self.a11y_actions.lock().unwrap() = Some(sender);
    }

    pub(crate) fn input_known(&self) -> bool {
        self.input_lock.load(Ordering::Acquire) != INPUT_UNKNOWN
    }

    pub fn set_input_lock(&self, locked: bool) {
        self.input_lock.store(
            if locked { INPUT_LOCKED } else { INPUT_UNLOCKED },
            Ordering::Release,
        );
        if locked {
            self.input_cancel.fetch_add(1, Ordering::AcqRel);
            self.clear_pending_a11y();
        }
    }

    pub fn mark_input_unknown(&self) {
        self.input_lock.store(INPUT_UNKNOWN, Ordering::Release);
        self.input_cancel.fetch_add(1, Ordering::AcqRel);
        self.clear_pending_a11y();
    }

    pub fn cancel_input(&self) {
        self.input_cancel.fetch_add(1, Ordering::AcqRel);
        self.clear_pending_a11y();
    }

    fn clear_pending_a11y(&self) {
        if let Ok(mut batches) = self.a11y_batches.lock() {
            batches.clear();
        }
    }

    fn input_epoch(&self) -> u64 {
        self.input_cancel.load(Ordering::Acquire)
    }

    fn input_allowed(&self, epoch: Option<u64>) -> Result<(), String> {
        if self.input_lock.load(Ordering::Acquire) != INPUT_UNLOCKED {
            return Err("input blocked: screen lock state unknown or locked".to_owned());
        }
        if epoch.is_some_and(|epoch| epoch != self.input_epoch()) {
            return Err("input cancelled".to_owned());
        }
        Ok(())
    }

    pub(crate) fn a11y_allowed(&self, epoch: u64) -> Result<(), String> {
        self.input_allowed(Some(epoch))
    }

    pub(crate) fn emit_a11y_fallback(
        &self,
        ops: &[InputOp],
        epoch: u64,
    ) -> Result<(), String> {
        for op in ops {
            match self.input_allowed(Some(epoch)) {
                Ok(()) => self.emit_hands(*op)?,
                Err(_) if is_release_op(*op) => self.emit_hands(*op)?,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    pub fn emit_input(&self, op: InputOp) -> Result<(), String> {
        self.emit_input_at(op, None)
    }

    fn emit_input_at(&self, op: InputOp, epoch: Option<u64>) -> Result<(), String> {
        if let Err(error) = self.input_allowed(epoch) {
            if is_release_op(op) {
                return self.emit_hands(op);
            }
            return Err(error);
        }
        if !self.act_via_a11y.load(Ordering::Acquire) {
            return self.emit_hands(op);
        }
        match self.a11y_intercept(op) {
            A11yIntercept::Pass(op) => self.emit_hands(op),
            A11yIntercept::Suppress => Ok(()),
            A11yIntercept::Emit(ops) => self.emit_hands_ops_gated(ops, epoch),
            A11yIntercept::Action(mut action) => {
                action.epoch = epoch.unwrap_or_else(|| self.input_epoch());
                let fallback = action.fallback.clone();
                let sender = self.a11y_actions.lock().unwrap().clone();
                match sender {
                    Some(sender) if sender.send(action).is_ok() => Ok(()),
                    _ => self.emit_hands_ops_gated(fallback, epoch),
                }
            }
        }
    }

    pub fn emit_hands(&self, op: InputOp) -> Result<(), String> {
        self.plugin.emit(op)?;
        {
            let mut held = self.held.lock().unwrap();
            let entry = held.entry(op.agent).or_insert_with(|| HeldAgent {
                inputs: HeldInputs::default(),
                cursor: CursorState::default(),
                window: op.window,
            });
            if op.kind == op::MOVE {
                entry.cursor = CursorState {
                    x: op.x,
                    y: op.y,
                    visible: true,
                };
            }
            if op.window != 0 {
                entry.window = op.window;
            }
            entry.inputs.track(&op);
            if op.kind == op::MOVE {
                self.cursor.notify(op.agent, entry.cursor);
            }
        }
        if op.kind == op::MOVE {
            let mut state = self.state.lock().unwrap();
            let entry = state
                .external_cursors
                .entry(op.agent)
                .or_insert_with(|| ExternalCursor {
                    window: op.window,
                    cursor: CursorState::default(),
                });
            entry.cursor = CursorState {
                x: op.x,
                y: op.y,
                visible: true,
            };
            if op.window != 0 {
                entry.window = op.window;
            }
        } else if op.window != 0 {
            let mut state = self.state.lock().unwrap();
            if let Some(entry) = state.external_cursors.get_mut(&op.agent) {
                entry.window = op.window;
            }
        }
        Ok(())
    }

    fn emit_hands_ops_gated(&self, ops: Vec<InputOp>, epoch: Option<u64>) -> Result<(), String> {
        for op in ops {
            match self.input_allowed(epoch) {
                Ok(()) => self.emit_hands(op)?,
                Err(_) if is_release_op(op) => self.emit_hands(op)?,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn a11y_intercept(&self, op: InputOp) -> A11yIntercept {
        let mut batches = self.a11y_batches.lock().unwrap();
        let state = batches.entry(op.agent).or_default();
        match op.kind {
            op::BUTTON_DOWN if op.code == u32::from(Button::Left.code()) => {
                if let Some((_, target, kind)) = self.a11y_target_at(op.window, op.x, op.y) {
                    if matches!(kind, ElementKind::Field) {
                        state.last_field = Some((op.window, target.clone(), kind));
                    }
                    state.text_ops.clear();
                    state.pending_click = Some(PendingClick {
                        down: op,
                        up: None,
                        window: op.window,
                        target,
                        kind,
                    });
                    A11yIntercept::Suppress
                } else {
                    A11yIntercept::Pass(op)
                }
            }
            op::BUTTON_UP => {
                if let Some(click) = state.pending_click.as_mut()
                    && click.down.code == op.code
                {
                    click.up = Some(op);
                    return A11yIntercept::Suppress;
                }
                A11yIntercept::Pass(op)
            }
            op::KEY_DOWN | op::KEY_UP | op::TEXT | op::BARRIER => {
                let have_click = state.pending_click.as_ref().is_some_and(|click| {
                    click.window == op.window && matches!(click.kind, ElementKind::Field)
                });
                let have_field = state.last_field.as_ref().is_some_and(|(w, _, kind)| {
                    *w == op.window && matches!(kind, ElementKind::Field)
                });
                if have_click || have_field || !state.text_ops.is_empty() {
                    state.text_ops.push(op);
                    A11yIntercept::Suppress
                } else {
                    A11yIntercept::Pass(op)
                }
            }
            op::WAIT => flush_a11y_batch(state, op),
            _ => A11yIntercept::Pass(op),
        }
    }

    fn a11y_target_at(
        &self,
        window: u64,
        x: f32,
        y: f32,
    ) -> Option<(ElementId, A11yTarget, ElementKind)> {
        if window == 0 {
            return None;
        }
        let focused = self.focused_window.load(Ordering::Relaxed);
        if focused != 0 && focused == window {
            return None;
        }
        let found = {
            let state = self.index.state.lock().unwrap();
            state
                .index
                .elements(window)
                .iter()
                .filter(|element| {
                    element.source == Source::Accessibility
                        && x >= element.rect.x as f32
                        && y >= element.rect.y as f32
                        && x <= element.rect.right() as f32
                        && y <= element.rect.bottom() as f32
                })
                .min_by_key(|element| element.rect.w.saturating_mul(element.rect.h))
                .map(|element| (element.id, element.kind))
        };
        let (id, _) = found?;
        let perceptions = self.perceptions.lock().unwrap();
        let entry = perceptions.get(&window)?;
        if entry.source != Some(WindowSource::A11y) {
            return None;
        }
        let (target, kind) = entry.targets.get(&id)?.clone();
        Some((id, target, kind))
    }

    pub fn release_held(&self) {
        let ops = {
            let mut held = self.held.lock().unwrap();
            let mut ops = Vec::new();
            for (agent, mut entry) in std::mem::take(&mut *held) {
                if entry.inputs.keys.is_empty() && entry.inputs.buttons.is_empty() {
                    continue;
                }
                ops.extend(entry.inputs.release_ops(agent, entry.window, entry.cursor));
            }
            ops
        };
        for op in ops {
            let _ = self.emit_input(op);
        }
    }

    pub fn ingest(
        &self,
        orchestrator: &Orchestrator,
        window: u64,
        changed_tiles: &[Rect],
        detections: &[Detection<'_>],
    ) {
        if window != 0 {
            self.windows.lock().unwrap().insert(window);
            self.windows_cv.notify_all();
            self.last_window.store(window, Ordering::Relaxed);
            self.state
                .lock()
                .unwrap()
                .window_sources
                .entry(window)
                .or_insert(WindowSource::Ocr);
        }
        let image = self.observation_image(window);
        let (window_title, window_app) = self.window_labels(window);
        let marks = {
            let mut state = self.index.state.lock().unwrap();
            state.index.update(window, changed_tiles, detections);
            state.generation = state.generation.wrapping_add(1);
            let mut observation =
                observe_changed(&state.index, window, "", changed_tiles.to_vec());
            observation.window_title = window_title;
            observation.window_app = window_app;
            observation.image = image;
            observation.frame_revision = self.frame_stamp(window).map(|stamp| stamp.revision);
            let mut marks = String::new();
            state.index.render_marks(window, &mut marks);
            orchestrator.observe(observation);
            self.index.cv.notify_all();
            marks
        };
        self.push_marks(window, marks);
    }

    fn push_marks(&self, window: u64, marks: String) {
        let Some(engine) = self.engine() else {
            return;
        };
        if !engine.omni_loaded() {
            return;
        }
        let changed = {
            let mut last = self.last_marks.lock().unwrap();
            if last.get(&window) == Some(&marks) {
                false
            } else {
                last.insert(window, marks.clone());
                true
            }
        };
        if changed && !marks.is_empty() {
            let summary = truncate_bytes(&marks, 2000).to_owned();
            if let Err(error) = engine.omni_text(lupa_core::clock::now_ns(), &summary) {
                self.log_app(&format!("omni marks: {error}"));
            }
        }
    }

    pub fn add_window(&self, window: u64) {
        if window == 0 {
            return;
        }
        self.windows.lock().unwrap().insert(window);
        self.windows_cv.notify_all();
        self.last_window.store(window, Ordering::Relaxed);
        self.state
            .lock()
            .unwrap()
            .window_sources
            .entry(window)
            .or_insert(WindowSource::Ocr);
    }

    pub fn note_window_specs(&self, specs: &[WindowSpec]) {
        for spec in specs {
            if spec.id == 0 {
                continue;
            }
            self.window_origins
                .lock()
                .unwrap()
                .insert(spec.id, spec.origin);
            if spec.size.0 != 0 && spec.size.1 != 0 {
                self.window_sizes
                    .lock()
                    .unwrap()
                    .insert(spec.id, spec.size);
            }
            self.window_meta.lock().unwrap().insert(
                spec.id,
                WindowMeta {
                    pid: spec.pid,
                    title: spec.title.clone(),
                    app: spec.app.clone(),
                },
            );
        }
    }

    pub fn register_windows_pending(&self, specs: &[WindowSpec]) {
        self.note_window_specs(specs);
        for spec in specs {
            if spec.id == 0 {
                continue;
            }
            self.windows.lock().unwrap().insert(spec.id);
            self.state
                .lock()
                .unwrap()
                .window_sources
                .entry(spec.id)
                .or_insert(WindowSource::Ocr);
            let mut perceptions = self.perceptions.lock().unwrap();
            let entry = perceptions
                .entry(spec.id)
                .or_insert_with(|| WindowPerception {
                    source: None,
                    canvas: None,
                    targets: BTreeMap::new(),
                    generation: 0,
                });
            if entry.source.is_none() && (spec.pid == 0 || spec.size.0 == 0 || spec.size.1 == 0) {
                entry.source = Some(WindowSource::Ocr);
            }
        }
        self.windows_cv.notify_all();
    }

    pub fn begin_window_check(&self, window: u64, generation: u64) {
        if window == 0 {
            return;
        }
        self.windows.lock().unwrap().insert(window);
        self.windows_cv.notify_all();
        self.state
            .lock()
            .unwrap()
            .window_sources
            .entry(window)
            .or_insert(WindowSource::Ocr);
        let mut perceptions = self.perceptions.lock().unwrap();
        let entry = perceptions
            .entry(window)
            .or_insert_with(|| WindowPerception {
                source: None,
                canvas: None,
                targets: BTreeMap::new(),
                generation,
            });
        entry.source = None;
        entry.canvas = None;
        entry.targets.clear();
        entry.generation = generation;
    }

    pub fn finish_window_ocr(&self, window: u64, generation: u64) {
        if window == 0 {
            return;
        }
        let accepted = {
            let mut perceptions = self.perceptions.lock().unwrap();
            let Some(entry) = perceptions.get_mut(&window) else {
                return;
            };
            if entry.generation != generation {
                return;
            }
            entry.source = Some(WindowSource::Ocr);
            entry.canvas = None;
            entry.targets.clear();
            true
        };
        if accepted {
            self.set_window_source(window, WindowSource::Ocr);
            self.notify_capture();
        }
    }

    pub fn ingest_a11y_snapshot(
        &self,
        orchestrator: &Orchestrator,
        query: &WindowQuery,
        snapshot: &A11ySnapshot,
        generation: u64,
    ) -> bool {
        let window = query.window;
        let valid = {
            let perceptions = self.perceptions.lock().unwrap();
            perceptions
                .get(&window)
                .is_some_and(|entry| entry.generation == generation && entry.source.is_none())
        };
        if !valid {
            return false;
        }
        self.apply_a11y(orchestrator, query, snapshot, generation);
        self.set_window_source(window, WindowSource::A11y);
        self.notify_capture();
        true
    }

    pub fn ingest_a11y_event(
        &self,
        orchestrator: &Orchestrator,
        query: &WindowQuery,
        snapshot: &A11ySnapshot,
        generation: u64,
    ) -> bool {
        let window = query.window;
        let valid = {
            let perceptions = self.perceptions.lock().unwrap();
            perceptions.get(&window).is_some_and(|entry| {
                entry.generation == generation && entry.source == Some(WindowSource::A11y)
            })
        };
        if !valid {
            return false;
        }
        self.apply_a11y(orchestrator, query, snapshot, generation);
        true
    }

    fn apply_a11y(
        &self,
        orchestrator: &Orchestrator,
        query: &WindowQuery,
        snapshot: &A11ySnapshot,
        generation: u64,
    ) {
        let window = query.window;
        let size = query.size.unwrap_or((0, 0));
        let (window_title, window_app) = self.window_labels(window);
        let (filtered, canvas) = filter_canvas(snapshot, size);
        let image = if canvas.is_some() {
            self.observation_image(window)
        } else {
            None
        };
        let focused_composer = lupa_agent::safety::composer_focused(&filtered, &query.title);
        let (marks, targets) = {
            let mut state = self.index.state.lock().unwrap();
            if canvas.is_none() {
                state.index.ingest_accessibility(window, &filtered);
            } else {
                let nodes = filtered.usable_nodes();
                let old: Vec<Rect> = state
                    .index
                    .elements(window)
                    .iter()
                    .filter(|element| element.source == Source::Accessibility)
                    .map(|element| element.rect)
                    .collect();
                let labels: Vec<Option<String>> = nodes.iter().map(|node| node.label()).collect();
                let detections: Vec<Detection<'_>> = nodes
                    .iter()
                    .zip(labels.iter())
                    .map(|(node, label)| Detection {
                        rect: node.rect,
                        kind: node.kind,
                        score: 1.0,
                        text: label.as_deref(),
                        icon_label: None,
                    })
                    .collect();
                let sources = vec![Source::Accessibility; detections.len()];
                let mut changed = old;
                changed.extend(nodes.iter().map(|node| node.rect));
                state
                    .index
                    .update_sourced(window, &changed, &detections, &sources);
            }
            state.generation = state.generation.wrapping_add(1);
            let mut observation = observe_changed(&state.index, window, "", Vec::new());
            observation.window_title = window_title;
            observation.window_app = window_app;
            observation.image = image;
            observation.focused_composer = focused_composer;
            let mut marks = String::new();
            state.index.render_marks(window, &mut marks);
            let nodes = filtered.usable_nodes();
            let mut targets: BTreeMap<ElementId, (A11yTarget, ElementKind)> = BTreeMap::new();
            for element in state
                .index
                .elements(window)
                .iter()
                .filter(|element| element.source == Source::Accessibility)
            {
                let found = nodes
                    .iter()
                    .find(|node| {
                        node.rect == element.rect
                            && node.kind == element.kind
                            && node.label().as_deref() == element.text.as_deref()
                    })
                    .or_else(|| nodes.iter().find(|node| node.rect == element.rect));
                if let Some(node) = found {
                    targets.insert(element.id, (node.target.clone(), node.kind));
                }
            }
            orchestrator.observe(observation);
            self.index.cv.notify_all();
            (marks, targets)
        };
        {
            let mut perceptions = self.perceptions.lock().unwrap();
            let entry = perceptions
                .entry(window)
                .or_insert_with(|| WindowPerception {
                    source: Some(WindowSource::A11y),
                    canvas,
                    targets: BTreeMap::new(),
                    generation,
                });
            entry.source = Some(WindowSource::A11y);
            entry.canvas = canvas;
            entry.targets = targets;
            entry.generation = generation;
        }
        self.push_marks(window, marks);
    }

    fn set_window_source(&self, window: u64, source: WindowSource) {
        self.windows.lock().unwrap().insert(window);
        self.windows_cv.notify_all();
        self.update_state(|state| {
            state.window_sources.insert(window, source);
        });
    }

    fn wait_new_window(&self, existing: &BTreeSet<u64>, timeout: Duration) -> Option<u64> {
        let deadline = Instant::now() + timeout;
        let mut windows = self.windows.lock().unwrap();
        loop {
            if let Some(window) = windows
                .iter()
                .find(|window| !existing.contains(window))
                .copied()
            {
                return Some(window);
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let (guard, _) = self
                .windows_cv
                .wait_timeout(windows, deadline - now)
                .ok()?;
            windows = guard;
        }
    }

    pub(crate) fn perception(&self, window: u64) -> PerceptionView {
        let perceptions = self.perceptions.lock().unwrap();
        match perceptions.get(&window) {
            None => PerceptionView::Ocr,
            Some(entry) => match entry.source {
                None => PerceptionView::Pending,
                Some(WindowSource::Ocr) => PerceptionView::Ocr,
                Some(WindowSource::A11y) => PerceptionView::A11y {
                    canvas: entry.canvas,
                },
            },
        }
    }

    fn frame_stamp(&self, window: u64) -> Option<FrameStamp> {
        self.latest_frames
            .lock()
            .unwrap()
            .get(&window)
            .map(|frame| FrameStamp {
                revision: frame.revision,
                quiet_ms: frame.changed_at.elapsed().as_millis() as u64,
            })
    }

    pub fn close_window(&self, orchestrator: &Orchestrator, window: u64) {
        if window == 0 {
            return;
        }
        self.perceptions.lock().unwrap().remove(&window);
        self.window_sizes.lock().unwrap().remove(&window);
        self.window_origins.lock().unwrap().remove(&window);
        self.window_meta.lock().unwrap().remove(&window);
        self.latest_frames.lock().unwrap().remove(&window);
        self.last_marks.lock().unwrap().remove(&window);
        self.target_windows.lock().unwrap().remove(&window);
        self.windows.lock().unwrap().remove(&window);
        if self.last_window.load(Ordering::Relaxed) == window {
            self.last_window.store(0, Ordering::Relaxed);
        }
        {
            let mut state = self.index.state.lock().unwrap();
            state.index.forget(window);
        }
        orchestrator.forget_window(window);
        let changed = {
            let mut state = self.state.lock().unwrap();
            state.window_sources.remove(&window).is_some()
        };
        if changed {
            self.push_state();
        }
    }

    pub fn resolve_window(&self, window: u64) -> u64 {
        if window != 0 {
            return window;
        }
        self.last_window.load(Ordering::Relaxed)
    }

    pub fn plan_windows(&self) -> Vec<u64> {
        self.windows.lock().unwrap().iter().copied().collect()
    }

    pub fn elements_for(&self, window: u64) -> Elements {
        let window = self.resolve_window(window);
        let state = self.index.state.lock().unwrap();
        let mut marks = String::new();
        state.index.render_marks(window, &mut marks);
        Elements {
            marks,
            elements: state.index.elements(window).to_vec(),
        }
    }

    pub fn find_in(&self, window: u64, query: &str) -> Vec<ElementId> {
        let window = self.resolve_window(window);
        let state = self.index.state.lock().unwrap();
        let mut ids = Vec::new();
        state.index.find_text(window, query, &mut ids);
        ids
    }

    fn window_labels(&self, window: u64) -> (String, String) {
        self.window_meta
            .lock()
            .unwrap()
            .get(&window)
            .map(|meta| (meta.title.clone(), meta.app.clone()))
            .unwrap_or_default()
    }

    pub(crate) fn window_pid(&self, window: u64) -> Option<u32> {
        self.window_meta
            .lock()
            .unwrap()
            .get(&window)
            .map(|meta| meta.pid)
    }

    pub fn windows_info(&self) -> Vec<WindowInfo> {
        let meta = self.window_meta.lock().unwrap();
        self.windows
            .lock()
            .unwrap()
            .iter()
            .map(|id| {
                let labels = meta.get(id);
                WindowInfo {
                    id: *id,
                    title: labels.map(|meta| meta.title.clone()).unwrap_or_default(),
                    app: labels.map(|meta| meta.app.clone()).unwrap_or_default(),
                }
            })
            .collect()
    }

    pub fn window_summaries(&self) -> Vec<WindowSummary> {
        let mut ids: BTreeSet<u64> = self.plan_windows().into_iter().collect();
        let meta = self.window_meta.lock().unwrap();
        ids.extend(meta.keys().copied());
        let mut windows: Vec<u64> = ids.into_iter().collect();
        let target = self.target_window();
        if target != 0 && windows.contains(&target) {
            windows.retain(|window| *window != target);
            windows.insert(0, target);
        }
        windows
            .into_iter()
            .map(|id| {
                let labels = meta.get(&id);
                WindowSummary {
                    id,
                    title: labels.map(|meta| meta.title.clone()).unwrap_or_default(),
                    app: labels.map(|meta| meta.app.clone()).unwrap_or_default(),
                }
            })
            .collect()
    }

    pub fn wait_condition(
        &self,
        window: u64,
        condition: WaitCondition,
        timeout_ms: u32,
    ) -> WaitOutcome {
        let window = self.resolve_window(window);
        let initial = {
            let state = self.index.state.lock().unwrap();
            match &condition {
                WaitCondition::TextAppears(text) => {
                    let mut ids = Vec::new();
                    state.index.find_text(window, text, &mut ids);
                    !ids.is_empty()
                }
                WaitCondition::TextDisappears(text) => {
                    let mut ids = Vec::new();
                    state.index.find_text(window, text, &mut ids);
                    ids.is_empty()
                }
                WaitCondition::RegionChanges(_) => false,
            }
        };
        if initial {
            return WaitOutcome::Fired;
        }
        let waiter = {
            let mut state = self.index.state.lock().unwrap();
            state.index.add_waiter(window, condition)
        };
        let deadline = Instant::now() + Duration::from_millis(u64::from(timeout_ms));
        loop {
            if self.shutdown.is_set() {
                self.cancel_waiter(waiter);
                return WaitOutcome::Timeout;
            }
            let now = Instant::now();
            if now >= deadline {
                self.cancel_waiter(waiter);
                return WaitOutcome::Timeout;
            }
            let remaining = deadline - now;
            let mut state = self.index.state.lock().unwrap();
            if state.fired.contains(&waiter) {
                state.fired.retain(|id| *id != waiter);
                return WaitOutcome::Fired;
            }
            let (guard, _) = self.index.cv.wait_timeout(state, remaining).unwrap();
            state = guard;
            if self.shutdown.is_set() {
                let _ = state.index.cancel_waiter(waiter);
                state.fired.retain(|id| *id != waiter);
                return WaitOutcome::Timeout;
            }
            if state.fired.contains(&waiter) {
                state.fired.retain(|id| *id != waiter);
                return WaitOutcome::Fired;
            }
        }
    }

    fn cancel_waiter(&self, waiter: WaiterId) {
        let mut state = self.index.state.lock().unwrap();
        state.index.cancel_waiter(waiter);
        state.fired.retain(|id| *id != waiter);
    }

    pub fn register_external(&self, orchestrator: &Orchestrator, name: &str) -> AgentHandle {
        let _ = name;
        loop {
            let id = loop {
                let candidate = self.next_agent_id.fetch_add(1, Ordering::Relaxed);
                if candidate != 0 && candidate != 0xffff {
                    break candidate;
                }
            };
            let color = self.next_color.fetch_add(1, Ordering::Relaxed) % 6;
            let agent = AgentId(id);
            self.plugin.set_color(agent, u16::from(color));
            if orchestrator.register_external_agent(agent, color) {
                return AgentHandle { id: agent, color };
            }
        }
    }

    pub fn release_external(&self, orchestrator: &Orchestrator, agent: AgentHandle) {
        self.plugin.disconnect(agent.id);
        self.held.lock().unwrap().remove(&agent.id);
        self.state
            .lock()
            .unwrap()
            .external_cursors
            .remove(&agent.id);
        if !orchestrator.release_external_agent(agent.id) {
            self.push_state();
        }
    }

    pub fn stop_external(&self, agent: AgentHandle) {
        self.plugin.disconnect(agent.id);
        self.held.lock().unwrap().remove(&agent.id);
        self.update_state(|state| {
            if let Some(entry) = state.external_cursors.get_mut(&agent.id) {
                entry.cursor.visible = false;
            }
        });
    }

    pub fn submit_batch(
        &self,
        agent: AgentHandle,
        batch: Batch,
        window: u64,
    ) -> Result<Ack, ControlError> {
        let window = self.resolve_window(window);
        self.note_target_window(window);
        let mut ops = Vec::new();
        batch.encode_from(Point::new(0.0, 0.0), agent.id, window, &mut ops);
        let accepted = ops.len();
        let epoch = self.input_epoch();
        for op in ops {
            if let Err(error) = self.emit_input_at(op, Some(epoch)) {
                return Err(ControlError::new(error));
            }
        }
        self.update_state(|state| {
            let entry = state
                .external_cursors
                .entry(agent.id)
                .or_insert_with(|| ExternalCursor {
                    window,
                    cursor: CursorState::default(),
                });
            entry.window = window;
            state.target_window = if window != 0 {
                window.to_string()
            } else {
                String::new()
            };
            state.target_agent = agent.id.0.to_string();
        });
        Ok(Ack { accepted })
    }
}

impl Shared {
    pub fn target_window(&self) -> u64 {
        let window = {
            let state = self.state.lock().unwrap();
            state
                .orchestrator
                .agents
                .iter()
                .rev()
                .find(|agent| agent.window != 0 && !terminal_status(&agent.status))
                .map(|agent| agent.window)
                .or_else(|| {
                    state
                        .orchestrator
                        .agents
                        .iter()
                        .rev()
                        .find(|agent| agent.window != 0)
                        .map(|agent| agent.window)
                })
                .or_else(|| {
                    state
                        .target_window
                        .parse::<u64>()
                        .ok()
                        .filter(|window| *window != 0)
                })
                .unwrap_or(0)
        };
        if window != 0 {
            return window;
        }
        let focused = self.focused_window.load(Ordering::Relaxed);
        if focused != 0 {
            return focused;
        }
        let last = self.last_window.load(Ordering::Relaxed);
        if last != 0 {
            return last;
        }
        self.plan_windows().into_iter().next().unwrap_or(0)
    }
}

fn flush_a11y_batch(state: &mut AgentA11yBatch, wait: InputOp) -> A11yIntercept {
    let click = state.pending_click.take();
    let text_ops = std::mem::take(&mut state.text_ops);
    if click.is_none() && text_ops.is_empty() {
        return A11yIntercept::Pass(wait);
    }
    let decoded = if text_ops.is_empty() {
        None
    } else {
        decode_text_ops(&text_ops)
    };
    let mut fallback = Vec::new();
    let mut target: Option<(A11yTarget, ElementKind)> = None;
    let mut activate = false;
    if let Some(click) = &click {
        fallback.push(click.down);
        if let Some(up) = &click.up {
            fallback.push(*up);
        }
        target = Some((click.target.clone(), click.kind));
        activate = true;
    }
    fallback.extend(text_ops.iter().cloned());
    if !text_ops.is_empty() && decoded.is_none() {
        fallback.push(wait);
        return A11yIntercept::Emit(fallback);
    }
    if decoded.is_some() {
        if target.is_none()
            && let Some((window, field_target, kind)) = state.last_field.clone()
            && window == wait.window
        {
            target = Some((field_target, kind));
        }
        let Some((field_target, kind)) = target.clone() else {
            fallback.push(wait);
            return A11yIntercept::Emit(fallback);
        };
        if !matches!(kind, ElementKind::Field) {
            fallback.push(wait);
            return A11yIntercept::Emit(fallback);
        }
        state.last_field = Some((wait.window, field_target.clone(), kind));
        target = Some((field_target, kind));
    }
    let Some((target, _)) = target else {
        fallback.push(wait);
        return A11yIntercept::Emit(fallback);
    };
    fallback.push(wait);
    A11yIntercept::Action(A11yAction {
        target,
        activate,
        text: decoded,
        fallback,
        epoch: 0,
    })
}

fn decode_text_ops(ops: &[InputOp]) -> Option<String> {
    let mut table: Vec<(u16, bool, char)> = Vec::new();
    for c in (' '..='~').chain(['\n', '\t']) {
        if let Some(stroke) = lupa_hands::stroke(c) {
            table.push((stroke.code, stroke.shift, c));
        }
    }
    let mut out = String::new();
    let mut shift = false;
    for op in ops {
        match op.kind {
            op::KEY_DOWN => {
                let code = op.code as u16;
                if code == 42 {
                    shift = true;
                    continue;
                }
                if matches!(code, 29 | 56 | 125) {
                    return None;
                }
                let (_, _, chr) = table.iter().find(|(stroke_code, stroke_shift, _)| {
                    *stroke_code == code && *stroke_shift == shift
                })?;
                out.push(*chr);
            }
            op::KEY_UP => {
                if op.code == 42 {
                    shift = false;
                }
            }
            op::TEXT => {
                let len = (op.reserved as usize).min(24);
                let text = std::str::from_utf8(&op.payload[..len]).ok()?;
                out.push_str(text);
            }
            op::BARRIER => {}
            _ => return None,
        }
    }
    Some(out)
}

impl InputOpSink for Shared {
    fn emit(&self, op: InputOp) {
        let _ = self.emit_input(op);
    }

    fn try_emit(&self, op: InputOp) -> Result<(), String> {
        self.emit_input(op)
    }
}

impl Pointer for Shared {
    fn point(
        &self,
        query: &str,
        agent: AgentId,
        window: u64,
        cursor: CursorState,
    ) -> Option<Rect> {
        self.point_out(query, agent, window, cursor)
    }
}

impl ToolToggle for Shared {
    fn tool(&self, id: &str, on: bool) {
        self.set_tool_active(id, on);
    }
}

impl DaemonBridge for Shared {
    fn catalog(&self) -> Arc<DaemonCatalog> {
        self.daemon_catalog()
    }

    fn execute(&self, name: &str, args: &str) -> Result<(), String> {
        if !daemon_command_allowed(name) {
            return Err(format!("daemon command not allowed: {name}"));
        }
        let catalog = self.daemon_catalog();
        let value = catalog.validate(name, args)?;
        self.daemon.execute_command(name, &value)?;
        self.log_app(&format!("daemon command: {name}"));
        self.log_debug(&format!(
            "daemon command args: {name} {}",
            redacted_args(&value.to_string())
        ));
        Ok(())
    }
}

impl Opener for Shared {
    fn open(&self, app: &str, timeout: Duration) -> Result<(), String> {
        let query = app.trim();
        if query.is_empty() {
            return Err("empty app name".to_owned());
        }
        let existing = self.windows.lock().unwrap().clone();
        self.daemon.command("apps", json!({ "open": query }))?;
        self.log_app(&format!("open app: {query}"));
        if self.wait_new_window(&existing, timeout).is_some() {
            Ok(())
        } else {
            Err(format!(
                "app window did not appear within {} ms",
                timeout.as_millis()
            ))
        }
    }
}

impl StateSink for Shared {
    fn publish(&self, state: &LupaState) {
        for agent in &state.agents {
            self.plugin.set_color(agent.id, u16::from(agent.color));
            self.note_target_window(agent.window);
        }
        let status_bubbles = self.status_bubbles(state);
        let _push = self.state_push.lock().unwrap();
        let json = {
            let mut current = self.state.lock().unwrap();
            current.orchestrator = state.clone();
            current.thinking = self.gemma_generating.load(Ordering::Acquire) > 0
                || agent_thinking(state);
            for (agent, text) in status_bubbles {
                add_bubble(
                    &mut current.bubbles,
                    &self.next_bubble,
                    agent,
                    "status",
                    &text,
                );
            }
            let include_commands = current.commands_pending;
            current.commands_pending = false;
            Self::build_state_json(&current, include_commands)
        };
        self.daemon.push_state(json);
    }
}

fn add_bubble(
    bubbles: &mut Vec<Bubble>,
    next_bubble: &AtomicU64,
    agent: u64,
    kind: &'static str,
    text: &str,
) -> bool {
    let cleaned: String = text
        .chars()
        .map(|ch| {
            if ch == '\n' || ch == '\r' || ch == '\t' {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return false;
    }
    let text: String = cleaned.chars().take(280).collect();
    let id = next_bubble.fetch_add(1, Ordering::Relaxed);
    let ts_ms = lupa_core::clock::now_ns() / 1_000_000;
    bubbles.retain(|bubble| bubble.agent != agent && !(kind == "status" && bubble.kind == "status"));
    bubbles.push(Bubble {
        id,
        agent,
        kind,
        text,
        ts_ms,
    });
    if bubbles.len() > 3 {
        let excess = bubbles.len() - 3;
        bubbles.drain(..excess);
    }
    true
}

fn status_bubble_text(status: &str) -> String {
    match status {
        "thinking" => "Thinking about the next step".to_owned(),
        "acting" => "Acting on the screen".to_owned(),
        "verifying" => "Checking the result".to_owned(),
        "awaiting_confirm" => "Waiting for confirmation".to_owned(),
        "paused" => "Paused".to_owned(),
        "done" => "Done".to_owned(),
        "stopped" => "Stopped".to_owned(),
        "killed" => "Stopped".to_owned(),
        "error" => "Hit an error".to_owned(),
        other => other.chars().take(280).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn new_status_bubble_replaces_previous_status_for_every_agent() {
        let mut bubbles = Vec::new();
        let next = AtomicU64::new(1);
        assert!(add_bubble(&mut bubbles, &next, 1, "status", "thinking"));
        assert!(add_bubble(&mut bubbles, &next, 2, "say", "hello"));
        assert!(add_bubble(&mut bubbles, &next, 3, "status", "waiting"));
        assert_eq!(bubbles.len(), 2);
        assert!(
            bubbles
                .iter()
                .all(|bubble| bubble.kind == "say" || bubble.agent == 3)
        );
        assert_eq!(bubbles[1].agent, 3);
        assert_eq!(bubbles[1].text, "waiting");
    }
}
