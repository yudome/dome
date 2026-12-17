use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicU8, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use lupa_agent::{
    CursorState, HeldInputs, InputOpSink, LupaState, Orchestrator, StateSink,
    observe_changed,
};
use lupa_core::ids::{AgentId, ElementId};
use lupa_core::proto::{InputOp, op};
use lupa_eyes::{Detection, ElementIndex, Rect, WaitCondition, WaiterId};
use lupa_hands::Batch;
use lupa_hands::motion::Point;
use lupa_mcp::{Ack, AgentHandle, ControlError, Elements, WaitOutcome, WindowInfo};
use serde_json::{Value, json};

use crate::cursor::CursorPump;
use crate::daemon::DaemonLink;
use crate::diag;
use crate::engine::EngineHandle;
use crate::plugin::PluginLink;
use crate::util::{Mailbox, Shutdown, truncate_bytes};

pub struct ExternalCursor {
    pub window: u64,
    pub cursor: CursorState,
}

pub struct AppState {
    pub orchestrator: LupaState,
    pub external_cursors: BTreeMap<AgentId, ExternalCursor>,
    pub listening: bool,
    pub speaking: bool,
    pub levels: [f64; 5],
    pub tts_levels: [f64; 5],
    pub transcript: String,
    pub partial: String,
    pub target_window: String,
    pub target_agent: String,
    pub strokes: Vec<Value>,
    pub commands: Vec<Value>,
    pub commands_pending: bool,
    pub omni_loaded: bool,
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
            speaking: false,
            levels: [0.0; 5],
            tts_levels: [0.0; 5],
            transcript: String::new(),
            partial: String::new(),
            target_window: String::new(),
            target_agent: String::new(),
            strokes: Vec::new(),
            commands: Vec::new(),
            commands_pending: false,
            omni_loaded: false,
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

struct HeldAgent {
    inputs: HeldInputs,
    cursor: CursorState,
    window: u64,
}

pub struct Shared {
    pub(crate) plugin: PluginLink,
    pub(crate) daemon: DaemonLink,
    pub(crate) cursor: CursorPump,
    pub(crate) shutdown: Shutdown,
    engine: Mutex<Option<EngineHandle>>,
    state: Mutex<AppState>,
    index: IndexShared,
    windows: Mutex<BTreeSet<u64>>,
    last_window: AtomicU64,
    held: Mutex<BTreeMap<AgentId, HeldAgent>>,
    next_agent_id: AtomicU16,
    next_color: AtomicU8,
    log_dir: PathBuf,
    capture_wake: Mailbox<()>,
    target_windows: Mutex<BTreeSet<u64>>,
    focused_window: AtomicU64,
    last_marks: Mutex<BTreeMap<u64, String>>,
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

fn agent_json(
    id: String,
    name: &str,
    color: u8,
    status: &str,
    window: u64,
    cursor: CursorState,
) -> Value {
    json!({
        "id": id,
        "name": truncate_bytes(name, 128),
        "color": u64::from(color % 6),
        "status": truncate_bytes(status, 64),
        "window": truncate_bytes(&window.to_string(), 128),
        "cursor": {
            "x": clamp_f32(cursor.x),
            "y": clamp_f32(cursor.y),
            "visible": cursor.visible
        }
    })
}

impl Shared {
    pub fn new(
        plugin: PluginLink,
        daemon: DaemonLink,
        cursor: CursorPump,
        shutdown: Shutdown,
        log_dir: PathBuf,
        capture_wake: Mailbox<()>,
    ) -> Self {
        Self {
            plugin,
            daemon,
            cursor,
            shutdown,
            engine: Mutex::new(None),
            state: Mutex::new(AppState::new()),
            index: IndexShared {
                state: Mutex::new(IndexState {
                    index: ElementIndex::new(),
                    generation: 0,
                    fired: Vec::new(),
                }),
                cv: Condvar::new(),
            },
            windows: Mutex::new(BTreeSet::new()),
            last_window: AtomicU64::new(0),
            held: Mutex::new(BTreeMap::new()),
            next_agent_id: AtomicU16::new(0x8000),
            next_color: AtomicU8::new(0),
            log_dir,
            capture_wake,
            target_windows: Mutex::new(BTreeSet::new()),
            focused_window: AtomicU64::new(0),
            last_marks: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn log_dir(&self) -> &Path {
        &self.log_dir
    }

    pub fn log_app(&self, message: &str) {
        diag::line(&self.log_dir, "lupa.log", message);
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

    pub fn target_windows(&self) -> Vec<u64> {
        self.target_windows.lock().unwrap().iter().copied().collect()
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
            agents.push(agent_json(
                agent.id.0.to_string(),
                &agent.name,
                agent.color,
                &agent.status,
                window,
                cursor,
            ));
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
        let confirm = match &st.orchestrator.confirm {
            Some(confirm) => json!({
                "id": truncate_bytes(&confirm.id, 60),
                "agent": confirm.agent.0.to_string(),
                "action": truncate_bytes(&confirm.action, 120),
                "deadlineMs": confirm.deadline_ms
            }),
            None => Value::Null,
        };
        let mut value = json!({
            "running": true,
            "listening": st.listening,
            "speaking": st.speaking,
            "levels": st.levels.to_vec(),
            "ttsLevels": st.tts_levels.to_vec(),
            "transcript": truncate_bytes(&st.transcript, 4000),
            "partial": truncate_bytes(&st.partial, 1000),
            "agents": agents,
            "target": {
                "window": truncate_bytes(&target_window, 128),
                "agent": truncate_bytes(&target_agent, 64)
            },
            "strokes": st.strokes.clone(),
            "confirm": confirm,
            "autonomous": st.orchestrator.autonomous,
            "omni": if st.omni_loaded { "loaded" } else { "idle" }
        });
        if include_commands
            && let Some(object) = value.as_object_mut()
        {
            object.insert("commands".to_owned(), Value::Array(st.commands.clone()));
        }
        value
    }

    pub fn update_state(&self, update: impl FnOnce(&mut AppState)) {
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

    pub fn emit_input(&self, op: InputOp) -> Result<(), String> {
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
            let _ = self.plugin.emit(op);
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
            self.last_window.store(window, Ordering::Relaxed);
        }
        let marks = {
            let mut state = self.index.state.lock().unwrap();
            state.index.update(window, changed_tiles, detections);
            state.generation = state.generation.wrapping_add(1);
            let observation = observe_changed(&state.index, window, "", changed_tiles.to_vec());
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
        self.last_window.store(window, Ordering::Relaxed);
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

    pub fn windows_info(&self) -> Vec<WindowInfo> {
        self.windows
            .lock()
            .unwrap()
            .iter()
            .map(|id| WindowInfo {
                id: *id,
                title: String::new(),
                app: String::new(),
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
        self.state.lock().unwrap().external_cursors.remove(&agent.id);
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
        for op in ops {
            if let Err(error) = self.emit_input(op) {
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

impl InputOpSink for Shared {
    fn emit(&self, op: InputOp) {
        let _ = self.emit_input(op);
    }
}

impl StateSink for Shared {
    fn publish(&self, state: &LupaState) {
        for agent in &state.agents {
            self.plugin.set_color(agent.id, u16::from(agent.color));
            self.note_target_window(agent.window);
        }
        let json = {
            let mut current = self.state.lock().unwrap();
            current.orchestrator = state.clone();
            let include_commands = current.commands_pending;
            current.commands_pending = false;
            Self::build_state_json(&current, include_commands)
        };
        self.daemon.push_state(json);
    }
}
