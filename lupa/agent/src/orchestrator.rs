use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use lupa_core::ids::{AgentId, ElementId};
use lupa_core::proto::{InputOp, op};
use lupa_eyes::ElementKind;
use lupa_hands::batch::{Batch, Button};
use lupa_hands::motion::Point;
use lupa_intents::{ArgSpec, CommandId};
use lupa_mind::{Action, Backend, CancelToken, Scene, Token, build_request};

use crate::actions::{self, ThinkError, Verify};
use crate::fast::{FastCommand, FastFeedResult, FastHit, FastPath};
use crate::safety::{self, RiskAssessment};
use crate::state::{AgentState, ConfirmState, LupaState, StateSink};
use crate::types::{
    Budget, Clock, Config, CursorState, HeldInputs, InputOpSink, Observation, PALETTE_COUNT, Plan,
    WorkerPlan, WorkerReport, WorkerStatus,
};

pub const PLAN_SYSTEM_PROMPT: &str = "You are lupa's orchestrator. Split the user's request into parallel worker tasks. Reply with one worker per line in the form: worker <window> <task>. Use only the given window ids. If the request cannot be split, emit one line. Reply with only those lines.";

pub fn plan_request<B: Backend + ?Sized>(
    backend: &B,
    request: &str,
    windows: &[u64],
    max_workers: usize,
) -> Plan {
    let trimmed = request.trim();
    if trimmed.is_empty() {
        return Plan::default();
    }
    let window_list = if windows.is_empty() {
        "none".to_owned()
    } else {
        windows
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let user_text = format!("Available windows: {window_list}\nUser request: {trimmed}");
    let mut req = build_request(&Scene::default(), &user_text);
    req.system = PLAN_SYSTEM_PROMPT.to_owned();
    req.grammar = None;
    req.max_tokens = Some(512);
    req.stop.clear();
    let mut output = String::new();
    let result = backend.complete(&req, &mut |Token(chunk)| output.push_str(&chunk));
    let fallback_window = windows.first().copied().unwrap_or(0);
    let fallback = Plan {
        workers: vec![WorkerPlan {
            request: trimmed.to_owned(),
            window: fallback_window,
        }],
    };
    match result {
        Ok(_) => {
            let plan = parse_plan_output(&output, trimmed, fallback_window, max_workers);
            if plan.workers.is_empty() {
                fallback
            } else {
                plan
            }
        }
        Err(_) => fallback,
    }
}

fn parse_plan_output(
    output: &str,
    request: &str,
    fallback_window: u64,
    max_workers: usize,
) -> Plan {
    let limit = max_workers.max(1);
    let mut workers = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(head) = parts.next() else {
            continue;
        };
        if !head.eq_ignore_ascii_case("worker") {
            continue;
        }
        let Some(window_word) = parts.next() else {
            continue;
        };
        let Ok(window) = window_word.parse::<u64>() else {
            continue;
        };
        let task = parts.collect::<Vec<_>>().join(" ");
        if task.is_empty() {
            continue;
        }
        workers.push(WorkerPlan {
            request: task,
            window,
        });
        if workers.len() >= limit {
            break;
        }
    }
    if workers.is_empty() && !request.trim().is_empty() {
        workers.push(WorkerPlan {
            request: request.trim().to_owned(),
            window: fallback_window,
        });
    }
    Plan { workers }
}

struct WorkerSpec {
    id: AgentId,
    name: String,
    color: u8,
    window: u64,
    request: String,
    budget: Budget,
}

struct FastPending {
    action: Action,
    window: u64,
    agent: AgentId,
    observation: Observation,
}

struct PendingConfirm {
    id: String,
    agent: AgentId,
    action: String,
    deadline_ns: u64,
    deadline_ms: u64,
    decision: Option<bool>,
    fast: Option<FastPending>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Halt {
    None,
    Stop,
    Kill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EarlyState {
    None,
    Pending {
        command: CommandId,
        window: u64,
        element: u32,
        agent: AgentId,
    },
    Emitted {
        command: CommandId,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FastBatchKind {
    Full,
    MoveOnly,
    PressOnly,
}

struct FastEmitPlan {
    agent: AgentId,
    window: u64,
    cursor: CursorState,
    epoch: u64,
    acting_state: LupaState,
    observation: Observation,
    action: Action,
    kind: FastBatchKind,
    notify: bool,
}

enum FastPlan {
    Done(bool),
    Publish {
        state: LupaState,
        result: bool,
        notify: bool,
    },
    Emit(FastEmitPlan),
}

struct WorkerEntry {
    spec: WorkerSpec,
    status: WorkerStatus,
    status_detail: Option<String>,
    cursor: CursorState,
    held: HeldInputs,
    paused: bool,
    halt: Halt,
    cancel: CancelToken,
    thinking: bool,
    fast_cancelled: bool,
    done: bool,
    seen_obs: u64,
    steps: u32,
    tokens: u64,
}

struct FastAgent {
    id: AgentId,
    color: u8,
    window: u64,
    cursor: CursorState,
    status: WorkerStatus,
    held: HeldInputs,
}

struct WindowFrame {
    generation: u64,
    obs: Observation,
}

struct Core {
    clock: Arc<dyn Clock>,
    autonomous: bool,
    locked: bool,
    stop_epoch: u64,
    workers: Vec<WorkerEntry>,
    fast_agent: Option<FastAgent>,
    last_fields: BTreeMap<u64, ElementId>,
    early: EarlyState,
    external: BTreeMap<AgentId, u8>,
    observations: BTreeMap<u64, WindowFrame>,
    next_obs_gen: u64,
    confirms: Vec<PendingConfirm>,
    next_confirm: u64,
    next_agent: u16,
    next_color: u8,
}

impl Core {
    fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            autonomous: false,
            locked: false,
            stop_epoch: 0,
            workers: Vec::new(),
            fast_agent: None,
            last_fields: BTreeMap::new(),
            early: EarlyState::None,
            external: BTreeMap::new(),
            observations: BTreeMap::new(),
            next_obs_gen: 0,
            confirms: Vec::new(),
            next_confirm: 0,
            next_agent: 1,
            next_color: 0,
        }
    }

    fn pick_fast_agent(&mut self, window: u64) -> AgentId {
        let active = self
            .workers
            .iter()
            .find(|worker| {
                !worker.done && worker.halt == Halt::None && worker.spec.window == window
            })
            .map(|worker| worker.spec.id)
            .or_else(|| {
                self.workers
                    .iter()
                    .find(|worker| !worker.done && worker.halt == Halt::None)
                    .map(|worker| worker.spec.id)
            });
        match active {
            Some(agent) => agent,
            None => self.ensure_fast_agent(window),
        }
    }

    fn default_window(&self) -> u64 {
        self.workers
            .iter()
            .rev()
            .find(|worker| !worker.done && worker.halt == Halt::None && worker.spec.window != 0)
            .map(|worker| worker.spec.window)
            .or_else(|| {
                self.workers
                    .iter()
                    .rev()
                    .find(|worker| worker.spec.window != 0)
                    .map(|worker| worker.spec.window)
            })
            .or_else(|| {
                self.fast_agent
                    .as_ref()
                    .filter(|agent| agent.window != 0)
                    .map(|agent| agent.window)
            })
            .or_else(|| {
                self.observations
                    .keys()
                    .next_back()
                    .copied()
                    .filter(|window| *window != 0)
            })
            .unwrap_or(0)
    }

    fn prune_confirms(&mut self, now_ns: u64) {
        self.confirms
            .retain(|confirm| confirm.deadline_ns > now_ns || confirm.decision.is_some());
    }

    fn agent_id_taken(&self, id: AgentId) -> bool {
        self.external.contains_key(&id)
            || self.workers.iter().any(|worker| worker.spec.id == id)
            || self.fast_agent.as_ref().is_some_and(|agent| agent.id == id)
    }

    fn alloc_agent_id(&mut self) -> AgentId {
        let mut id = AgentId(self.next_agent);
        while self.agent_id_taken(id) {
            id = AgentId(id.0.saturating_add(1));
        }
        self.next_agent = id.0.saturating_add(1);
        id
    }

    fn ensure_fast_agent(&mut self, window: u64) -> AgentId {
        if self.fast_agent.is_none() {
            let id = self.alloc_agent_id();
            let color = self.next_color;
            self.next_color = (self.next_color + 1) % PALETTE_COUNT;
            self.fast_agent = Some(FastAgent {
                id,
                color,
                window,
                cursor: CursorState::default(),
                status: WorkerStatus::Idle,
                held: HeldInputs::default(),
            });
        }
        let agent = self.fast_agent.as_mut().expect("fast agent");
        agent.window = window;
        agent.id
    }
}

#[derive(Clone, Copy, Debug)]
struct Flags {
    stop: bool,
    hard_kill: bool,
    paused: bool,
    locked: bool,
    fast_cancelled: bool,
}

enum ConfirmOutcome {
    Confirmed,
    Denied,
    Aborted,
}

enum VerifyOutcome {
    Verified,
    StoppedOrKilled,
    TimedOut,
}

struct Shared {
    backend: Arc<dyn Backend + Send + Sync>,
    input: Arc<dyn InputOpSink>,
    states: Arc<dyn StateSink>,
    config: Config,
    core: Mutex<Core>,
    cv: Condvar,
    fast: Mutex<FastPath>,
}

fn truncate_text(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn status_text(status: WorkerStatus, detail: Option<&str>) -> String {
    if status == WorkerStatus::Error
        && let Some(reason) = detail
    {
        let cleaned: String = reason
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        return truncate_text(&format!("error: {}", cleaned.trim()), 64);
    }
    status.as_str().to_owned()
}

fn snapshot(core: &mut Core) -> LupaState {
    let now_ns = core.clock.now_ns();
    core.prune_confirms(now_ns);
    let mut agents: Vec<AgentState> = core
        .workers
        .iter()
        .map(|worker| AgentState {
            id: worker.spec.id,
            name: worker.spec.name.clone(),
            color: worker.spec.color,
            status: status_text(worker.status, worker.status_detail.as_deref()),
            window: worker.spec.window,
            cursor: worker.cursor,
        })
        .collect();
    if let Some(agent) = &core.fast_agent {
        agents.push(AgentState {
            id: agent.id,
            name: format!("agent {}", agent.id.0),
            color: agent.color,
            status: status_text(agent.status, None),
            window: agent.window,
            cursor: agent.cursor,
        });
    }
    for (id, color) in &core.external {
        if agents.iter().any(|agent| agent.id == *id) {
            continue;
        }
        agents.push(AgentState {
            id: *id,
            name: format!("agent {}", id.0),
            color: *color,
            status: "external".to_owned(),
            window: 0,
            cursor: CursorState::default(),
        });
    }
    LupaState {
        agents,
        confirm: core.confirms.last().map(|confirm| ConfirmState {
            id: confirm.id.clone(),
            agent: confirm.agent,
            action: confirm.action.clone(),
            deadline_ms: confirm.deadline_ms,
        }),
        autonomous: core.autonomous,
    }
}

impl Shared {
    fn publish_state(&self, state: LupaState) {
        self.states.publish(&state);
    }

    fn publish_snapshot(&self) {
        let state = {
            let mut core = self.core.lock().unwrap();
            snapshot(&mut core)
        };
        self.publish_state(state);
    }

    fn snapshot_now(&self) -> LupaState {
        let mut core = self.core.lock().unwrap();
        snapshot(&mut core)
    }

    fn set_status(&self, index: usize, status: WorkerStatus) {
        let state = {
            let mut core = self.core.lock().unwrap();
            if core.workers[index].status == status {
                None
            } else {
                core.workers[index].status = status;
                if status != WorkerStatus::Error {
                    core.workers[index].status_detail = None;
                }
                Some(snapshot(&mut core))
            }
        };
        if let Some(state) = state {
            self.publish_state(state);
        }
    }

    fn worker_flags(&self, index: usize) -> Flags {
        let core = self.core.lock().unwrap();
        let worker = &core.workers[index];
        Flags {
            stop: worker.halt != Halt::None,
            hard_kill: worker.halt == Halt::Kill,
            paused: worker.paused,
            locked: core.locked,
            fast_cancelled: worker.fast_cancelled,
        }
    }

    fn stop_status(&self, index: usize) -> WorkerStatus {
        let core = self.core.lock().unwrap();
        match core.workers[index].halt {
            Halt::Kill => WorkerStatus::Killed,
            Halt::None | Halt::Stop => WorkerStatus::Stopped,
        }
    }

    fn stop_or_kill(&self, index: usize) -> bool {
        let core = self.core.lock().unwrap();
        core.workers[index].halt != Halt::None
    }

    fn autonomous(&self) -> bool {
        self.core.lock().unwrap().autonomous
    }

    fn begin_thinking(&self, index: usize) -> Option<CancelToken> {
        let mut core = self.core.lock().unwrap();
        if core.locked {
            return None;
        }
        if core.workers[index].paused
            || core.workers[index].done
            || core.workers[index].halt != Halt::None
        {
            return None;
        }
        let token = CancelToken::new();
        let worker = &mut core.workers[index];
        worker.cancel = token.clone();
        worker.thinking = true;
        worker.fast_cancelled = false;
        Some(token)
    }

    fn finish_thinking(&self, index: usize) {
        let mut core = self.core.lock().unwrap();
        core.workers[index].thinking = false;
    }

    fn add_tokens(&self, index: usize, delta: u64) {
        let mut core = self.core.lock().unwrap();
        core.workers[index].tokens = core.workers[index].tokens.saturating_add(delta);
    }

    fn set_steps(&self, index: usize, steps: u32) {
        let mut core = self.core.lock().unwrap();
        core.workers[index].steps = steps;
    }

    fn worker_cursor(&self, index: usize) -> CursorState {
        self.core.lock().unwrap().workers[index].cursor
    }

    fn prepare_op(&self, index: usize, op: InputOp) -> bool {
        let mut core = self.core.lock().unwrap();
        if core.locked {
            return false;
        }
        let worker = &mut core.workers[index];
        if worker.paused || worker.done || worker.halt != Halt::None {
            return false;
        }
        track_op(worker, op);
        true
    }

    fn track_op_for_agent(&self, agent: AgentId, op: InputOp) {
        let mut core = self.core.lock().unwrap();
        if let Some(worker) = core
            .workers
            .iter_mut()
            .find(|worker| worker.spec.id == agent)
        {
            track_op(worker, op);
            return;
        }
        if let Some(fast) = core.fast_agent.as_mut()
            && fast.id == agent
        {
            if op.kind == op::MOVE {
                fast.cursor = CursorState {
                    x: op.x,
                    y: op.y,
                    visible: true,
                };
            }
            fast.held.track(&op);
        }
    }

    fn finish_fast_acting(&self, agent: AgentId) {
        let (state, releases) = {
            let mut core = self.core.lock().unwrap();
            let mut releases = Vec::new();
            if let Some(worker) = core
                .workers
                .iter_mut()
                .find(|worker| worker.spec.id == agent)
            {
                if worker.status == WorkerStatus::Acting {
                    worker.status = WorkerStatus::Idle;
                }
                let cursor = worker.cursor;
                releases.extend(worker.held.release_ops(agent, worker.spec.window, cursor));
            }
            if let Some(fast) = core.fast_agent.as_mut()
                && fast.id == agent
            {
                if fast.status == WorkerStatus::Acting {
                    fast.status = WorkerStatus::Idle;
                }
                releases.extend(fast.held.release_ops(fast.id, fast.window, fast.cursor));
            }
            (snapshot(&mut core), releases)
        };
        for op in releases {
            self.input.emit(op);
        }
        self.publish_state(state);
    }

    fn note_clicked_field(&self, window: u64, observation: &Observation, element: u32) {
        if let Some(found) = observation
            .elements
            .iter()
            .find(|item| item.id.0 == element && item.kind == ElementKind::Field)
        {
            let mut core = self.core.lock().unwrap();
            core.last_fields.insert(window, found.id);
        }
    }

    fn fast_action_gate(&self, epoch: u64) -> bool {
        let core = self.core.lock().unwrap();
        !core.locked && core.stop_epoch == epoch
    }

    fn release_worker_held(&self, index: usize) -> Vec<InputOp> {
        let mut core = self.core.lock().unwrap();
        let worker = &mut core.workers[index];
        let agent = worker.spec.id;
        let window = worker.spec.window;
        let cursor = worker.cursor;
        worker.held.release_ops(agent, window, cursor)
    }

    fn drain_all_releases(core: &mut Core) -> Vec<InputOp> {
        let mut ops = Vec::new();
        for worker in &mut core.workers {
            let agent = worker.spec.id;
            let window = worker.spec.window;
            let cursor = worker.cursor;
            ops.extend(worker.held.release_ops(agent, window, cursor));
        }
        if let Some(fast) = core.fast_agent.as_mut() {
            let agent = fast.id;
            let window = fast.window;
            let cursor = fast.cursor;
            ops.extend(fast.held.release_ops(agent, window, cursor));
        }
        ops
    }

    fn wait_runnable(&self, index: usize) -> bool {
        loop {
            let mut core = self.core.lock().unwrap();
            if core.workers[index].halt != Halt::None {
                return false;
            }
            let paused = core.workers[index].paused;
            let locked = core.locked;
            if !paused && !locked {
                return true;
            }
            let desired = if locked {
                WorkerStatus::Locked
            } else {
                WorkerStatus::Paused
            };
            if core.workers[index].status != desired {
                core.workers[index].status = desired;
                let state = snapshot(&mut core);
                drop(core);
                self.publish_state(state);
                continue;
            }
            core = self.cv.wait(core).unwrap();
        }
    }

    fn wait_observation(&self, index: usize) -> Option<(Observation, u64)> {
        loop {
            if !self.wait_runnable(index) {
                return None;
            }
            let mut core = self.core.lock().unwrap();
            if core.workers[index].halt != Halt::None {
                return None;
            }
            if core.locked || core.workers[index].paused {
                continue;
            }
            let window = core.workers[index].spec.window;
            if let Some(frame) = core.observations.get(&window)
                && frame.generation > core.workers[index].seen_obs
            {
                let obs = frame.obs.clone();
                let generation = frame.generation;
                core.workers[index].seen_obs = generation;
                return Some((obs, generation));
            }
            core = self.cv.wait(core).unwrap();
        }
    }

    fn request_confirm(&self, index: usize, action: String) -> Option<(String, u64)> {
        let mut core = self.core.lock().unwrap();
        if core.locked || core.workers[index].paused || core.workers[index].halt != Halt::None {
            return None;
        }
        let now_ns = core.clock.now_ns();
        core.prune_confirms(now_ns);
        let timeout_ns = self.config.confirm_timeout_ms.saturating_mul(1_000_000);
        let deadline_ns = now_ns.saturating_add(timeout_ns);
        let deadline_ms = now_ns / 1_000_000 + self.config.confirm_timeout_ms;
        core.next_confirm = core.next_confirm.wrapping_add(1);
        let id = format!("c{}", core.next_confirm);
        let agent = core.workers[index].spec.id;
        core.confirms.push(PendingConfirm {
            id: id.clone(),
            agent,
            action,
            deadline_ns,
            deadline_ms,
            decision: None,
            fast: None,
        });
        let state = snapshot(&mut core);
        drop(core);
        self.publish_state(state);
        Some((id, deadline_ns))
    }

    fn wait_confirm(&self, index: usize, id: &str, deadline_ns: u64) -> ConfirmOutcome {
        let (outcome, state) = {
            let mut core = self.core.lock().unwrap();
            loop {
                let now_ns = core.clock.now_ns();
                core.prune_confirms(now_ns);
                if core.locked
                    || core.workers[index].paused
                    || core.workers[index].halt != Halt::None
                {
                    if let Some(pos) = core.confirms.iter().position(|c| c.id == id) {
                        core.confirms.remove(pos);
                    }
                    break (ConfirmOutcome::Aborted, Some(snapshot(&mut core)));
                }
                let Some(pos) = core.confirms.iter().position(|c| c.id == id) else {
                    let outcome = if now_ns >= deadline_ns {
                        ConfirmOutcome::Denied
                    } else {
                        ConfirmOutcome::Aborted
                    };
                    break (outcome, None);
                };
                if let Some(yes) = core.confirms[pos].decision {
                    core.confirms.remove(pos);
                    let outcome = if yes {
                        ConfirmOutcome::Confirmed
                    } else {
                        ConfirmOutcome::Denied
                    };
                    break (outcome, Some(snapshot(&mut core)));
                }
                let confirm_deadline = core.confirms[pos].deadline_ns;
                if now_ns >= confirm_deadline {
                    core.confirms.remove(pos);
                    break (ConfirmOutcome::Denied, Some(snapshot(&mut core)));
                }
                let remaining_ns = confirm_deadline - now_ns;
                let (guard, _) = self
                    .cv
                    .wait_timeout(core, Duration::from_nanos(remaining_ns))
                    .unwrap();
                core = guard;
            }
        };
        if let Some(state) = state {
            self.publish_state(state);
        }
        outcome
    }

    fn wait_verify(
        &self,
        index: usize,
        window: u64,
        obs_gen: u64,
        verify: Verify,
        timeout_ms: u32,
    ) -> VerifyOutcome {
        let mut core = self.core.lock().unwrap();
        let deadline_ns = core
            .clock
            .now_ns()
            .saturating_add(u64::from(timeout_ms).saturating_mul(1_000_000));
        loop {
            if core.workers[index].halt != Halt::None {
                return VerifyOutcome::StoppedOrKilled;
            }
            if core.workers[index].paused || core.locked {
                drop(core);
                if !self.wait_runnable(index) {
                    return VerifyOutcome::StoppedOrKilled;
                }
                core = self.core.lock().unwrap();
                continue;
            }
            if let Some(frame) = core.observations.get(&window)
                && frame.generation > obs_gen
            {
                let ok = match &verify {
                    Verify::None | Verify::NextFrame => true,
                    Verify::Condition(condition) => {
                        actions::condition_matches(&frame.obs, condition)
                    }
                };
                if ok {
                    return VerifyOutcome::Verified;
                }
            }
            let now_ns = core.clock.now_ns();
            if now_ns >= deadline_ns {
                return VerifyOutcome::TimedOut;
            }
            let remaining_ns = deadline_ns - now_ns;
            let (guard, _) = self
                .cv
                .wait_timeout(core, Duration::from_nanos(remaining_ns))
                .unwrap();
            core = guard;
        }
    }

    fn finish_worker(&self, index: usize, status: WorkerStatus, detail: Option<String>) {
        let state = {
            let mut core = self.core.lock().unwrap();
            let worker = &mut core.workers[index];
            worker.status = status;
            worker.status_detail = detail;
            worker.done = true;
            worker.thinking = false;
            snapshot(&mut core)
        };
        self.publish_state(state);
    }
}

fn track_op(worker: &mut WorkerEntry, op: InputOp) {
    if op.kind == op::MOVE {
        worker.cursor = CursorState {
            x: op.x,
            y: op.y,
            visible: true,
        };
    }
    worker.held.track(&op);
}

fn action_element(action: &Action) -> Option<u32> {
    match action {
        Action::Click { element } if *element != 0 => Some(*element),
        Action::Type { element, .. } if *element != 0 => Some(*element),
        _ => None,
    }
}

fn click_element(action: &Action) -> Option<u32> {
    match action {
        Action::Click { element } => Some(*element),
        _ => None,
    }
}

fn fast_batch(
    action: &Action,
    observation: &Observation,
    cursor: CursorState,
    config: &Config,
) -> Result<Batch, actions::ActError> {
    match action {
        Action::Type { element, text } if *element == 0 => Ok(Batch::new()
            .move_to(Point::new(cursor.x, cursor.y), config.motion)
            .type_text(text)
            .wait_for_change(config.verify_timeout_ms)),
        _ => actions::action_to_batch(action, observation, config)?
            .ok_or(actions::ActError::UnknownElement(0)),
    }
}

fn move_only_batch(
    action: &Action,
    observation: &Observation,
    config: &Config,
) -> Result<Batch, actions::ActError> {
    match action {
        Action::Click { element } => {
            let found = observation
                .elements
                .iter()
                .find(|item| item.id.0 == *element)
                .ok_or(actions::ActError::UnknownElement(*element))?;
            let center = Point::new(
                found.rect.x as f32 + found.rect.w as f32 / 2.0,
                found.rect.y as f32 + found.rect.h as f32 / 2.0,
            );
            Ok(Batch::new().move_to(center, config.motion))
        }
        _ => fast_batch(action, observation, CursorState::default(), config),
    }
}

fn press_batch(config: &Config) -> Result<Batch, actions::ActError> {
    Ok(Batch::new()
        .click(Button::Left)
        .wait_for_change(config.verify_timeout_ms))
}

fn cancel_thinking_workers(core: &mut Core) -> bool {
    let mut cancelled = false;
    for worker in core.workers.iter_mut() {
        if worker.thinking && worker.halt == Halt::None {
            worker.cancel.cancel();
            worker.fast_cancelled = true;
            cancelled = true;
        }
    }
    cancelled
}

fn mark_acting(core: &mut Core, agent: AgentId, window: u64) -> (CursorState, u64, LupaState) {
    let cursor = if let Some(worker) = core
        .workers
        .iter_mut()
        .find(|worker| worker.spec.id == agent)
    {
        worker.status = WorkerStatus::Acting;
        worker.cursor.visible = true;
        worker.cursor
    } else if let Some(fast) = core.fast_agent.as_mut()
        && fast.id == agent
    {
        fast.status = WorkerStatus::Acting;
        fast.window = window;
        fast.cursor.visible = true;
        fast.cursor
    } else {
        CursorState::default()
    };
    let epoch = core.stop_epoch;
    let acting_state = snapshot(core);
    (cursor, epoch, acting_state)
}

pub struct Orchestrator {
    shared: Arc<Shared>,
    handles: Mutex<Vec<JoinHandle<WorkerReport>>>,
}

impl Orchestrator {
    pub fn new(
        backend: Arc<dyn Backend + Send + Sync>,
        input: Arc<dyn InputOpSink>,
        states: Arc<dyn StateSink>,
        config: Config,
    ) -> Self {
        let clock = config.clock.clone();
        Self {
            shared: Arc::new(Shared {
                backend,
                input,
                states,
                config,
                core: Mutex::new(Core::new(clock)),
                cv: Condvar::new(),
                fast: Mutex::new(FastPath::new()),
            }),
            handles: Mutex::new(Vec::new()),
        }
    }

    pub fn plan(&self, request: &str, windows: &[u64]) -> Plan {
        plan_request(
            &*self.shared.backend,
            request,
            windows,
            self.shared.config.max_workers,
        )
    }

    pub fn submit(&self, request: &str, windows: &[u64]) -> Vec<AgentId> {
        let plan = self.plan(request, windows);
        self.start_plan(plan)
    }

    pub fn start_plan(&self, plan: Plan) -> Vec<AgentId> {
        let mut new_workers = Vec::new();
        let mut ids = Vec::new();
        let state;
        {
            let mut core = self.shared.core.lock().unwrap();
            let limit = self.shared.config.max_workers.min(plan.workers.len());
            for wp in plan.workers.into_iter().take(limit) {
                let id = core.alloc_agent_id();
                let color = core.next_color;
                core.next_color = (core.next_color + 1) % PALETTE_COUNT;
                let index = core.workers.len();
                core.workers.push(WorkerEntry {
                    spec: WorkerSpec {
                        id,
                        name: format!("agent {}", id.0),
                        color,
                        window: wp.window,
                        request: wp.request,
                        budget: self.shared.config.budget,
                    },
                    status: WorkerStatus::Idle,
                    status_detail: None,
                    cursor: CursorState::default(),
                    held: HeldInputs::default(),
                    paused: false,
                    halt: Halt::None,
                    cancel: CancelToken::new(),
                    thinking: false,
                    fast_cancelled: false,
                    done: false,
                    seen_obs: 0,
                    steps: 0,
                    tokens: 0,
                });
                new_workers.push(index);
                ids.push(id);
            }
            state = snapshot(&mut core);
        }
        self.shared.publish_state(state);
        let mut handles = self.handles.lock().unwrap();
        for index in new_workers {
            let shared = self.shared.clone();
            let handle = thread::Builder::new()
                .name(format!("lupa-agent-{}", index + 1))
                .spawn(move || run_worker(shared, index))
                .expect("spawn worker");
            handles.push(handle);
        }
        ids
    }

    pub fn observe(&self, observation: Observation) {
        {
            let mut fast = self.shared.fast.lock().unwrap();
            fast.update_observation(&observation);
        }
        let mut core = self.shared.core.lock().unwrap();
        core.next_obs_gen = core.next_obs_gen.wrapping_add(1);
        let generation = core.next_obs_gen;
        core.observations.insert(
            observation.window,
            WindowFrame {
                generation,
                obs: observation,
            },
        );
        self.shared.cv.notify_all();
    }

    pub fn register_fast_command(
        &self,
        id: CommandId,
        phrase: &str,
        arg: ArgSpec,
        kind: FastCommand,
    ) {
        let mut fast = self.shared.fast.lock().unwrap();
        fast.register_command(id, phrase, arg, kind);
    }

    pub fn reset_fast_path(&self) {
        {
            let mut fast = self.shared.fast.lock().unwrap();
            fast.reset();
        }
        let mut core = self.shared.core.lock().unwrap();
        core.early = EarlyState::None;
    }

    pub fn fast_path(&self, partial: &str) -> bool {
        self.fast_path_with(partial, 0, false)
    }

    pub fn fast_path_in(&self, partial: &str, target_window: u64) -> bool {
        self.fast_path_with(partial, target_window, false)
    }

    pub fn fast_path_final(&self, partial: &str, target_window: u64) -> bool {
        self.fast_path_with(partial, target_window, true)
    }

    fn fast_path_with(&self, partial: &str, target_window: u64, is_final: bool) -> bool {
        {
            let core = self.shared.core.lock().unwrap();
            if core.locked {
                return false;
            }
        }
        let feed = {
            let mut fast = self.shared.fast.lock().unwrap();
            fast.revise(partial)
        };
        match feed {
            FastFeedResult::Keep => {
                if is_final {
                    self.commit_early_pending()
                } else {
                    false
                }
            }
            FastFeedResult::Retracted => {
                let mut core = self.shared.core.lock().unwrap();
                match core.early {
                    EarlyState::Pending { .. } => {
                        core.early = EarlyState::None;
                        false
                    }
                    EarlyState::Emitted { .. } => true,
                    EarlyState::None => false,
                }
            }
            FastFeedResult::Match(hit) => {
                let plan = self.plan_fast_hit(hit, partial, target_window, is_final);
                self.run_fast_plan(plan)
            }
        }
    }

    fn run_fast_plan(&self, plan: FastPlan) -> bool {
        match plan {
            FastPlan::Done(result) => result,
            FastPlan::Publish {
                state,
                result,
                notify,
            } => {
                if notify {
                    self.shared.cv.notify_all();
                }
                self.shared.publish_state(state);
                result
            }
            FastPlan::Emit(plan) => self.run_fast_emit(plan),
        }
    }

    fn run_fast_emit(&self, plan: FastEmitPlan) -> bool {
        if plan.notify {
            self.shared.cv.notify_all();
        }
        if plan.kind != FastBatchKind::MoveOnly
            && let Some(element) = action_element(&plan.action)
        {
            self.shared
                .note_clicked_field(plan.window, &plan.observation, element);
        }
        let batch = match plan.kind {
            FastBatchKind::MoveOnly => {
                move_only_batch(&plan.action, &plan.observation, &self.shared.config)
            }
            FastBatchKind::PressOnly => press_batch(&self.shared.config),
            FastBatchKind::Full => fast_batch(
                &plan.action,
                &plan.observation,
                plan.cursor,
                &self.shared.config,
            ),
        };
        self.shared.publish_state(plan.acting_state);
        let Ok(batch) = batch else {
            self.shared.finish_fast_acting(plan.agent);
            return true;
        };
        let mut ops = Vec::new();
        batch.encode_from(
            Point::new(plan.cursor.x, plan.cursor.y),
            plan.agent,
            plan.window,
            &mut ops,
        );
        let mut aborted = false;
        for op in ops {
            if !self.shared.fast_action_gate(plan.epoch) {
                aborted = true;
                break;
            }
            self.shared.track_op_for_agent(plan.agent, op);
            self.shared.input.emit(op);
        }
        if !aborted && self.shared.fast_action_gate(plan.epoch) {
            self.shared.publish_snapshot();
        }
        self.shared.finish_fast_acting(plan.agent);
        true
    }

    fn commit_early_pending(&self) -> bool {
        let mut core = self.shared.core.lock().unwrap();
        if core.locked {
            return false;
        }
        let EarlyState::Pending {
            command,
            window,
            element,
            agent,
        } = core.early
        else {
            return false;
        };
        let observation = core
            .observations
            .get(&window)
            .map(|frame| frame.obs.clone())
            .unwrap_or_else(|| Observation {
                window,
                scene: Scene::default(),
                elements: Vec::new(),
                changed: Vec::new(),
            });
        let action = Action::Click { element };
        core.early = EarlyState::Emitted { command };
        let notify = cancel_thinking_workers(&mut core);
        let (cursor, epoch, acting_state) = mark_acting(&mut core, agent, window);
        let plan = FastEmitPlan {
            agent,
            window,
            cursor,
            epoch,
            acting_state,
            observation,
            action,
            kind: FastBatchKind::PressOnly,
            notify,
        };
        drop(core);
        self.run_fast_emit(plan)
    }

    fn plan_fast_hit(
        &self,
        hit: FastHit,
        partial: &str,
        target_window: u64,
        is_final: bool,
    ) -> FastPlan {
        let mut core = self.shared.core.lock().unwrap();
        if core.locked {
            return FastPlan::Done(false);
        }
        let FastHit {
            action: raw_action,
            window: raw_window,
            command,
            early,
            prefix_len,
            complete,
        } = hit;
        let is_type = matches!(raw_action, Action::Type { .. });
        let window = if is_type {
            if target_window != 0 {
                target_window
            } else {
                core.default_window()
            }
        } else {
            raw_window
        };
        if window == 0 {
            return FastPlan::Done(false);
        }
        let observation = if let Some(frame) = core.observations.get(&window) {
            frame.obs.clone()
        } else if is_type {
            Observation {
                window,
                scene: Scene::default(),
                elements: Vec::new(),
                changed: Vec::new(),
            }
        } else {
            return FastPlan::Done(false);
        };
        let action = match raw_action {
            Action::Type { text, .. } => {
                let field = core
                    .last_fields
                    .get(&window)
                    .copied()
                    .filter(|id| observation.elements.iter().any(|item| item.id == *id));
                if core.last_fields.contains_key(&window) && field.is_none() {
                    core.last_fields.remove(&window);
                }
                Action::Type {
                    element: field.map(|id| id.0).unwrap_or(0),
                    text,
                }
            }
            other => other,
        };
        let assessment = safety::classify(&action, &observation.scene, partial);
        let is_click = matches!(action, Action::Click { .. });
        if !is_click {
            core.early = EarlyState::None;
        } else {
            match core.early {
                EarlyState::Emitted { command: emitted } if emitted == command => {
                    return FastPlan::Done(true);
                }
                EarlyState::Emitted { .. } => core.early = EarlyState::None,
                EarlyState::Pending {
                    command: pending, ..
                } if pending != command => {
                    core.early = EarlyState::None;
                }
                _ => {}
            }
            if assessment.risky {
                if matches!(core.early, EarlyState::Pending { .. }) {
                    core.early = EarlyState::None;
                }
                if early {
                    return FastPlan::Done(false);
                }
            } else if early {
                let complete_now = complete || is_final || prefix_len >= 5;
                let current_element = click_element(&action);
                match core.early {
                    EarlyState::Pending {
                        command: pending,
                        window: pwin,
                        element: pelem,
                        agent: pagent,
                    } if pending == command => {
                        if pwin == window && Some(pelem) == current_element {
                            if !complete_now {
                                return FastPlan::Done(true);
                            }
                            core.early = EarlyState::Emitted { command };
                            let notify = cancel_thinking_workers(&mut core);
                            let (cursor, epoch, acting_state) =
                                mark_acting(&mut core, pagent, window);
                            return FastPlan::Emit(FastEmitPlan {
                                agent: pagent,
                                window,
                                cursor,
                                epoch,
                                acting_state,
                                observation,
                                action,
                                kind: FastBatchKind::PressOnly,
                                notify,
                            });
                        }
                        if !complete_now {
                            let Some(element) = current_element else {
                                return FastPlan::Done(false);
                            };
                            core.early = EarlyState::Pending {
                                command,
                                window,
                                element,
                                agent: pagent,
                            };
                            let notify = cancel_thinking_workers(&mut core);
                            let (cursor, epoch, acting_state) =
                                mark_acting(&mut core, pagent, window);
                            return FastPlan::Emit(FastEmitPlan {
                                agent: pagent,
                                window,
                                cursor,
                                epoch,
                                acting_state,
                                observation,
                                action,
                                kind: FastBatchKind::MoveOnly,
                                notify,
                            });
                        }
                        core.early = EarlyState::Emitted { command };
                        let notify = cancel_thinking_workers(&mut core);
                        let (cursor, epoch, acting_state) = mark_acting(&mut core, pagent, window);
                        return FastPlan::Emit(FastEmitPlan {
                            agent: pagent,
                            window,
                            cursor,
                            epoch,
                            acting_state,
                            observation,
                            action,
                            kind: FastBatchKind::Full,
                            notify,
                        });
                    }
                    _ => {
                        let agent = core.pick_fast_agent(window);
                        if !complete_now {
                            let Some(element) = current_element else {
                                return FastPlan::Done(false);
                            };
                            core.early = EarlyState::Pending {
                                command,
                                window,
                                element,
                                agent,
                            };
                            let notify = cancel_thinking_workers(&mut core);
                            let (cursor, epoch, acting_state) =
                                mark_acting(&mut core, agent, window);
                            return FastPlan::Emit(FastEmitPlan {
                                agent,
                                window,
                                cursor,
                                epoch,
                                acting_state,
                                observation,
                                action,
                                kind: FastBatchKind::MoveOnly,
                                notify,
                            });
                        }
                        core.early = EarlyState::Emitted { command };
                    }
                }
            } else if let EarlyState::Pending {
                command: pending,
                window: pwin,
                element: pelem,
                agent: pagent,
            } = core.early
                && pending == command
            {
                let same = pwin == window && Some(pelem) == click_element(&action);
                core.early = EarlyState::Emitted { command };
                let notify = cancel_thinking_workers(&mut core);
                let (cursor, epoch, acting_state) = mark_acting(&mut core, pagent, window);
                let kind = if same {
                    FastBatchKind::PressOnly
                } else {
                    FastBatchKind::Full
                };
                return FastPlan::Emit(FastEmitPlan {
                    agent: pagent,
                    window,
                    cursor,
                    epoch,
                    acting_state,
                    observation,
                    action,
                    kind,
                    notify,
                });
            }
        }
        let agent = core.pick_fast_agent(window);
        let cancelled = cancel_thinking_workers(&mut core);
        if assessment.requires_confirm(core.autonomous) {
            let now_ns = core.clock.now_ns();
            core.prune_confirms(now_ns);
            let timeout_ns = self
                .shared
                .config
                .confirm_timeout_ms
                .saturating_mul(1_000_000);
            let deadline_ns = now_ns.saturating_add(timeout_ns);
            let deadline_ms = now_ns / 1_000_000 + self.shared.config.confirm_timeout_ms;
            core.next_confirm = core.next_confirm.wrapping_add(1);
            let id = format!("c{}", core.next_confirm);
            let description = safety::describe_action(&action, &observation.scene);
            core.confirms.push(PendingConfirm {
                id,
                agent,
                action: description,
                deadline_ns,
                deadline_ms,
                decision: None,
                fast: Some(FastPending {
                    action: action.clone(),
                    window,
                    agent,
                    observation: observation.clone(),
                }),
            });
            let state = snapshot(&mut core);
            return FastPlan::Publish {
                state,
                result: true,
                notify: cancelled,
            };
        }
        let (cursor, epoch, acting_state) = mark_acting(&mut core, agent, window);
        FastPlan::Emit(FastEmitPlan {
            agent,
            window,
            cursor,
            epoch,
            acting_state,
            observation,
            action,
            kind: FastBatchKind::Full,
            notify: cancelled,
        })
    }

    pub fn user_touched(&self, window: u64) -> Vec<AgentId> {
        let (affected, state) = {
            let mut core = self.shared.core.lock().unwrap();
            let pause_all = self.shared.config.pause_all_on_touch;
            let mut affected = Vec::new();
            for worker in core.workers.iter_mut() {
                if worker.done || worker.halt != Halt::None {
                    continue;
                }
                if (pause_all || worker.spec.window == window) && !worker.paused {
                    worker.paused = true;
                    if !matches!(worker.status, WorkerStatus::Stopped | WorkerStatus::Killed) {
                        worker.status = WorkerStatus::Paused;
                    }
                    if worker.thinking {
                        worker.cancel.cancel();
                    }
                    affected.push(worker.spec.id);
                }
            }
            let state = if affected.is_empty() {
                None
            } else {
                self.shared.cv.notify_all();
                Some(snapshot(&mut core))
            };
            (affected, state)
        };
        if let Some(state) = state {
            self.shared.publish_state(state);
        }
        affected
    }

    pub fn resume(&self, agent: AgentId) -> bool {
        let state = {
            let mut core = self.shared.core.lock().unwrap();
            let Some(worker) = core
                .workers
                .iter_mut()
                .find(|worker| worker.spec.id == agent)
            else {
                return false;
            };
            if !worker.paused {
                return false;
            }
            worker.paused = false;
            if worker.status == WorkerStatus::Paused {
                worker.status = WorkerStatus::Idle;
            }
            self.shared.cv.notify_all();
            Some(snapshot(&mut core))
        };
        if let Some(state) = state {
            self.shared.publish_state(state);
        }
        true
    }

    pub fn resume_all(&self) {
        let state = {
            let mut core = self.shared.core.lock().unwrap();
            let mut changed = false;
            for worker in core.workers.iter_mut() {
                if worker.paused {
                    worker.paused = false;
                    if worker.status == WorkerStatus::Paused {
                        worker.status = WorkerStatus::Idle;
                    }
                    changed = true;
                }
            }
            if changed {
                self.shared.cv.notify_all();
                Some(snapshot(&mut core))
            } else {
                None
            }
        };
        if let Some(state) = state {
            self.shared.publish_state(state);
        }
    }

    pub fn set_autonomous(&self, on: bool) {
        let state = {
            let mut core = self.shared.core.lock().unwrap();
            if core.autonomous == on {
                None
            } else {
                core.autonomous = on;
                Some(snapshot(&mut core))
            }
        };
        if let Some(state) = state {
            self.shared.publish_state(state);
        }
    }

    pub fn autonomous(&self) -> bool {
        self.shared.autonomous()
    }

    pub fn toggle_autonomous(&self) -> bool {
        let (value, state) = {
            let mut core = self.shared.core.lock().unwrap();
            core.autonomous = !core.autonomous;
            let value = core.autonomous;
            (value, snapshot(&mut core))
        };
        self.shared.publish_state(state);
        value
    }

    pub fn voice(&self, text: &str) -> bool {
        let normalized = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim_matches(|c: char| !c.is_alphanumeric() && c != ' ')
            .to_ascii_lowercase();
        match normalized.as_str() {
            "go autonomous" | "autonomous" | "full autonomy" => {
                self.set_autonomous(true);
                true
            }
            "go" | "yes" | "confirm" | "do it" => self.confirm_voice(true),
            "no" | "cancel" | "deny" => self.confirm_voice(false),
            "stop" | "stop all" | "stop everything" => {
                self.stop_all();
                true
            }
            _ => false,
        }
    }

    fn confirm_voice(&self, yes: bool) -> bool {
        let id = {
            let mut core = self.shared.core.lock().unwrap();
            let now_ns = core.clock.now_ns();
            core.prune_confirms(now_ns);
            core.confirms.last().map(|confirm| confirm.id.clone())
        };
        match id {
            Some(id) => self.confirm(&id, yes),
            None => false,
        }
    }

    pub fn confirm(&self, id: &str, yes: bool) -> bool {
        let mut fast_exec = None;
        let mut state = None;
        let mut notify = false;
        let mut accepted = false;
        {
            let mut core = self.shared.core.lock().unwrap();
            let now_ns = core.clock.now_ns();
            let had_expired = core
                .confirms
                .iter()
                .any(|confirm| confirm.deadline_ns <= now_ns && confirm.decision.is_none());
            core.prune_confirms(now_ns);
            if had_expired {
                state = Some(snapshot(&mut core));
                notify = true;
            }
            if let Some(pos) = core.confirms.iter().position(|confirm| confirm.id == id) {
                if now_ns >= core.confirms[pos].deadline_ns {
                    core.confirms.remove(pos);
                    state = Some(snapshot(&mut core));
                    notify = true;
                } else if core.confirms[pos].fast.is_some() {
                    let entry = core.confirms.remove(pos);
                    if yes && !core.locked {
                        fast_exec = entry.fast;
                        accepted = true;
                    } else if !yes {
                        accepted = true;
                    }
                    state = Some(snapshot(&mut core));
                    notify = true;
                } else {
                    core.confirms[pos].decision = Some(yes);
                    accepted = true;
                    notify = true;
                }
            }
        }
        if notify {
            self.shared.cv.notify_all();
        }
        if let Some(state) = state {
            self.shared.publish_state(state);
        }
        if let Some(pending) = fast_exec {
            self.execute_fast_pending(pending);
        }
        accepted
    }

    fn execute_fast_pending(&self, pending: FastPending) {
        let FastPending {
            action,
            window,
            agent,
            observation,
        } = pending;
        let plan = {
            let mut core = self.shared.core.lock().unwrap();
            if core.locked {
                return;
            }
            let (cursor, epoch, acting_state) = mark_acting(&mut core, agent, window);
            FastEmitPlan {
                agent,
                window,
                cursor,
                epoch,
                acting_state,
                observation,
                action,
                kind: FastBatchKind::Full,
                notify: false,
            }
        };
        self.run_fast_emit(plan);
    }

    pub fn register_external_agent(&self, id: AgentId, color: u8) -> bool {
        let state = {
            let mut core = self.shared.core.lock().unwrap();
            if core.workers.iter().any(|worker| worker.spec.id == id)
                || core.fast_agent.as_ref().is_some_and(|agent| agent.id == id)
            {
                return false;
            }
            core.external.insert(id, color % PALETTE_COUNT);
            snapshot(&mut core)
        };
        self.shared.publish_state(state);
        true
    }

    pub fn release_external_agent(&self, id: AgentId) -> bool {
        let state = {
            let mut core = self.shared.core.lock().unwrap();
            if core.external.remove(&id).is_none() {
                return false;
            }
            snapshot(&mut core)
        };
        self.shared.publish_state(state);
        true
    }

    pub fn stop_all(&self) {
        self.stop_internal(false);
    }

    pub fn hard_kill(&self) {
        self.stop_internal(true);
    }

    fn stop_internal(&self, hard: bool) {
        let (releases, state) = {
            let mut core = self.shared.core.lock().unwrap();
            core.stop_epoch = core.stop_epoch.wrapping_add(1);
            core.early = EarlyState::None;
            if let Some(fast) = core.fast_agent.as_mut()
                && fast.status == WorkerStatus::Acting
            {
                fast.status = WorkerStatus::Idle;
            }
            for worker in core.workers.iter_mut() {
                if worker.done {
                    continue;
                }
                worker.cancel.cancel();
                if hard {
                    worker.halt = Halt::Kill;
                    worker.status = WorkerStatus::Killed;
                } else if worker.halt == Halt::None {
                    worker.halt = Halt::Stop;
                    worker.status = WorkerStatus::Stopped;
                }
            }
            core.confirms.clear();
            let releases = Shared::drain_all_releases(&mut core);
            let state = snapshot(&mut core);
            self.shared.cv.notify_all();
            (releases, state)
        };
        for op in releases {
            self.shared.input.emit(op);
        }
        self.shared.publish_state(state);
    }

    pub fn set_locked(&self, locked: bool) {
        let state = {
            let mut core = self.shared.core.lock().unwrap();
            if core.locked == locked {
                return;
            }
            core.locked = locked;
            if locked {
                core.early = EarlyState::None;
                for worker in core.workers.iter_mut() {
                    if worker.done {
                        continue;
                    }
                    if worker.thinking {
                        worker.cancel.cancel();
                    }
                    if !matches!(
                        worker.status,
                        WorkerStatus::Stopped
                            | WorkerStatus::Killed
                            | WorkerStatus::Done
                            | WorkerStatus::Error
                            | WorkerStatus::Denied
                            | WorkerStatus::BudgetExceeded
                            | WorkerStatus::Cancelled
                    ) {
                        worker.status = WorkerStatus::Locked;
                    }
                }
                core.confirms.clear();
            } else {
                for worker in core.workers.iter_mut() {
                    if worker.status == WorkerStatus::Locked {
                        worker.status = WorkerStatus::Idle;
                    }
                }
            }
            self.shared.cv.notify_all();
            Some(snapshot(&mut core))
        };
        if let Some(state) = state {
            self.shared.publish_state(state);
        }
    }

    pub fn is_locked(&self) -> bool {
        self.shared.core.lock().unwrap().locked
    }

    pub fn state(&self) -> LupaState {
        self.shared.snapshot_now()
    }

    pub fn join(&self) -> Vec<WorkerReport> {
        let handles = {
            let mut handles = self.handles.lock().unwrap();
            std::mem::take(&mut *handles)
        };
        handles
            .into_iter()
            .map(|handle| handle.join().expect("worker thread panicked"))
            .collect()
    }
}

fn run_worker(shared: Arc<Shared>, index: usize) -> WorkerReport {
    let (agent, color, window, request, budget) = {
        let core = shared.core.lock().unwrap();
        let spec = &core.workers[index].spec;
        (
            spec.id,
            spec.color,
            spec.window,
            spec.request.clone(),
            spec.budget,
        )
    };
    let started_ns = shared.config.clock.now_ns();
    let mut steps = 0u32;
    let mut tokens = 0u64;
    let mut final_detail: Option<String> = None;
    let final_status: WorkerStatus;
    loop {
        if steps >= budget.max_steps {
            final_status = WorkerStatus::BudgetExceeded;
            break;
        }
        if budget.max_wall_ms > 0
            && shared.config.clock.now_ns().saturating_sub(started_ns) / 1_000_000
                >= budget.max_wall_ms
        {
            final_status = WorkerStatus::BudgetExceeded;
            break;
        }
        if !shared.wait_runnable(index) {
            final_status = shared.stop_status(index);
            break;
        }
        let Some((obs, obs_gen)) = shared.wait_observation(index) else {
            final_status = shared.stop_status(index);
            break;
        };
        shared.set_status(index, WorkerStatus::Thinking);
        let Some(cancel) = shared.begin_thinking(index) else {
            if shared.stop_or_kill(index) {
                final_status = shared.stop_status(index);
                break;
            }
            continue;
        };
        let result = actions::think(&*shared.backend, &obs, &request, cancel);
        shared.finish_thinking(index);
        let flags = shared.worker_flags(index);
        if flags.stop || flags.hard_kill {
            final_status = if flags.hard_kill {
                WorkerStatus::Killed
            } else {
                WorkerStatus::Stopped
            };
            break;
        }
        if flags.fast_cancelled {
            final_status = WorkerStatus::Cancelled;
            break;
        }
        let (action, usage) = match result {
            Ok((action, usage)) => (action, usage),
            Err(ThinkError::Backend(lupa_mind::Error::Cancelled)) => {
                if (flags.paused || flags.locked) && !shared.wait_runnable(index) {
                    final_status = shared.stop_status(index);
                    break;
                }
                continue;
            }
            Err(error) => {
                final_status = WorkerStatus::Error;
                final_detail = Some(think_error_reason(&error));
                break;
            }
        };
        let delta_tokens = usage.input_tokens.saturating_add(usage.output_tokens);
        tokens = tokens.saturating_add(delta_tokens);
        shared.add_tokens(index, delta_tokens);
        if tokens > budget.max_tokens {
            final_status = WorkerStatus::BudgetExceeded;
            break;
        }
        if !shared.wait_runnable(index) {
            final_status = shared.stop_status(index);
            break;
        }
        let flags = shared.worker_flags(index);
        if flags.stop || flags.hard_kill {
            final_status = if flags.hard_kill {
                WorkerStatus::Killed
            } else {
                WorkerStatus::Stopped
            };
            break;
        }
        if flags.fast_cancelled {
            final_status = WorkerStatus::Cancelled;
            break;
        }
        if matches!(action, Action::Done) {
            final_status = WorkerStatus::Done;
            break;
        }
        let assessment: RiskAssessment = safety::classify(&action, &obs.scene, &request);
        if assessment.requires_confirm(shared.autonomous()) {
            shared.set_status(index, WorkerStatus::AwaitingConfirm);
            let Some((confirm_id, deadline_ns)) =
                shared.request_confirm(index, safety::describe_action(&action, &obs.scene))
            else {
                if shared.stop_or_kill(index) {
                    final_status = shared.stop_status(index);
                    break;
                }
                continue;
            };
            match shared.wait_confirm(index, &confirm_id, deadline_ns) {
                ConfirmOutcome::Confirmed => {}
                ConfirmOutcome::Denied => {
                    final_status = WorkerStatus::Denied;
                    break;
                }
                ConfirmOutcome::Aborted => {
                    if shared.stop_or_kill(index) {
                        final_status = shared.stop_status(index);
                        break;
                    }
                    continue;
                }
            }
            if !shared.wait_runnable(index) {
                final_status = shared.stop_status(index);
                break;
            }
            let flags = shared.worker_flags(index);
            if flags.stop || flags.hard_kill {
                final_status = if flags.hard_kill {
                    WorkerStatus::Killed
                } else {
                    WorkerStatus::Stopped
                };
                break;
            }
        }
        if let Some(element) = action_element(&action) {
            shared.note_clicked_field(window, &obs, element);
        }
        shared.set_status(index, WorkerStatus::Acting);
        let batch = match actions::action_to_batch(&action, &obs, &shared.config) {
            Ok(batch) => batch,
            Err(error) => {
                final_status = WorkerStatus::Error;
                final_detail = Some(error.to_string());
                break;
            }
        };
        if let Action::Delegate { task } = &action
            && let Some(delegator) = shared.config.delegator.as_ref()
        {
            delegator.delegate(task, agent, window, color);
        }
        let mut interrupted = false;
        if let Some(batch) = batch {
            let cursor = shared.worker_cursor(index);
            let mut ops = Vec::new();
            batch.encode_from(Point::new(cursor.x, cursor.y), agent, window, &mut ops);
            for op in ops {
                if !shared.prepare_op(index, op) {
                    interrupted = true;
                    break;
                }
                shared.input.emit(op);
            }
            shared.publish_snapshot();
        }
        if interrupted {
            let releases = shared.release_worker_held(index);
            for op in releases {
                shared.input.emit(op);
            }
            shared.publish_snapshot();
            if shared.stop_or_kill(index) {
                final_status = shared.stop_status(index);
                break;
            }
            let flags = shared.worker_flags(index);
            if (flags.paused || flags.locked) && !shared.wait_runnable(index) {
                final_status = shared.stop_status(index);
                break;
            }
            continue;
        }
        let verify = actions::verify_for(&action);
        if !matches!(verify, Verify::None) {
            shared.set_status(index, WorkerStatus::Verifying);
            match shared.wait_verify(
                index,
                window,
                obs_gen,
                verify,
                shared.config.verify_timeout_ms,
            ) {
                VerifyOutcome::Verified => {}
                VerifyOutcome::StoppedOrKilled => {
                    final_status = shared.stop_status(index);
                    break;
                }
                VerifyOutcome::TimedOut => {
                    final_status = WorkerStatus::Timeout;
                    break;
                }
            }
        }
        steps += 1;
        shared.set_steps(index, steps);
        if steps >= budget.max_steps {
            final_status = WorkerStatus::BudgetExceeded;
            break;
        }
    }
    let releases = shared.release_worker_held(index);
    for op in releases {
        shared.input.emit(op);
    }
    shared.finish_worker(index, final_status, final_detail);
    WorkerReport {
        agent,
        color,
        status: final_status,
        steps,
        tokens,
    }
}

fn think_error_reason(error: &ThinkError) -> String {
    match error {
        ThinkError::Backend(lupa_mind::Error::Backend(message)) => message.clone(),
        ThinkError::Backend(other) => other.to_string(),
        ThinkError::Parse(message) => format!("parse: {message}"),
    }
}
