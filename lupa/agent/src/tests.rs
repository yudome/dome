use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lupa_core::ids::{AgentId, ElementId};
use lupa_core::proto::{InputOp, op};
use lupa_eyes::{Detection, ElementIndex, ElementKind, Rect};
use lupa_intents::{ArgSpec, CommandId};
use lupa_mind::{
    Action, Backend, ElementMark, Error as MindError, Request, Scene, ScrollDirection, Token, Usage,
};
use serde_json::{Value, json};

use crate::fast::{FastCommand, FastPath, register_app_commands};
use crate::orchestrator::{
    MEMORY_CONTEXT_MARKER, Orchestrator, PLAN_SYSTEM_PROMPT, op_action, plan_request,
    plan_request_windows, status_action,
};
use crate::safety::{
    classify, classify_with_origin, describe_action, describe_action_with_catalog,
    find_risky_keyword,
};
use crate::state::{AgentAction, AgentState, ConfirmState, LupaState, StateSink};
use crate::types::{
    Budget, Clock, Config, CursorState, DaemonBridge, ElementInfo, InputOpSink, Observation, Opener,
    Plan, Pointer, ToolToggle, WindowSummary, WorkerPlan, WorkerStatus, observe,
};

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner())
}

fn test_orchestrator(
    backend: Arc<dyn Backend + Send + Sync>,
    input: Arc<dyn InputOpSink>,
    states: Arc<dyn StateSink>,
    config: Config,
) -> Orchestrator {
    let orch = Orchestrator::new(backend, input, states, config);
    orch.set_locked_silent(false);
    orch
}

struct FakeClock {
    now_ns: AtomicU64,
}

impl FakeClock {
    fn new(now_ns: u64) -> Arc<Self> {
        Arc::new(Self {
            now_ns: AtomicU64::new(now_ns),
        })
    }

    fn advance_ms(&self, ms: u64) {
        self.now_ns
            .fetch_add(ms.saturating_mul(1_000_000), Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now_ns(&self) -> u64 {
        self.now_ns.load(Ordering::SeqCst)
    }
}

fn usage() -> Usage {
    Usage {
        input_tokens: 1,
        output_tokens: 1,
        cached_tokens: 0,
    }
}

fn reply(text: &str, sink: &mut dyn FnMut(Token)) {
    sink(Token(text.to_owned()));
}

struct StateLog {
    states: Arc<Mutex<Vec<LupaState>>>,
    tx: Mutex<mpsc::Sender<LupaState>>,
}

impl StateSink for StateLog {
    fn publish(&self, state: &LupaState) {
        self.states.lock().unwrap().push(state.clone());
        let _ = self.tx.lock().unwrap().send(state.clone());
    }
}

type StateLogParts = (
    Arc<dyn StateSink>,
    Arc<Mutex<Vec<LupaState>>>,
    mpsc::Receiver<LupaState>,
);

fn state_log() -> StateLogParts {
    let (tx, rx) = mpsc::channel();
    let states = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::new(StateLog {
        states: states.clone(),
        tx: Mutex::new(tx),
    });
    (sink, states, rx)
}

fn wait_state(
    rx: &mpsc::Receiver<LupaState>,
    mut predicate: impl FnMut(&LupaState) -> bool,
) -> LupaState {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let state = rx
            .recv_timeout(remaining)
            .unwrap_or_else(|error| panic!("state wait failed: {error}"));
        if predicate(&state) {
            return state;
        }
    }
}

fn input_log() -> (Arc<dyn InputOpSink>, Arc<Mutex<Vec<InputOp>>>) {
    let ops = Arc::new(Mutex::new(Vec::new()));
    let ops_clone = ops.clone();
    let sink: Arc<dyn InputOpSink> = Arc::new(move |op: InputOp| {
        ops_clone.lock().unwrap().push(op);
    });
    (sink, ops)
}

struct FailingInput {
    attempts: AtomicUsize,
}

impl InputOpSink for FailingInput {
    fn emit(&self, _op: InputOp) {}

    fn try_emit(&self, _op: InputOp) -> Result<(), String> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        Err("delivery failed".to_owned())
    }
}

struct QueuedBackend {
    steps: Mutex<VecDeque<String>>,
}

impl QueuedBackend {
    fn new(steps: &[&str]) -> Self {
        Self {
            steps: Mutex::new(steps.iter().map(|step| (*step).to_owned()).collect()),
        }
    }
}

impl Backend for QueuedBackend {
    fn complete(&self, req: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        if req.cancel.is_cancelled() {
            return Err(MindError::Cancelled);
        }
        let step = self
            .steps
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| MindError::Backend("script empty".to_owned()))?;
        sink(Token(step));
        Ok(usage())
    }
}

struct FnBackend<F>(F);

impl<F> Backend for FnBackend<F>
where
    F: Fn(&Request, &mut dyn FnMut(Token)) -> Result<Usage, MindError> + Send + Sync,
{
    fn complete(&self, req: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        (self.0)(req, sink)
    }
}

struct TrackBackend<F> {
    inner: F,
    ends: Arc<AtomicUsize>,
}

impl<F> Backend for TrackBackend<F>
where
    F: Fn(&Request, &mut dyn FnMut(Token)) -> Result<Usage, MindError> + Send + Sync,
{
    fn complete(&self, req: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        (self.inner)(req, sink)
    }

    fn end_session(&self) {
        self.ends.fetch_add(1, Ordering::SeqCst);
    }
}

struct TestOpener {
    calls: Arc<Mutex<Vec<(String, Duration)>>>,
    fail: bool,
}

impl Opener for TestOpener {
    fn open(&self, app: &str, timeout: Duration) -> Result<(), String> {
        self.calls
            .lock()
            .unwrap()
            .push((app.to_owned(), timeout));
        if self.fail {
            Err("app window did not appear".to_owned())
        } else {
            Ok(())
        }
    }
}

struct TestDaemon {
    catalog: Arc<lupa_mind::DaemonCatalog>,
    calls: Arc<Mutex<Vec<(String, String)>>>,
}

impl DaemonBridge for TestDaemon {
    fn catalog(&self) -> Arc<lupa_mind::DaemonCatalog> {
        self.catalog.clone()
    }

    fn execute(&self, name: &str, args: &str) -> Result<(), String> {
        self.calls
            .lock()
            .unwrap()
            .push((name.to_owned(), args.to_owned()));
        Ok(())
    }
}

fn test_daemon_arg(name: &str, kind: lupa_mind::daemon::ArgKind) -> lupa_mind::daemon::Arg {
    lupa_mind::daemon::Arg {
        name: name.to_owned(),
        schema: String::new(),
        kind,
        optional: false,
        values: Vec::new(),
        safe_values: Vec::new(),
        confirm_values: Vec::new(),
        min: None,
        max: None,
    }
}

fn test_daemon_catalog() -> Arc<lupa_mind::DaemonCatalog> {
    use lupa_mind::daemon::{ArgKind, Command, Safety};
    let mut id = test_daemon_arg("id", ArgKind::Integer);
    id.optional = true;
    id.schema = "integer?".to_owned();
    let mut level = test_daemon_arg("level", ArgKind::Number);
    level.min = Some(0.0);
    level.max = Some(1.0);
    Arc::new(lupa_mind::DaemonCatalog {
        commands: vec![
            Command {
                name: "audio.volume".to_owned(),
                summary: "Set a node volume".to_owned(),
                args: vec![id, level],
                safety: Safety::Safe,
            },
            Command {
                name: "disk.delete".to_owned(),
                summary: "Delete a path permanently".to_owned(),
                args: vec![test_daemon_arg("path", ArgKind::String)],
                safety: Safety::Confirm,
            },
        ],
    })
}

fn observation(window: u64, screen_text: &str, items: &[(&str, Rect)]) -> Observation {
    let kinds: Vec<(&str, Rect, ElementKind)> = items
        .iter()
        .map(|(text, rect)| (*text, *rect, ElementKind::Button))
        .collect();
    observation_kinds(window, screen_text, &kinds)
}

fn observation_kinds(
    window: u64,
    screen_text: &str,
    items: &[(&str, Rect, ElementKind)],
) -> Observation {
    let mut index = ElementIndex::new();
    let tile = Rect::new(0, 0, 4000, 4000);
    let detections: Vec<Detection<'_>> = items
        .iter()
        .map(|(text, rect, kind)| Detection {
            rect: *rect,
            kind: *kind,
            score: 0.9,
            text: Some(*text),
            icon_label: None,
        })
        .collect();
    index.update(window, &[tile], &detections);
    observe(&index, window, screen_text)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

#[test]
fn plan_splits_via_backend_and_falls_back() {
    let _serial = test_lock();
    let backend = FnBackend(|req: &Request, sink: &mut dyn FnMut(Token)| {
        if req.system == PLAN_SYSTEM_PROMPT {
            reply("worker 11 open mail\nworker 22 search docs\n", sink);
            Ok(usage())
        } else {
            Err(MindError::Backend("unexpected worker call".to_owned()))
        }
    });
    let plan = plan_request(&backend, "open mail and search docs", &[11, 22], 8, None);
    assert_eq!(
        plan,
        Plan {
            workers: vec![
                WorkerPlan {
                    request: "open mail".to_owned(),
                    window: 11,
                },
                WorkerPlan {
                    request: "search docs".to_owned(),
                    window: 22,
                },
            ]
        }
    );

    let failing = FnBackend(|_: &Request, _: &mut dyn FnMut(Token)| {
        Err(MindError::Backend("down".to_owned()))
    });
    assert_eq!(
        plan_request(&failing, "do the thing", &[7], 8, None),
        Plan {
            workers: vec![WorkerPlan {
                request: "do the thing".to_owned(),
                window: 7,
            }]
        }
    );

    let garbage = FnBackend(|_: &Request, sink: &mut dyn FnMut(Token)| {
        reply("not a plan\nstill not", sink);
        Ok(usage())
    });
    assert_eq!(
        plan_request(&garbage, "single", &[9, 10], 8, None),
        Plan {
            workers: vec![WorkerPlan {
                request: "single".to_owned(),
                window: 9,
            }]
        }
    );
}

#[test]
fn plan_windows_include_titles_and_reject_unknown_window_ids() {
    let _serial = test_lock();
    let captured = Arc::new(Mutex::new(String::new()));
    let sink_text = captured.clone();
    let backend = FnBackend(move |req: &Request, sink: &mut dyn FnMut(Token)| {
        if req.system == PLAN_SYSTEM_PROMPT {
            let content = req
                .messages
                .iter()
                .map(|message| message.content.clone())
                .collect::<Vec<_>>()
                .join("\n");
            *sink_text.lock().unwrap() = content;
            reply("worker 999 do it\n", sink);
            Ok(usage())
        } else {
            Err(MindError::Backend("unexpected".to_owned()))
        }
    });
    let windows = vec![WindowSummary {
        id: 77,
        title: "Balloons".to_owned(),
        app: "lupa-bench-balloons".to_owned(),
    }];
    let plan = plan_request_windows(&backend, "play for 60 seconds", &windows, 4, None);
    assert_eq!(
        plan,
        Plan {
            workers: vec![WorkerPlan {
                request: "do it".to_owned(),
                window: 77,
            }]
        }
    );
    let prompt = captured.lock().unwrap();
    assert!(prompt.contains("77 title=\"Balloons\" app=\"lupa-bench-balloons\""), "{prompt}");
}

#[test]
fn plan_request_places_memory_context_in_defined_spot() {
    let _serial = test_lock();
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let captured = prompts.clone();
    let backend = FnBackend(move |req: &Request, sink: &mut dyn FnMut(Token)| {
        if req.system == PLAN_SYSTEM_PROMPT {
            let content = req
                .messages
                .iter()
                .map(|message| message.content.clone())
                .collect::<Vec<_>>()
                .join("\n");
            captured.lock().unwrap().push(content);
            reply("worker 1 do it\n", sink);
            Ok(usage())
        } else {
            Err(MindError::Backend("unexpected".to_owned()))
        }
    });
    let planned = plan_request(&backend, "open mail", &[1], 4, Some("remembered block"));
    assert_eq!(
        planned,
        Plan {
            workers: vec![WorkerPlan {
                request: "do it".to_owned(),
                window: 1,
            }]
        }
    );
    let plain = plan_request(&backend, "open mail", &[1], 4, None);
    assert_eq!(plain.workers.len(), 1);
    let prompts = prompts.lock().unwrap();
    assert!(
        prompts[0].contains(&format!(
            "User request: open mail\n\n{MEMORY_CONTEXT_MARKER}\nremembered block"
        )),
        "{}",
        prompts[0]
    );
    assert!(!prompts[1].contains(MEMORY_CONTEXT_MARKER));
    assert!(prompts[1].contains("User request: open mail"));
}

#[test]
fn worker_open_action_uses_opener_and_times_out() {
    let _serial = test_lock();
    for (fail, expected, expected_steps) in [
        (false, WorkerStatus::Done, 1),
        (true, WorkerStatus::Error, 0),
    ] {
        let backend = Arc::new(QueuedBackend::new(&["open \"text editor\""]));
        let (states, _, _rx) = state_log();
        let (sink, _) = input_log();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let config = Config {
            motion: lupa_hands::motion::Preset::Instant,
            open_timeout_ms: 1234,
            opener: Some(Arc::new(TestOpener {
                calls: calls.clone(),
                fail,
            })),
            ..Config::default()
        };
        let orch = test_orchestrator(backend, sink, states, config);
        orch.start_plan(Plan {
            workers: vec![WorkerPlan {
                request: "open the text editor".to_owned(),
                window: 10,
            }],
        });
        orch.observe(observation(10, "desktop", &[]));
        let report = orch.join().pop().unwrap();
        assert_eq!(report.status, expected);
        assert_eq!(report.steps, expected_steps);
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            &[("text editor".to_owned(), Duration::from_millis(1234))]
        );
    }
    assert!(PLAN_SYSTEM_PROMPT.contains("open \"app\""));
}

#[test]
fn worker_daemon_command_runs_and_confirms_risky_entries() {
    let _serial = test_lock();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let backend = Arc::new(QueuedBackend::new(&[
        r#"daemon audio.volume {"id":1,"level":0.3}"#,
    ]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        daemon: Some(Arc::new(TestDaemon {
            catalog: test_daemon_catalog(),
            calls: calls.clone(),
        })),
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config.clone());
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "set volume to 30%".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(10, "desktop", &[]));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        &[("audio.volume".to_owned(), r#"{"id":1,"level":0.3}"#.to_owned())]
    );
    assert!(ops.lock().unwrap().is_empty());
    assert_eq!(orch.join()[0].status, WorkerStatus::Done);

    let calls = Arc::new(Mutex::new(Vec::new()));
    let backend = Arc::new(QueuedBackend::new(&[
        r#"daemon disk.delete {"path":"/tmp/x"}"#,
    ]));
    let (states, _, rx) = state_log();
    let (sink, _) = input_log();
    let config = Config {
        daemon: Some(Arc::new(TestDaemon {
            catalog: test_daemon_catalog(),
            calls: calls.clone(),
        })),
        ..config
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.set_autonomous(true);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "delete /tmp/x".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(10, "desktop", &[]));
    let pending = wait_state(&rx, |state| state.confirm.is_some());
    assert_eq!(pending.agents[0].status, "awaiting_confirm");
    let confirm_id = pending.confirm.as_ref().unwrap().id.clone();
    assert!(calls.lock().unwrap().is_empty());
    assert!(orch.confirm(&confirm_id, true));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        &[("disk.delete".to_owned(), r#"{"path":"/tmp/x"}"#.to_owned())]
    );
    assert_eq!(orch.join()[0].status, WorkerStatus::Done);
}

#[test]
fn worker_daemon_command_runs_without_a_window_observation() {
    let _serial = test_lock();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let backend = Arc::new(QueuedBackend::new(&[
        r#"daemon audio.volume {"id":1,"level":0.3}"#,
    ]));
    let (states, _, _rx) = state_log();
    let (sink, _) = input_log();
    let config = Config {
        daemon: Some(Arc::new(TestDaemon {
            catalog: test_daemon_catalog(),
            calls: calls.clone(),
        })),
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "set volume to 30%".to_owned(),
            window: 0,
        }],
    });
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::Done);
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        &[("audio.volume".to_owned(), r#"{"id":1,"level":0.3}"#.to_owned())]
    );
}

struct RejectingDaemon {
    catalog: Arc<lupa_mind::DaemonCatalog>,
    calls: Arc<Mutex<Vec<(String, String)>>>,
}

impl DaemonBridge for RejectingDaemon {
    fn catalog(&self) -> Arc<lupa_mind::DaemonCatalog> {
        self.catalog.clone()
    }

    fn execute(&self, name: &str, args: &str) -> Result<(), String> {
        self.calls
            .lock()
            .unwrap()
            .push((name.to_owned(), args.to_owned()));
        if args.contains("\"id\":99") {
            return Err("UnknownNode".to_owned());
        }
        Ok(())
    }
}

#[test]
fn worker_replans_after_daemon_command_failure() {
    let _serial = test_lock();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let backend = Arc::new(QueuedBackend::new(&[
        r#"daemon audio.volume {"id":99,"level":0.3}"#,
        r#"daemon audio.volume {"level":0.3}"#,
    ]));
    let (states, _, _rx) = state_log();
    let (sink, _) = input_log();
    let config = Config {
        daemon: Some(Arc::new(RejectingDaemon {
            catalog: test_daemon_catalog(),
            calls: calls.clone(),
        })),
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "set volume to 30%".to_owned(),
            window: 0,
        }],
    });
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::Done);
    assert_eq!(report.steps, 2);
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        &[
            ("audio.volume".to_owned(), r#"{"id":99,"level":0.3}"#.to_owned()),
            ("audio.volume".to_owned(), r#"{"level":0.3}"#.to_owned()),
        ]
    );
}

#[test]
fn worker_rejects_unknown_daemon_command() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&[r#"daemon missing.command {}"#]));
    let (states, _, rx) = state_log();
    let (sink, _) = input_log();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let config = Config {
        daemon: Some(Arc::new(TestDaemon {
            catalog: test_daemon_catalog(),
            calls: calls.clone(),
        })),
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "do it".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(10, "desktop", &[]));
    let state = wait_state(&rx, |state| state.agents[0].status.starts_with("error"));
    assert!(state.agents[0].status.contains("unknown daemon command"), "{}", state.agents[0].status);
    assert!(calls.lock().unwrap().is_empty());
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::Error);
}

#[test]
fn task_finished_hook_reports_request_and_outcome_with_trail() {
    let _serial = test_lock();
    let steps = Arc::new(Mutex::new(VecDeque::from([
        "say \"saved the file\"".to_owned(),
        "done".to_owned(),
    ])));
    let backend = FnBackend(move |req: &Request, sink: &mut dyn FnMut(Token)| {
        if req.system == PLAN_SYSTEM_PROMPT {
            reply("worker 10 save the file\n", sink);
        } else {
            let step = steps
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| MindError::Backend("empty".to_owned()))?;
            sink(Token(step));
        }
        Ok(usage())
    });
    let (states, _, rx) = state_log();
    let (sink, _ops) = input_log();
    let finished = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let record = finished.clone();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        task_finished: Some(Arc::new(move |request: &str, outcome: &str| {
            record
                .lock()
                .unwrap()
                .push((request.to_owned(), outcome.to_owned()));
        })),
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    let ids = orch.submit_with_memory("save the file", &[10], Some("context"));
    assert_eq!(ids, vec![AgentId(1)]);
    orch.observe(observation(10, "Editor", &[]));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "acting"
    });
    orch.observe(observation(10, "Editor saved", &[]));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    let reports = orch.join();
    assert_eq!(reports[0].status, WorkerStatus::Done);
    let finished = finished.lock().unwrap();
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].0, "save the file");
    assert!(finished[0].1.contains("saved the file"), "{}", finished[0].1);
    assert!(finished[0].1.contains("said \"saved the file\""), "{}", finished[0].1);
}

#[test]
fn task_finished_hook_not_called_on_error() {
    let _serial = test_lock();
    let backend = FnBackend(|req: &Request, sink: &mut dyn FnMut(Token)| {
        if req.system == PLAN_SYSTEM_PROMPT {
            reply("worker 10 fail\n", sink);
            Ok(usage())
        } else {
            Err(MindError::Backend("boom".to_owned()))
        }
    });
    let (states, _, rx) = state_log();
    let (sink, _ops) = input_log();
    let finished = Arc::new(AtomicUsize::new(0));
    let record = finished.clone();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        task_finished: Some(Arc::new(move |_: &str, _: &str| {
            record.fetch_add(1, Ordering::SeqCst);
        })),
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    let _ = orch.submit_with_memory("fail the task", &[10], None);
    orch.observe(observation(10, "Editor", &[]));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status.starts_with("error")
    });
    let _ = orch.join();
    assert_eq!(finished.load(Ordering::SeqCst), 0);
}

#[test]
fn submit_plans_and_starts_worker_thread() {
    let _serial = test_lock();
    let backend = FnBackend(|req: &Request, sink: &mut dyn FnMut(Token)| {
        if req.system == PLAN_SYSTEM_PROMPT {
            reply("worker 10 click Save\n", sink);
        } else {
            reply("done", sink);
        }
        Ok(usage())
    });
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    let ids = orch.submit("click Save", &[10]);
    assert_eq!(ids, vec![AgentId(1)]);
    let state = orch.state();
    assert_eq!(state.agents.len(), 1);
    assert_eq!(state.agents[0].window, 10);
    assert_eq!(state.agents[0].color, 0);
    assert_eq!(state.agents[0].name, "agent 1");
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(10, 10, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    let reports = orch.join();
    assert_eq!(reports[0].status, WorkerStatus::Done);
    assert!(ops.lock().unwrap().is_empty());
}

#[test]
fn reflex_has_no_benchmark_vocabulary() {
    for name in ["aim", "balloons", "typing", "2048"] {
        assert!(!include_str!("reflex.rs").contains(name));
        assert!(!lupa_mind::system_prompt().contains(name));
    }
}

#[test]
fn reflex_matches_changes_stops_and_rejects_risk() {
    use crate::reflex::{Decision, Reflex};
    let rect = Rect::new(10, 10, 30, 30);
    let rule = Action::parse(r#"watch click "Next""#).unwrap();
    let mut reflex = Reflex::default();
    let view = |name| observation(1, "", &[(name, rect)]);
    assert_eq!(reflex.next(&rule, &view("Next 1"), "", 0, None, 0, 0), Decision::Done);
    assert!(matches!(reflex.next(&rule, &view("Nextdoor"), "", 1, None, 0, 0), Decision::Replan(_)));
    assert_eq!(reflex.next(&rule, &view("NEXT 1"), "", 1, None, 0, 0), Decision::Act(Action::Click { element: 1 }));
    assert_eq!(reflex.next(&rule, &view("NEXT 1"), "", 1, None, 0, 0), Decision::Wait);
    assert!(matches!(reflex.next(&rule, &view("Next delete"), "delete", 1, None, 0, 0), Decision::Replan(_)));
    let copy = Action::parse(r#"watch type #1 "Caption""#).unwrap();
    let source = |label| observation_kinds(1, "", &[
        ("Editor", rect, ElementKind::Field),
        (label, Rect::new(20, 60, 90, 20), ElementKind::Text),
    ]);
    let ok = source("Caption Hello");
    let mut copy_reflex = Reflex::default();
    assert_eq!(copy_reflex.next(&copy, &ok, "", 1, Some(&ok), 0, 0),
        Decision::Act(Action::Type { element: 1, text: "Hello".to_owned() }));
    let bad = source("Caption sudo");
    assert!(matches!(copy_reflex.next(&copy, &bad, "sudo", 1, Some(&ok), 100, 1), Decision::Replan(_)));
}

#[test]
fn reflex_returns_to_planner_when_click_changes_nothing() {
    use crate::reflex::{Decision, Reflex};
    let rule = Action::parse(r#"watch click "Next""#).unwrap();
    let view = || observation(1, "", &[("Next 1", Rect::new(10, 10, 30, 30))]);
    let mut reflex = Reflex::default();
    assert_eq!(reflex.next(&rule, &view(), "", 1, None, 0, 0),
        Decision::Act(Action::Click { element: 1 }));
    assert_eq!(reflex.next(&rule, &view(), "", 1, None, 100, 1), Decision::Wait);
    assert!(matches!(
        reflex.next(&rule, &view(), "", 1, None, 3_100_000_000, 2),
        Decision::Replan("no visible change after click")
    ));
}

#[test]
fn reflex_requires_typed_text_growth_or_source_advance() {
    use crate::reflex::{Decision, Reflex};
    let copy = Action::parse(r#"watch type #1 "Caption""#).unwrap();
    let view = |field: &str, source: &str| {
        observation_kinds(1, "", &[
            (field, Rect::new(10, 90, 300, 40), ElementKind::Field),
            (source, Rect::new(10, 10, 200, 25), ElementKind::Text),
        ])
    };
    let mut reflex = Reflex::default();
    let first = view("Editor", "Caption Hello");
    assert_eq!(
        reflex.next(&copy, &first, "", 1, Some(&first), 100, 0),
        Decision::Act(Action::Type { element: 1, text: "Hello".to_owned() })
    );
    let mut animated = first.clone();
    animated.scene.screen_text = "busy".to_owned();
    animated.changed.push(Rect::new(0, 0, 10, 10));
    assert_eq!(reflex.next(&copy, &animated, "", 1, Some(&first), 200, 1), Decision::Wait);
    let mut partial = view("Caption Hel", "Caption Hello");
    partial.changed.push(Rect::new(0, 0, 10, 10));
    assert_eq!(reflex.next(&copy, &partial, "", 1, Some(&first), 300, 2), Decision::Wait);
    assert!(matches!(
        reflex.next(&copy, &animated, "", 1, Some(&first), 3_100_000_000, 3),
        Decision::Replan("text did not grow")
    ));

    let mut advanced = Reflex::default();
    assert_eq!(
        advanced.next(&copy, &first, "", 1, Some(&first), 100, 0),
        Decision::Act(Action::Type { element: 1, text: "Hello".to_owned() })
    );
    let next_source = view("Editor", "Caption World");
    assert_eq!(
        advanced.next(&copy, &next_source, "", 1, Some(&first), 200, 1),
        Decision::Act(Action::Type { element: 1, text: "World".to_owned() })
    );

    let mut grew = Reflex::default();
    assert_eq!(
        grew.next(&copy, &first, "", 1, Some(&first), 100, 0),
        Decision::Act(Action::Type { element: 1, text: "Hello".to_owned() })
    );
    let grown = view("EditorHello", "Caption Hello");
    assert_eq!(grew.next(&copy, &grown, "", 1, Some(&first), 200, 1), Decision::Wait);
    assert_eq!(grew.next(&copy, &grown, "", 1, Some(&first), 400, 2), Decision::Wait);
    assert_eq!(
        grew.next(&copy, &first, "", 1, Some(&first), 800_000_000, 3),
        Decision::Act(Action::Type { element: 1, text: "Hello".to_owned() })
    );

    let mut pixels = observation_kinds(1, "", &[
        ("", Rect::new(10, 90, 300, 40), ElementKind::Button),
        ("Long source sentence", Rect::new(10, 10, 200, 25), ElementKind::Checkbox),
    ]);
    pixels.changed.push(Rect::new(0, 0, 500, 500));
    let mut pixels_reflex = Reflex::default();
    let copy2 = Action::parse(r#"watch type #1 """#).unwrap();
    assert_eq!(pixels_reflex.next(&copy2, &pixels, "", 1, Some(&pixels), 100, 0), Decision::Wait);
    assert_eq!(
        pixels_reflex.next(&copy2, &pixels, "", 1, Some(&pixels), 150, 1),
        Decision::Act(Action::Type { element: 1, text: "Long source sentence".to_owned() })
    );
    assert_eq!(pixels_reflex.next(&copy2, &pixels, "", 1, Some(&pixels), 200, 2), Decision::Wait);
    assert_eq!(pixels_reflex.next(&copy2, &pixels, "", 1, Some(&pixels), 3_000_000_000, 3), Decision::Wait);
    assert!(matches!(
        pixels_reflex.next(&copy2, &pixels, "", 1, Some(&pixels), 3_100_000_000, 4),
        Decision::Replan("text did not grow")
    ));
}

#[test]
fn reflex_watch_fixture_two_matching_buttons_stops() {
    use crate::reflex::{Decision, Reflex};
    let rule = Action::parse(r#"watch click "Next""#).unwrap();
    let obs = observation(1, "", &[
        ("Next 1", Rect::new(10, 10, 30, 30)),
        ("Next 2", Rect::new(80, 10, 30, 30)),
    ]);
    assert_eq!(
        Reflex::default().next(&rule, &obs, "", 1, Some(&obs), 0, 0),
        Decision::Replan("ambiguous target")
    );
    let copy = Action::parse(r#"watch type #1 """#).unwrap();
    let field = observation_kinds(1, "", &[
        ("Editor", Rect::new(10, 90, 300, 40), ElementKind::Field),
        ("First source", Rect::new(10, 10, 200, 25), ElementKind::Text),
        ("Second source", Rect::new(10, 40, 200, 25), ElementKind::Text),
    ]);
    assert_eq!(
        Reflex::default().next(&copy, &field, "", 1, Some(&field), 0, 0),
        Decision::Replan("ambiguous source")
    );
}

#[test]
fn reflex_watch_fixture_replacement_field_stops() {
    use crate::reflex::{Decision, Reflex};
    let copy = Action::parse(r#"watch type #9 """#).unwrap();
    let anchor = observation_kinds(1, "", &[
        ("Status one", Rect::new(10, 10, 200, 25), ElementKind::Text),
        ("Editor", Rect::new(10, 90, 300, 40), ElementKind::Field),
    ]);
    assert_eq!(
        Reflex::default().next(&copy, &anchor, "", 1, Some(&anchor), 0, 0),
        Decision::Act(Action::Type { element: 2, text: "Status one".to_owned() })
    );
    let copy = Action::parse(r#"watch type #1 "Caption""#).unwrap();
    let first = observation_kinds(1, "", &[
        ("Editor", Rect::new(10, 90, 300, 40), ElementKind::Field),
        ("Caption Hello", Rect::new(10, 10, 200, 25), ElementKind::Text),
    ]);
    let mut reflex = Reflex::default();
    assert_eq!(
        reflex.next(&copy, &first, "", 1, Some(&first), 0, 0),
        Decision::Act(Action::Type { element: 1, text: "Hello".to_owned() })
    );
    let gone = observation_kinds(1, "", &[
        ("Caption World", Rect::new(10, 10, 200, 25), ElementKind::Text),
    ]);
    assert_eq!(
        reflex.next(&copy, &gone, "", 1, Some(&first), 100, 1),
        Decision::Replan("field disappeared")
    );
    let replaced = observation_kinds(1, "", &[
        ("Other", Rect::new(400, 400, 300, 40), ElementKind::Field),
        ("Caption World", Rect::new(10, 10, 200, 25), ElementKind::Text),
    ]);
    assert!(matches!(
        reflex.next(&copy, &replaced, "", 1, Some(&first), 200, 2),
        Decision::Replan(_)
    ));
}

#[test]
fn reflex_watch_fixture_pixel_replacement_does_not_switch_field() {
    use crate::reflex::{Decision, Reflex};
    let copy = Action::parse(r#"watch type #1 "Caption""#).unwrap();
    let mut first = observation_kinds(1, "", &[
        ("Editor", Rect::new(10, 90, 300, 40), ElementKind::Field),
        ("Other", Rect::new(400, 90, 150, 40), ElementKind::Field),
        ("Caption Hello", Rect::new(10, 10, 200, 25), ElementKind::Checkbox),
    ]);
    first.changed.push(Rect::new(0, 0, 500, 500));
    let mut reflex = Reflex::default();
    assert_eq!(reflex.next(&copy, &first, "", 1, Some(&first), 100, 0), Decision::Wait);
    assert_eq!(
        reflex.next(&copy, &first, "", 1, Some(&first), 150, 1),
        Decision::Act(Action::Type { element: 1, text: "Hello".to_owned() })
    );
    let mut replaced = observation_kinds(1, "", &[
        ("Other", Rect::new(400, 90, 150, 40), ElementKind::Field),
        ("Replacement", Rect::new(200, 90, 150, 40), ElementKind::Field),
        ("Caption World", Rect::new(10, 10, 200, 25), ElementKind::Checkbox),
    ]);
    replaced.changed.push(Rect::new(0, 0, 500, 500));
    assert_eq!(
        reflex.next(&copy, &replaced, "", 1, Some(&first), 200, 2),
        Decision::Replan("field disappeared")
    );
}

#[test]
fn reflex_watch_fixture_source_region_change_stops() {
    use crate::reflex::{Decision, Reflex};
    let copy = Action::parse(r#"watch type #1 "Caption""#).unwrap();
    let first = observation_kinds(1, "", &[
        ("Editor", Rect::new(10, 90, 300, 40), ElementKind::Field),
        ("Caption Hello", Rect::new(10, 10, 200, 25), ElementKind::Text),
        ("Status", Rect::new(300, 300, 100, 25), ElementKind::Text),
    ]);
    let mut reflex = Reflex::default();
    assert_eq!(
        reflex.next(&copy, &first, "", 1, Some(&first), 0, 0),
        Decision::Act(Action::Type { element: 1, text: "Hello".to_owned() })
    );
    let moved = observation_kinds(1, "", &[
        ("Editor", Rect::new(10, 90, 300, 40), ElementKind::Field),
        ("Status", Rect::new(10, 10, 200, 25), ElementKind::Text),
        ("Caption World", Rect::new(300, 300, 200, 25), ElementKind::Text),
    ]);
    assert_eq!(
        reflex.next(&copy, &moved, "", 1, Some(&first), 100, 1),
        Decision::Replan("source changed")
    );
}

#[test]
fn reflex_watch_fixture_popup_dialog_mid_watch_stops() {
    use crate::reflex::{Decision, Reflex};
    let rule = Action::parse(r#"watch click "Next""#).unwrap();
    let first = observation(1, "", &[("Next 1", Rect::new(10, 10, 30, 30))]);
    let mut reflex = Reflex::default();
    assert_eq!(
        reflex.next(&rule, &first, "", 1, Some(&first), 0, 0),
        Decision::Act(Action::Click { element: 1 })
    );
    let mut popup = first.clone();
    popup.window_title = "Dialog".to_owned();
    assert_eq!(
        reflex.next(&rule, &popup, "", 1, Some(&first), 100, 1),
        Decision::Replan("window changed")
    );
    let mut role_change = first.clone();
    role_change.elements.push(ElementInfo {
        id: ElementId(9),
        rect: Rect::new(200, 200, 80, 30),
        kind: ElementKind::Button,
        text: Some("OK".to_owned()),
        icon_label: None,
    });
    role_change.elements.push(ElementInfo {
        id: ElementId(10),
        rect: Rect::new(200, 150, 200, 25),
        kind: ElementKind::Text,
        text: Some("Dialog".to_owned()),
        icon_label: None,
    });
    let mut role_reflex = Reflex::default();
    assert_eq!(
        role_reflex.next(&rule, &first, "", 1, Some(&first), 0, 0),
        Decision::Act(Action::Click { element: 1 })
    );
    assert_eq!(
        role_reflex.next(&rule, &role_change, "", 1, Some(&first), 100, 1),
        Decision::Replan("role tree changed")
    );
}

#[test]
fn reflex_watch_fixture_unrelated_animation_and_click_progress() {
    use crate::reflex::{Decision, Progress, Reflex};
    let rule = Action::parse(r#"watch click "Next""#).unwrap();
    let first = observation(1, "", &[("Next 1", Rect::new(10, 10, 30, 30))]);
    let mut animated = first.clone();
    animated.scene.screen_text = "spinner".to_owned();
    animated.changed.push(Rect::new(0, 0, 5, 5));
    let mut reflex = Reflex::default();
    assert_eq!(
        reflex.next(&rule, &first, "", 1, Some(&first), 0, 0),
        Decision::Act(Action::Click { element: 1 })
    );
    assert_eq!(reflex.progress(&animated), Progress::Pending);
    assert_eq!(reflex.next(&rule, &animated, "", 1, Some(&first), 100, 1), Decision::Wait);
    let moved = observation(1, "", &[("Next 1", Rect::new(100, 10, 30, 30))]);
    assert_eq!(reflex.progress(&moved), Progress::Done);
    assert_eq!(
        reflex.next(&rule, &moved, "", 1, Some(&first), 200, 2),
        Decision::Act(Action::Click { element: 1 })
    );
    let gone = observation(1, "", &[("Done", Rect::new(10, 10, 30, 30))]);
    assert!(matches!(
        reflex.next(&rule, &gone, "", 1, Some(&first), 300, 3),
        Decision::Replan("no match")
    ));
}

#[test]
fn reflex_keeps_destination_across_element_reindex() {
    use crate::reflex::{Decision, Reflex};
    let copy = Action::parse(r#"watch type #9 """#).unwrap();
    let mut anchor = observation_kinds(1, "", &[
        ("Editor", Rect::new(10, 90, 300, 40), ElementKind::Field),
        ("Long source sentence", Rect::new(10, 10, 200, 25), ElementKind::Checkbox),
    ]);
    anchor.elements.iter_mut().find(|e| e.rect.y == 90).unwrap().id = ElementId(9);
    let mut shifted = observation_kinds(1, "", &[
        ("Editor", Rect::new(12, 91, 300, 40), ElementKind::Field),
        ("Long source sentence", Rect::new(10, 10, 200, 25), ElementKind::Checkbox),
    ]);
    shifted.changed.push(Rect::new(0, 0, 500, 500));
    let mut reflex = Reflex::default();
    assert_eq!(reflex.next(&copy, &shifted, "", 1, Some(&anchor), 0, 0), Decision::Wait);
    assert_eq!(reflex.next(&copy, &shifted, "", 1, Some(&anchor), 50, 1),
        Decision::Act(Action::Type { element: 1, text: "Long source sentence".to_owned() }));
    let prefixed = Action::parse(r#"watch type #9 "Long""#).unwrap();
    let mut ambiguous = shifted.clone();
    ambiguous.elements.push(ambient_label("Long other"));
    let mut ambiguous_anchor = ambiguous.clone();
    ambiguous_anchor.elements.iter_mut().find(|e| e.kind == ElementKind::Field).unwrap().id = ElementId(9);
    assert!(matches!(Reflex::default().next(&prefixed, &ambiguous, "", 1, Some(&ambiguous_anchor), 0, 0),
        Decision::Replan("ambiguous source")));
}

fn ambient_label(text: &str) -> ElementInfo {
    ElementInfo {
        id: ElementId(88),
        rect: Rect::new(20, 200, 80, 20),
        kind: ElementKind::Text,
        text: Some(text.to_owned()),
        icon_label: None,
    }
}

#[test]
fn watch_returns_to_planner_on_surprise() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&[r#"watch click "Next""#, "done"]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let orch = test_orchestrator(backend, sink, states, Config::default());
    orch.start_plan(Plan {
        workers: vec![WorkerPlan { request: "advance for 5 seconds".to_owned(), window: 10 }],
    });
    orch.observe(observation(10, "", &[("Next", Rect::new(10, 10, 20, 20))]));
    wait_state(&rx, |state| state.agents[0].action == AgentAction::Wait && state.agents[0].cursor.visible);
    orch.observe(observation(10, "", &[("Delete", Rect::new(10, 10, 20, 20))]));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    assert_eq!(orch.join()[0].tokens.input_tokens, 2);
    assert_eq!(ops.lock().unwrap().iter().filter(|op| op.kind == op::BUTTON_DOWN).count(), 1);
}

#[test]
fn worker_act_verify_and_state_snapshot() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["click #1", "done"]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    let ids = orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "save the file".to_owned(),
            window: 10,
        }],
    });
    assert_eq!(ids, vec![AgentId(1)]);
    let obs = observation(10, "Save", &[("Save", Rect::new(10, 10, 20, 20))]);
    assert_eq!(obs.elements[0].id, ElementId(1));
    orch.observe(obs);
    let verifying = wait_state(&rx, |state| state.agents[0].status == "verifying");
    assert!(verifying.confirm.is_none());
    assert_eq!(verifying.agents[0].cursor.x, 20.0);
    assert_eq!(verifying.agents[0].cursor.y, 20.0);
    assert!(verifying.agents[0].cursor.visible);
    {
        let ops = ops.lock().unwrap();
        let kinds: Vec<u32> = ops.iter().map(|op| op.kind).collect();
        assert_eq!(
            kinds,
            vec![op::MOVE, op::BUTTON_DOWN, op::BUTTON_UP, op::WAIT]
        );
        assert_eq!(ops[0].x, 20.0);
        assert_eq!(ops[0].y, 20.0);
        assert_eq!(ops[0].agent, AgentId(1));
        assert_eq!(ops[0].window, 10);
    }
    orch.observe(observation(
        10,
        "Saved",
        &[("Saved", Rect::new(10, 10, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    let reports = orch.join();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].status, WorkerStatus::Done);
    assert_eq!(reports[0].steps, 1);
    assert_eq!(
        reports[0].tokens,
        Usage {
            input_tokens: 2,
            output_tokens: 2,
            cached_tokens: 0,
        }
    );
    let state = orch.state();
    assert_eq!(state.agents[0].status, "done");
    assert_eq!(state.agents[0].color, 0);
    assert_eq!(state.agents[0].window, 10);
    assert_eq!(state.agents[0].steps, 1);
    assert_eq!(
        state.agents[0].tokens,
        Usage {
            input_tokens: 2,
            output_tokens: 2,
            cached_tokens: 0,
        }
    );
    assert!(state.to_json().contains("\"agents\":[{\"id\":\"1\""));
    assert!(state.to_json().contains("\"steps\":1"));
    assert!(state.to_json().contains("\"tokens\":{\"input\":2,\"output\":2,\"cached\":0}"));
}

#[test]
fn worker_wait_text_verifies_condition() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["wait text \"Saved\"", "done"]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "wait for save".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Saving",
        &[("Saving", Rect::new(0, 0, 10, 10))],
    ));
    wait_state(&rx, |state| state.agents[0].status == "verifying");
    assert!(ops.lock().unwrap().is_empty());
    orch.observe(observation(
        10,
        "Saved",
        &[("Saved", Rect::new(0, 0, 10, 10))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    assert_eq!(orch.join()[0].status, WorkerStatus::Done);
    assert!(ops.lock().unwrap().is_empty());
}

#[test]
fn parallel_workers_use_round_robin_colors_and_own_threads() {
    let _serial = test_lock();
    let backend = FnBackend(|_: &Request, sink: &mut dyn FnMut(Token)| {
        reply("done", sink);
        Ok(usage())
    });
    let (states, _, _rx) = state_log();
    let (sink, _) = input_log();
    let config = Config::default();
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    let plan = Plan {
        workers: (0..7)
            .map(|index| WorkerPlan {
                request: format!("task {index}"),
                window: 100 + index,
            })
            .collect(),
    };
    let ids = orch.start_plan(plan);
    assert_eq!(ids.len(), 7);
    let state = orch.state();
    let colors: Vec<u8> = state.agents.iter().map(|agent| agent.color).collect();
    assert_eq!(colors, vec![0, 1, 2, 3, 4, 5, 0]);
    assert_eq!(state.agents[0].name, "agent 1");
    assert_eq!(state.agents[6].id, AgentId(7));
    for index in 0..7u64 {
        orch.observe(observation(100 + index, "ready", &[]));
    }
    let reports = orch.join();
    assert_eq!(reports.len(), 7);
    for report in &reports {
        assert_eq!(report.status, WorkerStatus::Done);
    }
    let final_state = orch.state();
    assert_eq!(final_state.agents.len(), 7);
    for (index, agent) in final_state.agents.iter().enumerate() {
        assert_eq!(agent.window, 100 + index as u64);
        assert_eq!(agent.color, colors[index]);
    }
}

#[test]
fn worker_budget_limits_tokens_and_steps() {
    let _serial = test_lock();
    let backend = FnBackend(|_: &Request, sink: &mut dyn FnMut(Token)| {
        reply("click #1", sink);
        Ok(Usage {
            input_tokens: 3,
            output_tokens: 3,
            cached_tokens: 0,
        })
    });
    let (states, _, _rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        budget: Budget {
            max_steps: 5,
            max_tokens: 5,
            max_wall_ms: 60_000,
        },
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "click".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::BudgetExceeded);
    assert_eq!(
        report.tokens,
        Usage {
            input_tokens: 3,
            output_tokens: 3,
            cached_tokens: 0,
        }
    );
    assert_eq!(report.steps, 0);
    assert!(ops.lock().unwrap().is_empty());

    let backend = Arc::new(QueuedBackend::new(&["click #1", "done"]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        budget: Budget {
            max_steps: 1,
            max_tokens: 1000,
            max_wall_ms: 60_000,
        },
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "click".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| state.agents[0].status == "verifying");
    orch.observe(observation(
        10,
        "Saved",
        &[("Saved", Rect::new(0, 0, 20, 20))],
    ));
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::BudgetExceeded);
    assert_eq!(report.steps, 1);
    assert!(!ops.lock().unwrap().is_empty());
}

#[test]
fn request_budget_scales_duration_and_caps_open_ended() {
    let base = Budget {
        max_steps: 16,
        max_tokens: 200_000,
        max_wall_ms: 1_000,
    };
    let short = Budget::for_request(base, "click Save");
    assert_eq!(short, base);
    let timed = Budget::for_request(base, "play for 60 seconds");
    assert_eq!(timed.max_wall_ms, 60_000);
    assert_eq!(timed.max_steps, 240);
    assert_eq!(timed.max_tokens, 1_200_000);
    let capped = Budget::for_request(base, "keep clicking for 99999999 seconds");
    assert_eq!(capped.max_wall_ms, crate::types::HARD_MAX_WALL_MS);
    assert_eq!(capped.max_steps, crate::types::HARD_MAX_STEPS);
    assert_eq!(capped.max_tokens, crate::types::HARD_MAX_TOKENS);
    for request in [
        "play 2048",
        "pop the balloons",
        "click the lit square in the grid",
        "type the sentence shown",
        "do it until done",
    ] {
        let budget = Budget::for_request(base, request);
        assert_eq!(budget.max_wall_ms, crate::types::HARD_MAX_WALL_MS, "{request}");
        assert_eq!(budget.max_steps, crate::types::HARD_MAX_STEPS, "{request}");
        assert_eq!(budget.max_tokens, crate::types::HARD_MAX_TOKENS, "{request}");
    }
}

#[test]
fn worker_logs_step_latency_and_cached_tokens() {
    let _serial = test_lock();
    let backend = FnBackend(|_: &Request, sink: &mut dyn FnMut(Token)| {
        reply("done", sink);
        Ok(Usage {
            input_tokens: 10,
            output_tokens: 2,
            cached_tokens: 7,
        })
    });
    let (states, _, _rx) = state_log();
    let (sink, _) = input_log();
    let lines = Arc::new(Mutex::new(Vec::new()));
    let log_lines = lines.clone();
    let config = Config {
        logger: Some(Arc::new(move |line: &str| {
            log_lines.lock().unwrap().push(line.to_owned());
        })),
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "click".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::Done);
    assert_eq!(
        report.tokens,
        Usage {
            input_tokens: 10,
            output_tokens: 2,
            cached_tokens: 7,
        }
    );
    let lines = lines.lock().unwrap();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("latency_ms="), "{}", lines[0]);
    assert!(
        lines[0].contains("input=10 output=2 cached=7"),
        "{}",
        lines[0]
    );
}

#[test]
fn end_session_runs_on_every_worker_exit_path() {
    let _serial = test_lock();
    let (states, _, _rx) = state_log();
    let (sink, _) = input_log();
    let ends = Arc::new(AtomicUsize::new(0));
    let backend = TrackBackend {
        inner: |_: &Request, sink: &mut dyn FnMut(Token)| {
            reply("done", sink);
            Ok(usage())
        },
        ends: ends.clone(),
    };
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "click".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(10, "Save", &[]));
    assert_eq!(orch.join()[0].status, WorkerStatus::Done);
    assert_eq!(ends.load(Ordering::SeqCst), 1);

    let (states, _, _rx) = state_log();
    let (sink, _) = input_log();
    let ends = Arc::new(AtomicUsize::new(0));
    let backend = TrackBackend {
        inner: |_: &Request, sink: &mut dyn FnMut(Token)| {
            reply("click #1", sink);
            Ok(Usage {
                input_tokens: 3,
                output_tokens: 3,
                cached_tokens: 0,
            })
        },
        ends: ends.clone(),
    };
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        budget: Budget {
            max_steps: 100,
            max_tokens: 5,
            max_wall_ms: 60_000,
        },
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "click".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    assert_eq!(orch.join()[0].status, WorkerStatus::BudgetExceeded);
    assert_eq!(ends.load(Ordering::SeqCst), 1);

    let (states, _, _rx) = state_log();
    let (sink, _) = input_log();
    let ends = Arc::new(AtomicUsize::new(0));
    let backend = TrackBackend {
        inner: |_: &Request, _: &mut dyn FnMut(Token)| Err(MindError::Backend("boom".to_owned())),
        ends: ends.clone(),
    };
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "click".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(10, "Save", &[]));
    assert_eq!(orch.join()[0].status, WorkerStatus::Error);
    assert_eq!(ends.load(Ordering::SeqCst), 1);

    let (states, _, _rx) = state_log();
    let (sink, _) = input_log();
    let ends = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let inner_started = started.clone();
    let inner_release = release.clone();
    let backend = TrackBackend {
        inner: move |_: &Request, sink: &mut dyn FnMut(Token)| {
            inner_started.wait();
            inner_release.wait();
            reply("done", sink);
            Ok(usage())
        },
        ends: ends.clone(),
    };
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "click".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(10, "Save", &[]));
    started.wait();
    orch.stop_all();
    release.wait();
    assert_eq!(orch.join()[0].status, WorkerStatus::Stopped);
    assert_eq!(ends.load(Ordering::SeqCst), 1);

    let ends = Arc::new(AtomicUsize::new(0));
    let backend = TrackBackend {
        inner: |_: &Request, _: &mut dyn FnMut(Token)| Err(MindError::Backend("no".to_owned())),
        ends: ends.clone(),
    };
    let plan = plan_request(&backend, "do it", &[10], 2, None);
    assert_eq!(plan.workers.len(), 1);
    assert_eq!(ends.load(Ordering::SeqCst), 1);
}

#[test]
fn fast_path_acts_and_cancels_inflight_llm_under_5ms() {
    let _serial = test_lock();
    let weak_slot: Arc<Mutex<Option<std::sync::Weak<Orchestrator>>>> = Arc::new(Mutex::new(None));
    let (result_tx, result_rx) = mpsc::channel();
    let backend = FnBackend({
        let weak_slot = weak_slot.clone();
        let result_tx = Mutex::new(result_tx);
        move |req: &Request, _: &mut dyn FnMut(Token)| {
            let orchestrator = weak_slot
                .lock()
                .unwrap()
                .as_ref()
                .and_then(std::sync::Weak::upgrade)
                .expect("orchestrator");
            let start = Instant::now();
            let hit = orchestrator.fast_path("click save");
            let elapsed = start.elapsed();
            let cancelled = req.cancel.is_cancelled();
            let _ = result_tx.lock().unwrap().send((hit, cancelled, elapsed));
            Err(MindError::Cancelled)
        }
    });
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = Arc::new(test_orchestrator(Arc::new(backend), sink, states, config));
    *weak_slot.lock().unwrap() = Some(Arc::downgrade(&orch));
    orch.register_fast_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "slow task".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "thinking"
    });
    let (hit, cancelled, elapsed) = result_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("fast path result");
    eprintln!("fast path cancel propagation {elapsed:?}");
    assert!(hit);
    assert!(cancelled);
    assert!(
        elapsed < Duration::from_millis(5),
        "cancel propagation took {elapsed:?}"
    );
    {
        let ops = ops.lock().unwrap();
        assert!(!ops.is_empty());
        assert!(ops.iter().any(|op| op.kind == op::BUTTON_DOWN));
        assert!(ops.iter().all(|op| op.window == 10));
        assert!(ops.iter().all(|op| op.agent == AgentId(1)));
    }
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::Cancelled);
}

#[test]
fn fast_path_without_worker_shows_agent_acting_then_idle() {
    let _serial = test_lock();
    let backend = FnBackend(|_: &Request, _: &mut dyn FnMut(Token)| {
        Err(MindError::Backend("no worker".to_owned()))
    });
    let (states, history, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.register_fast_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    assert!(orch.fast_path("click save"));
    let idle_state = wait_state(&rx, |state| {
        state
            .agents
            .iter()
            .any(|agent| agent.window == 10 && agent.status == "idle" && agent.cursor.visible)
    });
    let agent = idle_state
        .agents
        .iter()
        .find(|agent| agent.window == 10)
        .unwrap();
    assert_eq!(agent.id, AgentId(1));
    assert_eq!(agent.color, 0);
    assert_eq!(agent.name, "agent 1");
    assert_eq!(agent.cursor.x, 10.0);
    assert_eq!(agent.cursor.y, 10.0);
    assert!(history.lock().unwrap().iter().any(|state| {
        state.agents.iter().any(|seen| {
            seen.id == agent.id
                && seen.status == "acting"
                && seen.window == 10
                && seen.cursor.visible
        })
    }));
    let ops = ops.lock().unwrap();
    assert!(!ops.is_empty());
    assert!(ops.iter().all(|op| op.window == 10));
    assert!(ops.iter().all(|op| op.agent == agent.id));
    assert!(orch.join().is_empty());
}

#[test]
fn expired_confirms_are_pruned_and_newest_live_exposed() {
    let _serial = test_lock();
    let backend = FnBackend(|_: &Request, _: &mut dyn FnMut(Token)| {
        Err(MindError::Backend("no worker".to_owned()))
    });
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let clock = FakeClock::new(1_800_000_000_000_000_000);
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        confirm_timeout_ms: 100,
        clock: clock.clone(),
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.register_fast_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
    orch.observe(observation(
        10,
        "Send Delete",
        &[
            ("Send", Rect::new(0, 0, 20, 20)),
            ("Delete", Rect::new(0, 30, 20, 20)),
        ],
    ));
    assert!(orch.fast_path("click send"));
    let first = orch.state().confirm.expect("first confirm");
    assert_eq!(first.id, "c1");
    clock.advance_ms(110);
    assert!(orch.fast_path("click delete"));
    let newest = wait_state(&rx, |state| {
        state
            .confirm
            .as_ref()
            .is_some_and(|confirm| confirm.id == "c2")
    });
    assert_eq!(newest.confirm.unwrap().id, "c2");
    assert!(!orch.confirm("c1", true));
    assert!(orch.confirm("c2", false));
    assert!(orch.state().confirm.is_none());
    assert!(ops.lock().unwrap().is_empty());
}

#[test]
fn worker_error_reason_is_carried_in_state() {
    let _serial = test_lock();
    let backend = FnBackend(|_: &Request, _: &mut dyn FnMut(Token)| {
        Err(MindError::Backend("llm unavailable".to_owned()))
    });
    let (states, _, rx) = state_log();
    let (sink, _) = input_log();
    let orch = test_orchestrator(Arc::new(backend), sink, states, Config::default());
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "do it".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(10, "ready", &[]));
    let errored = wait_state(&rx, |state| {
        state
            .agents
            .iter()
            .any(|agent| agent.status.starts_with("error:"))
    });
    assert_eq!(errored.agents[0].status, "error: llm unavailable");
    assert_eq!(orch.join()[0].status, WorkerStatus::Error);

    let backend = Arc::new(QueuedBackend::new(&["click #9"]));
    let (states, _, rx) = state_log();
    let (sink, _) = input_log();
    let orch = test_orchestrator(
        backend,
        sink,
        states,
        Config {
            motion: lupa_hands::motion::Preset::Instant,
            ..Config::default()
        },
    );
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "click".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(10, "ready", &[]));
    let errored = wait_state(&rx, |state| {
        state
            .agents
            .iter()
            .any(|agent| agent.status.starts_with("error:"))
    });
    assert_eq!(errored.agents[0].status, "error: unknown element #9");
    assert_eq!(orch.join()[0].status, WorkerStatus::Error);
}

type EarlyFixture = (
    Orchestrator,
    Arc<Mutex<Vec<InputOp>>>,
    mpsc::Receiver<LupaState>,
    Arc<AtomicUsize>,
);

fn early_fixture() -> EarlyFixture {
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = FnBackend({
        let calls = calls.clone();
        move |_: &Request, _: &mut dyn FnMut(Token)| {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(MindError::Backend("llm must not be called".to_owned()))
        }
    });
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.register_fast_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
    orch.observe(observation(
        10,
        "Search Send Settings Delete Account",
        &[
            ("Search", Rect::new(0, 0, 20, 20)),
            ("Send", Rect::new(0, 40, 20, 20)),
            ("Settings", Rect::new(0, 80, 20, 20)),
            ("Delete Account", Rect::new(0, 120, 20, 20)),
        ],
    ));
    (orch, ops, rx, calls)
}

#[test]
fn fast_early_moves_cursor_then_clicks_on_completion() {
    let _serial = test_lock();
    let (orch, ops, _rx, calls) = early_fixture();
    assert!(orch.fast_path("click sear"));
    {
        let ops = ops.lock().unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].kind, op::MOVE);
        assert_eq!(ops[0].x, 10.0);
        assert_eq!(ops[0].y, 10.0);
    }
    let state = orch.state();
    let agent = state
        .agents
        .iter()
        .find(|agent| agent.window == 10)
        .unwrap();
    assert_eq!(agent.status, "idle");
    assert!(agent.cursor.visible);
    assert_eq!(agent.cursor.x, 10.0);
    assert_eq!(agent.cursor.y, 10.0);
    ops.lock().unwrap().clear();
    assert!(orch.fast_path("click search"));
    {
        let ops = ops.lock().unwrap();
        assert!(ops.iter().all(|op| op.kind != op::MOVE));
        assert_eq!(
            ops.iter().filter(|op| op.kind == op::BUTTON_DOWN).count(),
            1
        );
        assert_eq!(ops.iter().filter(|op| op.kind == op::BUTTON_UP).count(), 1);
        assert!(ops.iter().all(|op| op.window == 10));
        assert!(ops.iter().all(|op| op.agent == agent.id));
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(orch.join().is_empty());
}

#[test]
fn fast_early_retargets_before_press() {
    let _serial = test_lock();
    let (orch, ops, _rx, calls) = early_fixture();
    assert!(orch.fast_path("click sear"));
    ops.lock().unwrap().clear();
    assert!(orch.fast_path("click sett"));
    {
        let ops = ops.lock().unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].kind, op::MOVE);
        assert_eq!(ops[0].x, 10.0);
        assert_eq!(ops[0].y, 90.0);
        assert!(ops.iter().all(|op| op.kind != op::BUTTON_DOWN));
    }
    ops.lock().unwrap().clear();
    assert!(orch.fast_path("click settings"));
    {
        let ops = ops.lock().unwrap();
        assert!(ops.iter().all(|op| op.kind != op::MOVE));
        assert_eq!(
            ops.iter().filter(|op| op.kind == op::BUTTON_DOWN).count(),
            1
        );
    }
    let state = orch.state();
    let agent = state
        .agents
        .iter()
        .find(|agent| agent.window == 10)
        .unwrap();
    assert_eq!(agent.cursor.y, 90.0);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(orch.join().is_empty());
}

#[test]
fn fast_early_cancel_before_press_emits_no_click() {
    let _serial = test_lock();
    let (orch, ops, _rx, calls) = early_fixture();
    assert!(orch.fast_path("click sear"));
    ops.lock().unwrap().clear();
    assert!(!orch.fast_path("click"));
    assert!(!orch.fast_path_final("click", 10));
    assert!(ops.lock().unwrap().is_empty());
    assert!(
        orch.state()
            .agents
            .iter()
            .all(|agent| agent.status == "idle")
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(orch.join().is_empty());
}

#[test]
fn fast_early_risky_waits_for_full_word() {
    let _serial = test_lock();
    let (orch, ops, rx, calls) = early_fixture();
    assert!(!orch.fast_path("click delete"));
    assert!(ops.lock().unwrap().is_empty());
    assert!(orch.state().confirm.is_none());
    assert!(orch.fast_path("click delete account"));
    assert!(ops.lock().unwrap().is_empty());
    let pending = wait_state(&rx, |state| state.confirm.is_some());
    let confirm = pending.confirm.unwrap();
    assert!(confirm.action.contains("Delete Account"));
    assert!(orch.confirm(&confirm.id, true));
    assert!(
        ops.lock()
            .unwrap()
            .iter()
            .any(|op| op.kind == op::BUTTON_DOWN)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(orch.join().is_empty());
}

#[test]
fn fast_early_prefix_five_clicks_immediately_and_stands() {
    let _serial = test_lock();
    let (orch, ops, _rx, calls) = early_fixture();
    assert!(orch.fast_path("click searc"));
    let first_len = {
        let ops = ops.lock().unwrap();
        assert!(ops.iter().any(|op| op.kind == op::BUTTON_DOWN));
        assert_eq!(ops[0].kind, op::MOVE);
        assert_eq!(ops[0].x, 10.0);
        assert_eq!(ops[0].y, 10.0);
        ops.len()
    };
    assert!(orch.fast_path("click settings"));
    assert_eq!(ops.lock().unwrap().len(), first_len);
    let state = orch.state();
    let agent = state
        .agents
        .iter()
        .find(|agent| agent.window == 10)
        .unwrap();
    assert_eq!(agent.cursor.x, 10.0);
    assert_eq!(agent.cursor.y, 10.0);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(orch.join().is_empty());
}

#[test]
fn fast_early_final_commits_pending_press() {
    let _serial = test_lock();
    let (orch, ops, _rx, calls) = early_fixture();
    assert!(orch.fast_path("click sear"));
    ops.lock().unwrap().clear();
    assert!(orch.fast_path_final("click sear", 10));
    let ops = ops.lock().unwrap();
    assert!(ops.iter().all(|op| op.kind != op::MOVE));
    assert_eq!(
        ops.iter().filter(|op| op.kind == op::BUTTON_DOWN).count(),
        1
    );
    assert_eq!(ops.iter().filter(|op| op.kind == op::BUTTON_UP).count(), 1);
    drop(ops);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(orch.join().is_empty());
}

#[test]
fn fast_early_boundary_commits_pending_press() {
    let _serial = test_lock();
    let (orch, ops, _rx, calls) = early_fixture();
    assert!(orch.fast_path("click sett"));
    ops.lock().unwrap().clear();
    assert!(orch.fast_path_in("click sett ", 10));
    let ops = ops.lock().unwrap();
    assert!(ops.iter().all(|op| op.kind != op::MOVE));
    assert_eq!(
        ops.iter().filter(|op| op.kind == op::BUTTON_DOWN).count(),
        1
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(orch.join().is_empty());
}

#[test]
fn fast_type_tracks_last_field_and_uses_batch_text_plan() {
    let _serial = test_lock();
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = FnBackend({
        let calls = calls.clone();
        move |_: &Request, _: &mut dyn FnMut(Token)| {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(MindError::Backend("llm must not be called".to_owned()))
        }
    });
    let (states, history, _rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.register_fast_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
    orch.register_fast_command(CommandId(3), "type", ArgSpec::Text, FastCommand::TypeText);
    orch.observe(observation_kinds(
        10,
        "Name Save",
        &[
            ("Name", Rect::new(10, 10, 100, 20), ElementKind::Field),
            ("Save", Rect::new(10, 100, 80, 20), ElementKind::Button),
        ],
    ));
    assert!(orch.fast_path("click name"));
    ops.lock().unwrap().clear();
    assert!(orch.fast_path_in("write Hello, World!", 10));
    let state = orch.state();
    let agent = state
        .agents
        .iter()
        .find(|agent| agent.window == 10)
        .unwrap();
    assert_eq!(agent.status, "idle");
    assert!(agent.cursor.visible);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    {
        let ops = ops.lock().unwrap();
        assert_eq!(ops[0].kind, op::MOVE);
        assert_eq!(ops[0].x, 60.0);
        assert_eq!(ops[0].y, 20.0);
        assert!(ops.iter().any(|op| op.kind == op::BUTTON_DOWN));
        assert!(
            ops.iter()
                .any(|op| op.kind == op::KEY_DOWN || op.kind == op::TEXT)
        );
        assert!(ops.iter().all(|op| op.window == 10));
        assert!(ops.iter().all(|op| op.agent == agent.id));
    }
    assert!(history.lock().unwrap().iter().any(|state| {
        state.agents.iter().any(|seen| {
            seen.id == agent.id
                && seen.status == "acting"
                && seen.window == 10
                && seen.cursor.visible
        })
    }));

    ops.lock().unwrap().clear();
    let long = "a".repeat(70);
    assert!(orch.fast_path_in(&format!("type {long}"), 10));
    let ops = ops.lock().unwrap();
    assert!(
        ops.iter()
            .any(|op| op.kind == op::TEXT && op.flags & lupa_hands::FLAG_PASTE != 0)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(orch.join().is_empty());
}

#[test]
fn fast_type_without_field_shows_cursor_and_infers_window() {
    let _serial = test_lock();
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = FnBackend({
        let calls = calls.clone();
        move |_: &Request, _: &mut dyn FnMut(Token)| {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(MindError::Backend("llm must not be called".to_owned()))
        }
    });
    let (states, history, _rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.register_fast_command(CommandId(3), "type", ArgSpec::Text, FastCommand::TypeText);
    orch.observe(observation(10, "ready", &[]));
    assert!(orch.fast_path("type hi"));
    let state = orch.state();
    let agent = state
        .agents
        .iter()
        .find(|agent| agent.window == 10)
        .unwrap();
    assert_eq!(agent.status, "idle");
    assert!(agent.cursor.visible);
    assert!(history.lock().unwrap().iter().any(|state| {
        state.agents.iter().any(|seen| {
            seen.id == agent.id
                && seen.status == "acting"
                && seen.window == 10
                && seen.cursor.visible
        })
    }));
    let ops = ops.lock().unwrap();
    assert_eq!(ops[0].kind, op::MOVE);
    assert_eq!(ops[0].x, 0.0);
    assert_eq!(ops[0].y, 0.0);
    assert!(ops.iter().all(|op| op.kind != op::BUTTON_DOWN));
    assert!(
        ops.iter()
            .any(|op| op.kind == op::KEY_DOWN || op.kind == op::TEXT)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(orch.join().is_empty());
}

#[test]
fn fast_type_risky_text_requires_confirmation_without_llm_fallback() {
    let _serial = test_lock();
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = FnBackend({
        let calls = calls.clone();
        move |_: &Request, _: &mut dyn FnMut(Token)| {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(MindError::Backend("llm must not be called".to_owned()))
        }
    });
    let (states, history, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.register_fast_command(CommandId(3), "type", ArgSpec::Text, FastCommand::TypeText);
    orch.observe(observation(10, "ready", &[]));
    assert!(orch.fast_path_in("type send the report", 10));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(ops.lock().unwrap().is_empty());
    let pending = wait_state(&rx, |state| state.confirm.is_some());
    let confirm = pending.confirm.unwrap();
    assert!(confirm.action.contains("type"));
    assert!(confirm.action.contains("send the report"));
    assert!(orch.confirm(&confirm.id, true));
    assert!(!ops.lock().unwrap().is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(orch.state().confirm.is_none());
    let state = orch.state();
    let agent = state
        .agents
        .iter()
        .find(|agent| agent.window == 10)
        .unwrap();
    assert_eq!(agent.status, "idle");
    assert!(agent.cursor.visible);
    assert!(history.lock().unwrap().iter().any(|state| {
        state.agents.iter().any(|seen| {
            seen.id == agent.id
                && seen.status == "acting"
                && seen.window == 10
                && seen.cursor.visible
        })
    }));
    assert!(orch.join().is_empty());
}

fn blocking_type_cancelled(cancel: impl FnOnce(&Orchestrator)) {
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = FnBackend({
        let calls = calls.clone();
        move |_: &Request, _: &mut dyn FnMut(Token)| {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(MindError::Backend("llm must not be called".to_owned()))
        }
    });
    let (states, _, _rx) = state_log();
    let (key_tx, key_rx) = mpsc::channel();
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let ops = Arc::new(Mutex::new(Vec::new()));
    let input: Arc<dyn InputOpSink> = Arc::new(BlockingInput {
        ops: ops.clone(),
        key_tx: Mutex::new(key_tx),
        release: release.clone(),
        hooked: AtomicBool::new(false),
    });
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = Arc::new(test_orchestrator(Arc::new(backend), input, states, config));
    orch.register_fast_command(CommandId(3), "type", ArgSpec::Text, FastCommand::TypeText);
    orch.observe(observation(10, "ready", &[]));
    let fast_orch = orch.clone();
    let handle = std::thread::spawn(move || fast_orch.fast_path_in("type hello", 10));
    key_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    cancel(&orch);
    {
        let (lock, cv) = &*release;
        let mut guard = lock.lock().unwrap();
        *guard = true;
        cv.notify_all();
    }
    assert!(handle.join().unwrap());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let ops = ops.lock().unwrap();
    if let Some(key_down) = ops.iter().position(|op| op.kind == op::KEY_DOWN) {
        let key_up = ops.iter().position(|op| op.kind == op::KEY_UP).unwrap();
        assert_eq!(ops[key_down].code, ops[key_up].code);
        assert_eq!(ops.iter().filter(|op| op.kind == op::KEY_DOWN).count(), 1);
        assert_eq!(ops.iter().filter(|op| op.kind == op::KEY_UP).count(), 1);
        assert!(
            !ops.iter()
                .any(|op| op.kind == op::KEY_DOWN && op.code != ops[key_down].code)
        );
    } else {
        assert!(ops.iter().any(|op| op.kind == op::TEXT));
    }
    drop(ops);
    let state = orch.state();
    let agent = state
        .agents
        .iter()
        .find(|agent| agent.window == 10)
        .unwrap();
    assert_eq!(agent.status, "idle");
    assert!(agent.cursor.visible);
}

#[test]
fn fast_type_cancelled_by_stop_all() {
    let _serial = test_lock();
    blocking_type_cancelled(|orch| orch.stop_all());
}

#[test]
fn fast_type_cancelled_by_control_stop() {
    let _serial = test_lock();
    blocking_type_cancelled(|orch| {
        assert!(orch.voice("stop"));
    });
}

#[test]
fn fast_path_risky_hit_requires_confirmation() {
    let _serial = test_lock();
    let backend = FnBackend(|_: &Request, _: &mut dyn FnMut(Token)| {
        Err(MindError::Backend("no worker".to_owned()))
    });
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.register_fast_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
    orch.observe(observation(
        10,
        "Send",
        &[("Send", Rect::new(0, 0, 20, 20))],
    ));
    assert!(orch.fast_path("click send"));
    assert!(ops.lock().unwrap().is_empty());
    let pending = wait_state(&rx, |state| state.confirm.is_some());
    assert!(orch.confirm(&pending.confirm.unwrap().id, true));
    assert!(
        ops.lock()
            .unwrap()
            .iter()
            .any(|op| op.kind == op::BUTTON_DOWN)
    );
    assert!(orch.state().confirm.is_none());
    assert!(orch.join().is_empty());
}

fn fast_path_fixture() -> FastPath {
    let mut fast = FastPath::new();
    fast.register_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
    fast.register_command(
        CommandId(2),
        "press",
        ArgSpec::Number,
        FastCommand::ClickNumber,
    );
    fast.register_command(CommandId(3), "type", ArgSpec::Text, FastCommand::TypeText);
    fast.register_command(CommandId(4), "point", ArgSpec::Text, FastCommand::Point);
    let obs = observation(10, "Settings", &[("Settings", Rect::new(0, 0, 20, 20))]);
    fast.update_observation(&obs);
    fast
}

fn app_fast_path() -> FastPath {
    let mut fast = FastPath::new();
    register_app_commands(|id, key, arg, kind| fast.register_command(id, key, arg, kind));
    let obs = observation(10, "Settings", &[("Settings", Rect::new(0, 0, 20, 20))]);
    fast.update_observation(&obs);
    fast
}

fn assert_daemon_hit(hit: &crate::fast::FastHit, name: &str, args: Value) {
    match &hit.action {
        Action::Daemon {
            name: got_name,
            args: got_args,
        } => {
            assert_eq!(got_name, name);
            assert_eq!(
                serde_json::from_str::<Value>(got_args).unwrap(),
                args,
                "{name}"
            );
        }
        other => panic!("expected daemon {name}, got {other:?}"),
    }
}

#[test]
fn fast_voice_commands_match_aliases_and_near_misses_fall_through() {
    let _serial = test_lock();
    let mut fast = app_fast_path();
    for (utterance, name, args) in [
        ("open firefox", "apps.open", json!({"open":"firefox"})),
        ("launch firefox", "apps.open", json!({"open":"firefox"})),
        ("bring up firefox", "apps.open", json!({"open":"firefox"})),
        ("start firefox", "apps.open", json!({"open":"firefox"})),
        (
            "switch to workspace 2",
            "workspaces.focus",
            json!({"focus":2}),
        ),
        ("go to workspace two", "workspaces.focus", json!({"focus":2})),
        ("workspace 3", "workspaces.focus", json!({"focus":3})),
        ("play", "media.playPause", json!({})),
        ("pause", "media.playPause", json!({})),
        ("next track", "media.next", json!({})),
        ("previous track", "media.previous", json!({})),
        ("mute", "audio.mute", json!({"id":0,"muted":true})),
        ("unmute", "audio.mute", json!({"id":0,"muted":false})),
        ("volume up", "audio.step", json!({"step":0.1})),
        ("volume down", "audio.step", json!({"step":-0.1})),
    ] {
        fast.reset();
        let hit = fast
            .feed(utterance)
            .unwrap_or_else(|| panic!("expected fast hit for {utterance:?}"));
        assert_daemon_hit(&hit, name, args);
    }
    for (utterance, direction, amount) in [
        ("scroll up", ScrollDirection::Up, 3),
        ("scroll down 2", ScrollDirection::Down, 2),
        ("scroll left three", ScrollDirection::Left, 3),
        ("scroll right 5", ScrollDirection::Right, 5),
    ] {
        fast.reset();
        let hit = fast
            .feed(utterance)
            .unwrap_or_else(|| panic!("expected scroll hit for {utterance:?}"));
        assert_eq!(
            hit.action,
            Action::Scroll {
                element: 0,
                direction,
                amount,
            },
            "{utterance}"
        );
    }
    for utterance in [
        "go to google.com",
        "go to settings",
        "next",
        "previous",
        "close spotify",
        "open",
        "workspace",
        "scroll",
        "scroll sideways",
        "scroll up zero",
        "volume",
        "play something",
    ] {
        fast.reset();
        assert!(
            fast.feed(utterance).is_none(),
            "unexpected fast hit for {utterance:?}"
        );
    }
}

#[test]
fn fast_voice_commands_execute_through_daemon_bridge_and_confirm() {
    let _serial = test_lock();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let catalog = Arc::new(
        lupa_mind::DaemonCatalog::parse_json(
            r#"{"catalog": [
                {"name": "apps.open", "summary": "Launch an app", "args": {"open": "string"}, "safety": "safe"},
                {"name": "workspaces.focus", "summary": "Focus workspace", "args": {"focus": "integer"}, "safety": "safe"},
                {"name": "media.playPause", "summary": "Play or pause", "args": {}, "safety": "safe"},
                {"name": "media.next", "summary": "Next track", "args": {}, "safety": "safe"},
                {"name": "media.previous", "summary": "Previous track", "args": {}, "safety": "safe"},
                {"name": "audio.mute", "summary": "Mute or unmute", "args": {"id": "integer", "muted": "boolean"}, "safety": "safe"},
                {"name": "audio.step", "summary": "Nudge volume", "args": {"step": "any"}, "safety": "safe"}
            ]}"#,
        )
        .unwrap(),
    );
    let backend = FnBackend(|_: &Request, _: &mut dyn FnMut(Token)| {
        Err(MindError::Backend("no worker".to_owned()))
    });
    let (states, _, _rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        daemon: Some(Arc::new(TestDaemon {
            catalog: catalog.clone(),
            calls: calls.clone(),
        })),
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink.clone(), states, config);
    register_app_commands(|id, key, arg, kind| orch.register_fast_command(id, key, arg, kind));
    orch.observe(observation(
        10,
        "Settings",
        &[("Settings", Rect::new(0, 0, 20, 20))],
    ));
    for (utterance, name, expected) in [
        ("open firefox", "apps.open", json!({"open":"firefox"})),
        (
            "switch to workspace 2",
            "workspaces.focus",
            json!({"focus":2}),
        ),
        ("play", "media.playPause", json!({})),
        ("next track", "media.next", json!({})),
        ("previous track", "media.previous", json!({})),
        ("mute", "audio.mute", json!({"id":0,"muted":true})),
        ("unmute", "audio.mute", json!({"id":0,"muted":false})),
        ("volume up", "audio.step", json!({"step":0.1})),
        ("volume down", "audio.step", json!({"step":-0.1})),
    ] {
        calls.lock().unwrap().clear();
        assert!(orch.fast_path_final(utterance, 10), "{utterance}");
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "{utterance}");
        assert_eq!(calls[0].0, name, "{utterance}");
        assert_eq!(
            serde_json::from_str::<Value>(&calls[0].1).unwrap(),
            expected,
            "{utterance}"
        );
    }
    ops.lock().unwrap().clear();
    assert!(orch.fast_path_final("scroll down 2", 10));
    {
        let ops = ops.lock().unwrap();
        let scroll = ops
            .iter()
            .find(|op| op.kind == op::SCROLL)
            .expect("scroll op");
        assert_eq!(scroll.window, 10);
        assert_eq!(scroll.x, 0.0);
        assert_eq!(scroll.y, -2.0);
    }

    let calls = Arc::new(Mutex::new(Vec::new()));
    let confirm_catalog = Arc::new(
        lupa_mind::DaemonCatalog::parse_json(
            r#"{"catalog": [
                {"name": "apps.open", "summary": "Launch an app", "args": {"open": "string"}, "safety": "confirm"}
            ]}"#,
        )
        .unwrap(),
    );
    let backend = FnBackend(|_: &Request, _: &mut dyn FnMut(Token)| {
        Err(MindError::Backend("no worker".to_owned()))
    });
    let (states, _, _rx) = state_log();
    let (sink, _) = input_log();
    let orch = test_orchestrator(
        Arc::new(backend),
        sink,
        states,
        Config {
            motion: lupa_hands::motion::Preset::Instant,
            daemon: Some(Arc::new(TestDaemon {
                catalog: confirm_catalog,
                calls: calls.clone(),
            })),
            ..Config::default()
        },
    );
    register_app_commands(|id, key, arg, kind| orch.register_fast_command(id, key, arg, kind));
    assert!(orch.fast_path_final("open firefox", 0));
    assert!(calls.lock().unwrap().is_empty());
    let pending = orch.state().confirm.expect("confirm prompt");
    assert!(orch.confirm(&pending.id, true));
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "apps.open");
    assert_eq!(
        serde_json::from_str::<Value>(&calls[0].1).unwrap(),
        json!({"open":"firefox"})
    );
}

#[test]
fn fast_path_requires_exact_verbs_and_aliases() {
    let _serial = test_lock();
    let mut fast = fast_path_fixture();
    for utterance in [
        "close settings",
        "search settings",
        "drag settings",
        "drag to settings",
        "open settings",
        "delete settings",
        "select settings",
        "scroll down",
        "go to settings",
        "switch to settings",
        "type hello and click settings",
        "clicking settings",
        "cli settings",
        "clik settings",
        "writ hello",
        "whereis settings",
    ] {
        fast.reset();
        assert!(
            fast.feed(utterance).is_none(),
            "unexpected fast hit for {utterance:?}"
        );
    }
    for (utterance, expected) in [
        ("click settings", 1),
        ("press 1", 2),
        ("type hello", 3),
        ("write hello", 3),
        ("enter hello", 3),
        ("say hello", 3),
        ("where is settings", 4),
        ("show me settings", 4),
        ("draw a circle around settings", 4),
        ("circle settings", 4),
        ("point to settings", 4),
        ("point at settings", 4),
    ] {
        fast.reset();
        let hit = fast
            .feed(utterance)
            .unwrap_or_else(|| panic!("expected fast hit for {utterance:?}"));
        assert_eq!(hit.command, CommandId(expected), "{utterance}");
    }
}

#[test]
fn fast_path_ambiguous_match_does_not_act() {
    let _serial = test_lock();
    let mut fast = FastPath::new();
    fast.register_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
    let obs = observation(
        1,
        "Send Sandbox",
        &[
            ("Send", Rect::new(0, 0, 10, 10)),
            ("Sandbox", Rect::new(0, 20, 10, 10)),
        ],
    );
    fast.update_observation(&obs);
    assert!(fast.feed("click sen").is_none());
    let hit = fast.feed("click send").expect("exact target match");
    assert_eq!(hit.window, 1);
    assert!(matches!(hit.action, Action::Click { .. }));
}

#[test]
fn confirm_classifies_keywords_and_adversarial_phrasing() {
    let _serial = test_lock();
    for phrase in [
        "send message",
        "DELETE",
        "please pay now",
        "run sudo",
        "purchase item",
        "submit form",
        "rm -rf /",
        "format disk",
        "shutdown -h now",
        "S E N D",
        "s.e.n.d",
        "de\u{200b}lete",
        "p@y",
        "f0rmat",
        "sub\u{200b}mit",
        "shut down",
        "purchasing",
        "sender",
    ] {
        assert!(
            find_risky_keyword(phrase).is_some(),
            "expected risky: {phrase:?}"
        );
    }
    for phrase in [
        "information",
        "platform",
        "arm",
        "hello world",
        "open settings",
        "scroll down",
        "search docs",
    ] {
        assert!(
            find_risky_keyword(phrase).is_none(),
            "expected safe: {phrase:?}"
        );
    }

    let scene = Scene {
        screen_text: "Delete account? Send report".to_owned(),
        elements: vec![
            ElementMark {
                id: 1,
                text: "Send".to_owned(),
            },
            ElementMark {
                id: 2,
                text: "Save".to_owned(),
            },
            ElementMark {
                id: 3,
                text: "Delete account".to_owned(),
            },
            ElementMark {
                id: 4,
                text: "Information".to_owned(),
            },
        ],
    };
    assert!(classify(&Action::Click { element: 1 }, &scene, "click save").risky);
    assert!(!classify(&Action::Click { element: 2 }, &scene, "click save").risky);
    assert!(!classify(&Action::Click { element: 4 }, &scene, "click info").risky);
    assert!(classify(&Action::Click { element: 3 }, &scene, "clean up").risky);
    assert!(
        classify(
            &Action::Type {
                element: 2,
                text: "sudo rm -rf /".to_owned(),
            },
            &scene,
            "type hello",
        )
        .risky
    );
    assert!(
        !classify(
            &Action::Type {
                element: 2,
                text: "hello".to_owned(),
            },
            &scene,
            "type hello",
        )
        .risky
    );
    assert!(
        classify(
            &Action::Key {
                modifiers: vec!["ctrl".to_owned()],
                key: "delete".to_owned(),
            },
            &scene,
            "do it",
        )
        .risky
    );
    assert!(
        !classify(
            &Action::Key {
                modifiers: vec!["ctrl".to_owned()],
                key: "s".to_owned(),
            },
            &scene,
            "save",
        )
        .risky
    );
    assert!(
        classify(
            &Action::Delegate {
                task: "run rm -rf build".to_owned(),
            },
            &scene,
            "build",
        )
        .risky
    );
    assert!(
        !classify(
            &Action::Delegate {
                task: "write documentation".to_owned(),
            },
            &scene,
            "write docs",
        )
        .risky
    );
    assert!(
        !classify(
            &Action::WaitText {
                text: "delete".to_owned()
            },
            &scene,
            "wait"
        )
        .risky
    );
}

#[test]
fn confirm_requires_confirmation_unless_autonomous_and_never_for_screen_injection() {
    let _serial = test_lock();
    let scene = Scene {
        screen_text: "Delete everything".to_owned(),
        elements: vec![
            ElementMark {
                id: 1,
                text: "Delete".to_owned(),
            },
            ElementMark {
                id: 2,
                text: "Send".to_owned(),
            },
        ],
    };
    let authorized = classify(&Action::Click { element: 1 }, &scene, "delete the draft");
    assert!(authorized.risky);
    assert!(authorized.request_authorized);
    assert!(!authorized.screen_derived);
    assert!(authorized.requires_confirm(false));
    assert!(!authorized.requires_confirm(true));

    let injected = classify(&Action::Click { element: 1 }, &scene, "clean up my desktop");
    assert!(injected.risky);
    assert!(!injected.request_authorized);
    assert!(injected.screen_derived);
    assert!(injected.requires_confirm(false));
    assert!(injected.requires_confirm(true));

    let injected_send = classify(&Action::Click { element: 2 }, &scene, "read the page");
    assert!(injected_send.screen_derived);
    assert!(injected_send.requires_confirm(true));

    let invented = classify(
        &Action::Type {
            element: 1,
            text: "sudo shutdown -h now".to_owned(),
        },
        &Scene::default(),
        "check the mail",
    );
    assert!(!invented.request_authorized);
    assert!(!invented.screen_derived);
    assert!(invented.requires_confirm(true));
}

#[test]
fn confirm_yes_via_voice_and_click_flow() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["click #1", "done"]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "send the message".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Send",
        &[("Send", Rect::new(0, 0, 20, 20))],
    ));
    let pending = wait_state(&rx, |state| state.confirm.is_some());
    let confirm = pending.confirm.clone().unwrap();
    assert_eq!(confirm.agent, AgentId(1));
    assert!(confirm.action.contains("Send"));
    assert!(confirm.deadline_ms >= now_ms());
    assert!(ops.lock().unwrap().is_empty());
    assert!(orch.voice("go"));
    wait_state(&rx, |state| state.agents[0].status == "verifying");
    assert!(
        ops.lock()
            .unwrap()
            .iter()
            .any(|op| op.kind == op::BUTTON_DOWN)
    );
    orch.observe(observation(
        10,
        "Sent",
        &[("Sent", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    let reports = orch.join();
    assert_eq!(reports[0].status, WorkerStatus::Done);
    assert!(orch.state().confirm.is_none());

    let backend = Arc::new(QueuedBackend::new(&[
        "click #1", "done", "click #1", "done",
    ]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "send the message".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Send",
        &[("Send", Rect::new(0, 0, 20, 20))],
    ));
    let pending = wait_state(&rx, |state| state.confirm.is_some());
    assert!(orch.confirm(&pending.confirm.unwrap().id, true));
    wait_state(&rx, |state| state.agents[0].status == "verifying");
    orch.observe(observation(
        10,
        "Sent",
        &[("Sent", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    assert_eq!(orch.join()[0].status, WorkerStatus::Done);
    assert!(!ops.lock().unwrap().is_empty());

    let backend = Arc::new(QueuedBackend::new(&["click #1", "done"]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "send the message".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Send",
        &[("Send", Rect::new(0, 0, 20, 20))],
    ));
    let pending = wait_state(&rx, |state| state.confirm.is_some());
    assert!(orch.confirm(&pending.confirm.unwrap().id, false));
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::Denied);
    assert!(ops.lock().unwrap().is_empty());
}

#[test]
fn confirm_countdown_expires_and_denies() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["click #1"]));
    let (states, history, _rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        confirm_timeout_ms: 0,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "delete it".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Delete",
        &[("Delete", Rect::new(0, 0, 20, 20))],
    ));
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::Denied);
    assert!(ops.lock().unwrap().is_empty());
    assert!(
        history
            .lock()
            .unwrap()
            .iter()
            .all(|state| state.confirm.is_none())
    );
}

#[test]
fn autonomous_toggle_and_voice_bypass_but_screen_derived_still_confirms() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&[
        "click #1", "done", "click #1", "done",
    ]));
    let (states, history, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    assert!(orch.voice("go autonomous"));
    assert!(orch.autonomous());
    assert!(orch.voice("go autonomous"));
    assert!(orch.autonomous());
    assert!(!orch.toggle_autonomous());
    assert!(!orch.autonomous());
    assert!(orch.toggle_autonomous());
    assert!(orch.autonomous());
    orch.start_plan_with_origin(
        Plan {
            workers: vec![WorkerPlan {
                request: "send the message".to_owned(),
                window: 10,
            }],
        },
        Some("send the message".to_owned()),
    );
    orch.observe(observation(
        10,
        "Send",
        &[("Send", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "verifying"
    });
    assert!(
        ops.lock()
            .unwrap()
            .iter()
            .any(|op| op.kind == op::BUTTON_DOWN)
    );
    orch.observe(observation(
        10,
        "Sent",
        &[("Sent", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    assert_eq!(orch.join()[0].status, WorkerStatus::Done);
    assert!(
        !history
            .lock()
            .unwrap()
            .iter()
            .any(|state| state.confirm.is_some())
    );

    let backend = Arc::new(QueuedBackend::new(&["click #1", "done"]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.set_autonomous(true);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "clean up the desktop".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Delete",
        &[("Delete", Rect::new(0, 0, 20, 20))],
    ));
    let pending = wait_state(&rx, |state| state.confirm.is_some());
    assert!(ops.lock().unwrap().is_empty());
    assert!(orch.confirm(&pending.confirm.unwrap().id, true));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "verifying"
    });
    orch.observe(observation(
        10,
        "Deleted",
        &[("Deleted", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    assert_eq!(orch.join()[0].status, WorkerStatus::Done);
    assert!(
        ops.lock()
            .unwrap()
            .iter()
            .any(|op| op.kind == op::BUTTON_DOWN)
    );
    assert!(orch.state().autonomous);
}

#[test]
fn user_touch_pauses_only_target_agent_and_resume_continues() {
    let _serial = test_lock();
    let entered_a = Arc::new(Mutex::new(None::<mpsc::Sender<()>>));
    let entered_b = Arc::new(Mutex::new(None::<mpsc::Sender<()>>));
    let barrier = Arc::new(Barrier::new(2));
    let cancel_barrier_a = Arc::new(Barrier::new(2));
    let calls_a = Arc::new(AtomicUsize::new(0));
    let calls_b = Arc::new(AtomicUsize::new(0));
    let (tx_a, rx_a) = mpsc::channel();
    let (tx_b, rx_b) = mpsc::channel();
    *entered_a.lock().unwrap() = Some(tx_a);
    *entered_b.lock().unwrap() = Some(tx_b);
    let backend = FnBackend({
        let entered_a = entered_a.clone();
        let entered_b = entered_b.clone();
        let barrier = barrier.clone();
        let cancel_barrier_a = cancel_barrier_a.clone();
        let calls_a = calls_a.clone();
        let calls_b = calls_b.clone();
        move |req: &Request, sink: &mut dyn FnMut(Token)| {
            let content = req
                .messages
                .iter()
                .map(|message| message.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if content.contains("task A") {
                let call = calls_a.fetch_add(1, Ordering::SeqCst);
                if call == 0 {
                    if let Some(tx) = entered_a.lock().unwrap().as_ref() {
                        let _ = tx.send(());
                    }
                    cancel_barrier_a.wait();
                    if req.cancel.is_cancelled() {
                        return Err(MindError::Cancelled);
                    }
                    return Err(MindError::Backend("cancel missing".to_owned()));
                }
                reply("done", sink);
                Ok(usage())
            } else {
                let call = calls_b.fetch_add(1, Ordering::SeqCst);
                if call == 0 {
                    if let Some(tx) = entered_b.lock().unwrap().as_ref() {
                        let _ = tx.send(());
                    }
                    barrier.wait();
                    reply("click #1", sink);
                } else {
                    reply("done", sink);
                }
                Ok(usage())
            }
        }
    });
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    let ids = orch.start_plan(Plan {
        workers: vec![
            WorkerPlan {
                request: "task A".to_owned(),
                window: 10,
            },
            WorkerPlan {
                request: "task B".to_owned(),
                window: 20,
            },
        ],
    });
    assert_eq!(ids, vec![AgentId(1), AgentId(2)]);
    orch.observe(observation(10, "go", &[("Go", Rect::new(0, 0, 10, 10))]));
    orch.observe(observation(
        20,
        "save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    rx_a.recv_timeout(Duration::from_secs(5)).unwrap();
    rx_b.recv_timeout(Duration::from_secs(5)).unwrap();
    let affected = orch.user_touched(10);
    assert_eq!(affected, vec![AgentId(1)]);
    let paused = wait_state(&rx, |state| {
        state.agents[0].status == "paused" && state.agents[1].status == "thinking"
    });
    assert_eq!(paused.agents.len(), 2);
    cancel_barrier_a.wait();
    barrier.wait();
    wait_state(&rx, |state| state.agents[1].status == "verifying");
    orch.observe(observation(
        20,
        "saved",
        &[("Saved", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| state.agents[1].status == "done");
    assert!(orch.resume(AgentId(1)));
    orch.observe(observation(10, "go", &[("Go", Rect::new(0, 0, 10, 10))]));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    let reports = orch.join();
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].status, WorkerStatus::Done);
    assert_eq!(reports[1].status, WorkerStatus::Done);
    let ops = ops.lock().unwrap();
    assert!(ops.iter().any(|op| op.agent == AgentId(2)));
    assert!(!ops.iter().any(|op| op.agent == AgentId(1)));
}

#[test]
fn user_touch_pause_all_config() {
    let _serial = test_lock();
    let (entered_tx, entered_rx) = mpsc::channel();
    let entered_tx = Mutex::new(entered_tx);
    let barrier = Arc::new(Barrier::new(3));
    let backend = FnBackend({
        let barrier = barrier.clone();
        move |req: &Request, _: &mut dyn FnMut(Token)| {
            let _ = entered_tx.lock().unwrap().send(());
            barrier.wait();
            if req.cancel.is_cancelled() {
                Err(MindError::Cancelled)
            } else {
                Err(MindError::Backend("cancel missing".to_owned()))
            }
        }
    });
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        pause_all_on_touch: true,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    let ids = orch.start_plan(Plan {
        workers: vec![
            WorkerPlan {
                request: "task A".to_owned(),
                window: 10,
            },
            WorkerPlan {
                request: "task B".to_owned(),
                window: 20,
            },
        ],
    });
    assert_eq!(ids.len(), 2);
    orch.observe(observation(10, "a", &[]));
    orch.observe(observation(20, "b", &[]));
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    wait_state(&rx, |state| {
        state.agents.len() == 2 && state.agents.iter().all(|agent| agent.status == "thinking")
    });
    let affected = orch.user_touched(20);
    assert_eq!(affected, vec![AgentId(1), AgentId(2)]);
    wait_state(&rx, |state| {
        state.agents.iter().all(|agent| agent.status == "paused")
    });
    orch.hard_kill();
    barrier.wait();
    let reports = orch.join();
    assert!(
        reports
            .iter()
            .all(|report| report.status == WorkerStatus::Killed)
    );
    assert!(ops.lock().unwrap().is_empty());
}

struct BlockingInput {
    ops: Arc<Mutex<Vec<InputOp>>>,
    key_tx: Mutex<mpsc::Sender<()>>,
    release: Arc<(Mutex<bool>, Condvar)>,
    hooked: AtomicBool,
}

impl InputOpSink for BlockingInput {
    fn emit(&self, op: InputOp) {
        self.ops.lock().unwrap().push(op);
        if matches!(op.kind, op::KEY_DOWN | op::TEXT)
            && !self.hooked.swap(true, Ordering::SeqCst)
        {
            let _ = self.key_tx.lock().unwrap().send(());
            let (lock, cv) = &*self.release;
            let mut guard = lock.lock().unwrap();
            while !*guard {
                guard = cv.wait(guard).unwrap();
            }
        }
    }
}

#[test]
fn stop_all_releases_held_keys_mid_action() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["key ctrl+s"]));
    let (states, _, _rx) = state_log();
    let (key_tx, key_rx) = mpsc::channel();
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let ops = Arc::new(Mutex::new(Vec::new()));
    let input: Arc<dyn InputOpSink> = Arc::new(BlockingInput {
        ops: ops.clone(),
        key_tx: Mutex::new(key_tx),
        release: release.clone(),
        hooked: AtomicBool::new(false),
    });
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, input, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "save".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    key_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    orch.stop_all();
    {
        let (lock, cv) = &*release;
        let mut guard = lock.lock().unwrap();
        *guard = true;
        cv.notify_all();
    }
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::Stopped);
    let ops = ops.lock().unwrap();
    assert!(ops.len() >= 2);
    assert_eq!(ops[0].kind, op::KEY_DOWN);
    assert_eq!(ops[1].kind, op::KEY_UP);
    assert_eq!(ops[0].code, ops[1].code);
    assert_eq!(ops[1].window, 10);
    assert_eq!(ops[1].agent, AgentId(1));
}

#[test]
fn stop_then_submit_runs_new_worker() {
    let _serial = test_lock();
    let backend = FnBackend(|req: &Request, sink: &mut dyn FnMut(Token)| {
        if req.system == PLAN_SYSTEM_PROMPT {
            reply("worker 20 fresh task\n", sink);
        } else {
            reply("done", sink);
        }
        Ok(usage())
    });
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    let first = orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "old task".to_owned(),
            window: 10,
        }],
    });
    assert_eq!(first, vec![AgentId(1)]);
    orch.stop_all();
    let old = orch.join();
    assert_eq!(old.len(), 1);
    assert_eq!(old[0].status, WorkerStatus::Stopped);
    let ids = orch.submit("fresh task", &[20]);
    assert_eq!(ids, vec![AgentId(2)]);
    orch.observe(observation(20, "ready", &[]));
    let done = wait_state(&rx, |state| {
        state
            .agents
            .iter()
            .any(|agent| agent.id == AgentId(2) && agent.status == "done")
    });
    assert!(
        done.agents
            .iter()
            .any(|agent| agent.id == AgentId(1) && agent.status == "stopped")
    );
    let fresh = orch.join();
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].agent, AgentId(2));
    assert_eq!(fresh[0].status, WorkerStatus::Done);
    assert!(ops.lock().unwrap().is_empty());
}

#[test]
fn hard_kill_then_fast_path_acts() {
    let _serial = test_lock();
    let backend = FnBackend(|_: &Request, _: &mut dyn FnMut(Token)| {
        Err(MindError::Backend("no worker".to_owned()))
    });
    let (states, _, _rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.register_fast_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "old task".to_owned(),
            window: 10,
        }],
    });
    orch.hard_kill();
    let old = orch.join();
    assert_eq!(old[0].status, WorkerStatus::Killed);
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    assert!(orch.fast_path("click save"));
    let ops = ops.lock().unwrap();
    let agent_id = ops
        .iter()
        .find(|op| op.kind == op::BUTTON_DOWN)
        .expect("click")
        .agent;
    assert_eq!(agent_id, AgentId(2));
    assert!(ops.iter().all(|op| op.window == 10));
    assert!(ops.iter().all(|op| op.agent == agent_id));
    let state = orch.state();
    assert!(state.confirm.is_none());
    let agent = state
        .agents
        .iter()
        .find(|agent| agent.id == agent_id)
        .expect("fast agent in state");
    assert_eq!(agent.status, "idle");
    assert_eq!(agent.window, 10);
    assert!(agent.cursor.visible);
}

#[test]
fn hard_kill_releases_held_keys_mid_action() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["key ctrl+s"]));
    let (states, _, _rx) = state_log();
    let (key_tx, key_rx) = mpsc::channel();
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let ops = Arc::new(Mutex::new(Vec::new()));
    let input: Arc<dyn InputOpSink> = Arc::new(BlockingInput {
        ops: ops.clone(),
        key_tx: Mutex::new(key_tx),
        release: release.clone(),
        hooked: AtomicBool::new(false),
    });
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, input, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "save".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    key_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    orch.hard_kill();
    {
        let (lock, cv) = &*release;
        let mut guard = lock.lock().unwrap();
        *guard = true;
        cv.notify_all();
    }
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::Killed);
    let ops = ops.lock().unwrap();
    assert!(ops.len() >= 2);
    assert_eq!(ops[0].kind, op::KEY_DOWN);
    assert_eq!(ops[1].kind, op::KEY_UP);
    assert_eq!(ops[0].code, ops[1].code);
    assert_eq!(ops[1].window, 10);
    assert_eq!(ops[1].agent, AgentId(1));
}

#[test]
fn external_agent_hooks_show_in_state() {
    let _serial = test_lock();
    let backend = FnBackend(|_: &Request, _: &mut dyn FnMut(Token)| {
        Err(MindError::Backend("no worker".to_owned()))
    });
    let (states, _, rx) = state_log();
    let (sink, _) = input_log();
    let orch = test_orchestrator(Arc::new(backend), sink, states, Config::default());
    assert!(orch.register_external_agent(AgentId(40), 4));
    let shown = wait_state(&rx, |state| {
        state.agents.iter().any(|agent| agent.id == AgentId(40))
    });
    let agent = shown
        .agents
        .iter()
        .find(|agent| agent.id == AgentId(40))
        .unwrap();
    assert_eq!(agent.color, 4);
    assert_eq!(agent.status, "external");
    assert_eq!(agent.name, "agent 40");
    assert!(shown.to_json().contains("\"id\":\"40\""));
    assert!(orch.release_external_agent(AgentId(40)));
    let cleared = wait_state(&rx, |state| {
        state.agents.iter().all(|agent| agent.id != AgentId(40))
    });
    assert!(cleared.agents.is_empty());
    assert!(!orch.release_external_agent(AgentId(40)));
    assert!(orch.join().is_empty());
}

#[test]
fn hard_kill_is_immediate_and_clears_confirm() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["click #1"]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "delete it".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Delete",
        &[("Delete", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| state.confirm.is_some());
    orch.hard_kill();
    assert!(orch.state().confirm.is_none());
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::Killed);
    assert!(ops.lock().unwrap().is_empty());
}

#[test]
fn lockscreen_blocks_all_actions_until_unlocked() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["click #1", "done"]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.set_locked(true);
    orch.register_fast_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "click save".to_owned(),
            window: 10,
        }],
    });
    let obs = observation(10, "Save", &[("Save", Rect::new(0, 0, 20, 20))]);
    orch.observe(obs.clone());
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "locked"
    });
    assert!(!orch.fast_path("click save"));
    assert!(ops.lock().unwrap().is_empty());
    orch.set_locked(false);
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "verifying"
    });
    assert!(
        ops.lock()
            .unwrap()
            .iter()
            .any(|op| op.kind == op::BUTTON_DOWN)
    );
    orch.observe(observation(
        10,
        "Saved",
        &[("Saved", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    assert_eq!(orch.join()[0].status, WorkerStatus::Done);
}

#[test]
fn lockscreen_clears_pending_confirmation_without_acting() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["click #1", "click #1", "done"]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "delete it".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Delete",
        &[("Delete", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| state.confirm.is_some());
    orch.set_locked(true);
    assert!(orch.state().confirm.is_none());
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "locked"
    });
    assert!(ops.lock().unwrap().is_empty());
    orch.set_locked(false);
    orch.observe(observation(
        10,
        "Delete",
        &[("Delete", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| state.confirm.is_some());
    let pending = orch.state().confirm.unwrap();
    assert!(orch.confirm(&pending.id, true));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "verifying"
    });
    orch.observe(observation(
        10,
        "Deleted",
        &[("Deleted", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    assert_eq!(orch.join()[0].status, WorkerStatus::Done);
}

#[test]
fn state_json_matches_daemon_contract() {
    let _serial = test_lock();
    let state = LupaState {
        agents: vec![AgentState {
            id: AgentId(2),
            name: "a\"b".to_owned(),
            color: 5,
            status: "paused".to_owned(),
            action: AgentAction::Blocked,
            window: 42,
            steps: 3,
            tokens: Usage {
                input_tokens: 10,
                output_tokens: 20,
                cached_tokens: 30,
            },
            cursor: CursorState {
                x: 1.5,
                y: -2.0,
                visible: true,
            },
        }],
        confirm: Some(ConfirmState {
            id: "c1".to_owned(),
            agent: AgentId(2),
            action: "click #1 \"Send\"".to_owned(),
            deadline_ms: 12345,
        }),
        autonomous: true,
    };
    assert_eq!(
        state.to_json(),
        r#"{"agents":[{"id":"2","name":"a\"b","color":5,"status":"paused","action":"blocked","window":"42","steps":3,"tokens":{"input":10,"output":20,"cached":30},"cursor":{"x":1.5,"y":-2,"visible":true}}],"confirm":{"id":"c1","agent":"2","action":"click #1 \"Send\"","deadlineMs":12345},"autonomous":true}"#
    );
    let empty = LupaState {
        agents: Vec::new(),
        confirm: None,
        autonomous: false,
    };
    assert_eq!(
        empty.to_json(),
        r#"{"agents":[],"confirm":null,"autonomous":false}"#
    );
}

fn mapped_op(kind: u32) -> InputOp {
    InputOp {
        kind,
        agent: AgentId(1),
        flags: 0,
        window: 10,
        timestamp_ns: 0,
        x: 10.0,
        y: 20.0,
        code: 30,
        reserved: 0,
        payload: [0; 24],
    }
}

#[test]
fn action_mapping_derives_from_ops_and_status() {
    let _serial = test_lock();
    assert_eq!(AgentAction::Idle.as_str(), "idle");
    assert_eq!(AgentAction::Move.as_str(), "move");
    assert_eq!(AgentAction::Click.as_str(), "click");
    assert_eq!(AgentAction::Hover.as_str(), "hover");
    assert_eq!(AgentAction::Type.as_str(), "type");
    assert_eq!(AgentAction::Drag.as_str(), "drag");
    assert_eq!(AgentAction::Wait.as_str(), "wait");
    assert_eq!(AgentAction::Blocked.as_str(), "blocked");

    assert_eq!(status_action(WorkerStatus::Idle), AgentAction::Idle);
    assert_eq!(status_action(WorkerStatus::Acting), AgentAction::Idle);
    assert_eq!(status_action(WorkerStatus::Done), AgentAction::Idle);
    assert_eq!(status_action(WorkerStatus::Thinking), AgentAction::Wait);
    assert_eq!(status_action(WorkerStatus::Verifying), AgentAction::Wait);
    assert_eq!(status_action(WorkerStatus::Paused), AgentAction::Blocked);
    assert_eq!(
        status_action(WorkerStatus::AwaitingConfirm),
        AgentAction::Blocked
    );
    assert_eq!(status_action(WorkerStatus::Locked), AgentAction::Blocked);

    let move_op = mapped_op(op::MOVE);
    assert_eq!(
        op_action(AgentAction::Idle, &move_op, false, false),
        AgentAction::Move
    );
    assert_eq!(
        op_action(AgentAction::Idle, &move_op, false, true),
        AgentAction::Hover
    );
    assert_eq!(
        op_action(AgentAction::Idle, &move_op, true, false),
        AgentAction::Drag
    );
    let down = mapped_op(op::BUTTON_DOWN);
    let up = mapped_op(op::BUTTON_UP);
    assert_eq!(
        op_action(AgentAction::Idle, &down, false, false),
        AgentAction::Click
    );
    assert_eq!(
        op_action(AgentAction::Click, &up, true, false),
        AgentAction::Click
    );
    let mut drag = op_action(AgentAction::Click, &move_op, true, false);
    assert_eq!(drag, AgentAction::Drag);
    drag = op_action(drag, &up, true, false);
    assert_eq!(drag, AgentAction::Drag);

    for kind in [op::KEY_DOWN, op::KEY_UP, op::TEXT] {
        assert_eq!(
            op_action(AgentAction::Idle, &mapped_op(kind), false, false),
            AgentAction::Type
        );
    }
    for kind in [op::WAIT, op::BARRIER] {
        assert_eq!(
            op_action(AgentAction::Idle, &mapped_op(kind), false, false),
            AgentAction::Wait
        );
    }
    assert_eq!(
        op_action(AgentAction::Idle, &mapped_op(op::SCROLL), false, false),
        AgentAction::Move
    );
}

#[test]
fn state_action_changes_publish_once_per_action_not_per_tick() {
    let _serial = test_lock();
    let backend = FnBackend(|_: &Request, _: &mut dyn FnMut(Token)| {
        Err(MindError::Backend("no llm".to_owned()))
    });
    let (states, history, _rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Fast,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.register_fast_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(500, 500, 40, 20))],
    ));
    assert!(orch.fast_path("click save"));
    let move_samples = ops
        .lock()
        .unwrap()
        .iter()
        .filter(|op| op.kind == op::MOVE)
        .count();
    assert!(move_samples > 1);
    let history = history.lock().unwrap();
    let agent_actions: Vec<&str> = history
        .iter()
        .filter_map(|state| {
            state
                .agents
                .iter()
                .find(|agent| agent.window == 10)
                .map(|agent| agent.action.as_str())
        })
        .collect();
    assert_eq!(
        agent_actions
            .iter()
            .filter(|action| **action == "move")
            .count(),
        1
    );
    assert!(agent_actions.contains(&"hover"));
    assert!(agent_actions.contains(&"click"));
    assert!(agent_actions.contains(&"wait"));
    assert_eq!(agent_actions.last(), Some(&"idle"));
    let valid = [
        "idle", "move", "click", "hover", "type", "drag", "wait", "blocked",
    ];
    for state in history.iter() {
        for agent in &state.agents {
            assert!(valid.contains(&agent.action.as_str()));
        }
    }
    drop(history);
    let json = orch.state().to_json();
    assert!(json.contains("\"action\":\"idle\""));
    assert!(orch.join().is_empty());
}

struct FixedPointer {
    bounds: Rect,
}

impl Pointer for FixedPointer {
    fn point(
        &self,
        query: &str,
        _agent: AgentId,
        _window: u64,
        _cursor: CursorState,
    ) -> Option<Rect> {
        assert_eq!(query, "Save");
        Some(self.bounds)
    }
}

#[test]
fn fast_point_command_moves_hover_without_clicking() {
    let _serial = test_lock();
    let backend = FnBackend(|_: &Request, _: &mut dyn FnMut(Token)| {
        Err(MindError::Backend("no llm".to_owned()))
    });
    let (states, history, _rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        pointer: Some(Arc::new(FixedPointer {
            bounds: Rect::new(10, 20, 40, 20),
        })),
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.register_fast_command(CommandId(1), "point", ArgSpec::Text, FastCommand::Point);
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(10, 20, 40, 20))],
    ));
    assert!(orch.fast_path_final("where is Save", 10));
    let states = history.lock().unwrap();
    assert!(states.iter().any(|state| state
        .agents
        .iter()
        .any(|agent| agent.action == AgentAction::Hover)));
    let ops = ops.lock().unwrap();
    assert!(!ops.is_empty());
    assert!(ops.iter().all(|op| op.kind == op::MOVE));
    assert!(ops.iter().any(|op| {
        (op.x - 30.0).abs() < 0.1 && (op.y - 30.0).abs() < 0.1 && op.window == 10
    }));
}

#[test]
fn slow_point_action_moves_hover_without_clicking() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["point \"Save\"", "done"]));
    let (states, history, _rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        pointer: Some(Arc::new(FixedPointer {
            bounds: Rect::new(10, 20, 40, 20),
        })),
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "where is Save".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(10, 20, 40, 20))],
    ));
    wait_state(&_rx, |state| {
        state
            .agents
            .iter()
            .any(|agent| agent.status == "done")
    });
    let history = history.lock().unwrap();
    assert!(history.iter().any(|state| state
        .agents
        .iter()
        .any(|agent| agent.action == AgentAction::Hover)));
    let ops = ops.lock().unwrap();
    assert!(!ops.is_empty());
    assert!(ops.iter().all(|op| op.kind == op::MOVE));
    assert!(ops.iter().any(|op| {
        (op.x - 30.0).abs() < 0.1 && (op.y - 30.0).abs() < 0.1 && op.window == 10
    }));
    let reports = orch.join();
    assert_eq!(reports[0].status, WorkerStatus::Done);
}

struct RecordingTool {
    calls: Mutex<Vec<(String, bool)>>,
}

impl ToolToggle for RecordingTool {
    fn tool(&self, id: &str, on: bool) {
        self.calls.lock().unwrap().push((id.to_owned(), on));
    }
}

#[test]
fn slow_tool_action_toggles_tool_and_finishes() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["tool draw on"]));
    let (states, _history, rx) = state_log();
    let (sink, ops) = input_log();
    let tool = Arc::new(RecordingTool {
        calls: Mutex::new(Vec::new()),
    });
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        tool: Some(tool.clone()),
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "let me draw".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(10, "Save", &[]));
    wait_state(&rx, |state| {
        state
            .agents
            .iter()
            .any(|agent| agent.status == "done")
    });
    assert_eq!(*tool.calls.lock().unwrap(), vec![("draw".to_owned(), true)]);
    assert!(ops.lock().unwrap().is_empty());
    let reports = orch.join();
    assert_eq!(reports[0].status, WorkerStatus::Done);
}

#[test]
fn lock_mid_batch_stops_remaining_ops() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["click #1"]));
    let (states, _, _rx) = state_log();
    let weak_slot: Arc<Mutex<Option<std::sync::Weak<Orchestrator>>>> =
        Arc::new(Mutex::new(None));
    let ops = Arc::new(Mutex::new(Vec::new()));
    let ops_clone = ops.clone();
    let slot = weak_slot.clone();
    let sink: Arc<dyn InputOpSink> = Arc::new(move |op: InputOp| {
        ops_clone.lock().unwrap().push(op);
        if let Some(orch) = slot
            .lock()
            .unwrap()
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
        {
            orch.set_locked(true);
        }
    });
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = Arc::new(test_orchestrator(backend, sink, states, config));
    *weak_slot.lock().unwrap() = Some(Arc::downgrade(&orch));
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "save".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    let deadline = Instant::now() + Duration::from_secs(5);
    while ops.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "no op emitted");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(50));
    {
        let ops = ops.lock().unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].kind, op::MOVE);
        assert!(ops.iter().all(|op| op.kind != op::BUTTON_DOWN));
    }
    orch.stop_all();
    assert_eq!(orch.join()[0].status, WorkerStatus::Stopped);
}

#[test]
fn authorization_uses_immutable_origin_and_rejects_negation_or_ambiguity() {
    let _serial = test_lock();
    let scene = Scene {
        screen_text: "Delete draft".to_owned(),
        elements: vec![ElementMark {
            id: 1,
            text: "Delete".to_owned(),
        }],
    };
    let action = Action::Click { element: 1 };
    let missing = classify_with_origin(&action, &scene, None, None);
    assert!(missing.risky);
    assert!(!missing.request_authorized);
    assert!(missing.requires_confirm(true));

    for origin in [
        "don't delete the draft",
        "do not delete the draft",
        "never delete it",
        "maybe delete the draft",
        "delete the draft?",
        "whether to delete the draft",
    ] {
        let assessment = classify_with_origin(&action, &scene, Some(origin), None);
        assert!(
            !assessment.request_authorized,
            "expected unauthorized: {origin:?}"
        );
        assert!(assessment.requires_confirm(true), "{origin:?}");
    }
    let allowed = classify_with_origin(&action, &scene, Some("delete the draft"), None);
    assert!(allowed.request_authorized);
    assert!(!allowed.requires_confirm(true));

    let backend = Arc::new(FnBackend(|req: &Request, sink: &mut dyn FnMut(Token)| {
        if req.system == PLAN_SYSTEM_PROMPT {
            reply("worker 10 delete the draft\n", sink);
        } else {
            reply("click #1", sink);
        }
        Ok(usage())
    }));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.set_autonomous(true);
    orch.submit("don't delete the draft", &[10]);
    orch.observe(observation(
        10,
        "Delete",
        &[("Delete", Rect::new(0, 0, 20, 20))],
    ));
    let pending = wait_state(&rx, |state| state.confirm.is_some());
    assert!(ops.lock().unwrap().is_empty());
    let id = pending.confirm.unwrap().id;
    assert!(orch.confirm(&id, false));
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::Denied);
    assert!(ops.lock().unwrap().is_empty());
}

#[test]
fn worker_re_resolves_moved_target_before_emit() {
    let _serial = test_lock();
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = FnBackend({
        let entered = entered.clone();
        let release = release.clone();
        let calls = calls.clone();
        move |_: &Request, sink: &mut dyn FnMut(Token)| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                entered.wait();
                release.wait();
                reply("click #1", sink);
            } else {
                reply("done", sink);
            }
            Ok(usage())
        }
    });
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "save".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    entered.wait();
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(100, 50, 20, 20))],
    ));
    release.wait();
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "verifying"
    });
    {
        let ops = ops.lock().unwrap();
        let first_move = ops.iter().find(|op| op.kind == op::MOVE).unwrap();
        assert_eq!(first_move.x, 110.0);
        assert_eq!(first_move.y, 60.0);
    }
    orch.observe(observation(
        10,
        "Saved",
        &[("Saved", Rect::new(100, 50, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    assert_eq!(orch.join()[0].status, WorkerStatus::Done);
}

#[test]
fn worker_replans_when_target_gone_or_changed() {
    let _serial = test_lock();
    let cases = [
        observation(10, "Gone", &[]),
        observation_kinds(
            10,
            "Save",
            &[("Save", Rect::new(0, 0, 20, 20), ElementKind::Field)],
        ),
    ];
    for latest in cases {
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let calls = Arc::new(AtomicUsize::new(0));
        let backend = FnBackend({
            let entered = entered.clone();
            let release = release.clone();
            let calls = calls.clone();
            move |_: &Request, sink: &mut dyn FnMut(Token)| {
                if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    entered.wait();
                    release.wait();
                    reply("click #1", sink);
                } else {
                    reply("done", sink);
                }
                Ok(usage())
            }
        });
        let (states, _, rx) = state_log();
        let (sink, ops) = input_log();
        let config = Config {
            motion: lupa_hands::motion::Preset::Instant,
            ..Config::default()
        };
        let orch = test_orchestrator(Arc::new(backend), sink, states, config);
        orch.start_plan(Plan {
            workers: vec![WorkerPlan {
                request: "save".to_owned(),
                window: 10,
            }],
        });
        orch.observe(observation(
            10,
            "Save",
            &[("Save", Rect::new(0, 0, 20, 20))],
        ));
        entered.wait();
        orch.observe(latest);
        release.wait();
        wait_state(&rx, |state| {
            !state.agents.is_empty() && state.agents[0].status == "done"
        });
        assert_eq!(orch.join()[0].status, WorkerStatus::Done);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(ops.lock().unwrap().is_empty());
    }
}

#[test]
fn confirm_class_target_move_requires_reconfirmation() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["click #1", "done"]));
    let (states, _, rx) = state_log();
    let (sink, ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, sink, states, config);
    orch.start_plan_with_origin(
        Plan {
            workers: vec![WorkerPlan {
                request: "delete the draft".to_owned(),
                window: 10,
            }],
        },
        Some("delete the draft".to_owned()),
    );
    orch.observe(observation(
        10,
        "Delete",
        &[("Delete", Rect::new(0, 0, 20, 20))],
    ));
    let first = wait_state(&rx, |state| state.confirm.is_some())
        .confirm
        .unwrap()
        .id;
    orch.observe(observation(
        10,
        "Delete",
        &[("Delete", Rect::new(100, 100, 20, 20))],
    ));
    assert!(orch.confirm(&first, true));
    let second = wait_state(&rx, |state| {
        state
            .confirm
            .as_ref()
            .is_some_and(|confirm| confirm.id != first)
    })
    .confirm
    .unwrap()
    .id;
    assert!(ops.lock().unwrap().is_empty());
    assert!(orch.confirm(&second, true));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "verifying"
    });
    {
        let ops = ops.lock().unwrap();
        let first_move = ops.iter().find(|op| op.kind == op::MOVE).unwrap();
        assert_eq!(first_move.x, 110.0);
        assert_eq!(first_move.y, 110.0);
    }
    orch.observe(observation(
        10,
        "Deleted",
        &[("Deleted", Rect::new(100, 100, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    assert_eq!(orch.join()[0].status, WorkerStatus::Done);
}

#[test]
fn worker_propagates_input_delivery_errors() {
    let _serial = test_lock();
    let backend = Arc::new(QueuedBackend::new(&["click #1"]));
    let (states, _, _rx) = state_log();
    let input = Arc::new(FailingInput {
        attempts: AtomicUsize::new(0),
    });
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(backend, input.clone(), states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "save".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    let report = orch.join().pop().unwrap();
    assert_eq!(report.status, WorkerStatus::Error);
    assert!(input.attempts.load(Ordering::SeqCst) >= 1);
    assert!(
        orch.state().agents[0]
            .status
            .contains("delivery failed")
    );
}

#[test]
fn worker_verifies_only_after_post_dispatch_generation() {
    let _serial = test_lock();
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = FnBackend({
        let entered = entered.clone();
        let release = release.clone();
        let calls = calls.clone();
        move |_: &Request, sink: &mut dyn FnMut(Token)| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                entered.wait();
                release.wait();
                reply("click #1", sink);
            } else {
                reply("done", sink);
            }
            Ok(usage())
        }
    });
    let (states, _, rx) = state_log();
    let (sink, _ops) = input_log();
    let config = Config {
        motion: lupa_hands::motion::Preset::Instant,
        ..Config::default()
    };
    let orch = test_orchestrator(Arc::new(backend), sink, states, config);
    orch.start_plan(Plan {
        workers: vec![WorkerPlan {
            request: "save".to_owned(),
            window: 10,
        }],
    });
    orch.observe(observation(
        10,
        "Save",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    entered.wait();
    orch.observe(observation(
        10,
        "Pre-dispatch",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    release.wait();
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "verifying"
    });
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(orch.state().agents[0].status, "verifying");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    orch.observe(observation(
        10,
        "Saved",
        &[("Save", Rect::new(0, 0, 20, 20))],
    ));
    wait_state(&rx, |state| {
        !state.agents.is_empty() && state.agents[0].status == "done"
    });
    assert_eq!(orch.join()[0].status, WorkerStatus::Done);
}

#[test]
fn fast_early_moves_to_new_bounds_when_target_moved() {
    let _serial = test_lock();
    let (orch, ops, _rx, _calls) = early_fixture();
    assert!(orch.fast_path("click sear"));
    ops.lock().unwrap().clear();
    orch.observe(observation(
        10,
        "Search",
        &[("Search", Rect::new(100, 50, 20, 20))],
    ));
    assert!(orch.fast_path("click search"));
    {
        let ops = ops.lock().unwrap();
        let first_move = ops.iter().find(|op| op.kind == op::MOVE).unwrap();
        assert_eq!(first_move.x, 110.0);
        assert_eq!(first_move.y, 60.0);
        assert!(ops.iter().any(|op| op.kind == op::BUTTON_DOWN));
    }
    assert_eq!(orch.state().agents.len(), 1);
}

#[test]
fn fast_confirm_target_move_requires_reconfirmation() {
    let _serial = test_lock();
    let (orch, ops, rx, _calls) = early_fixture();
    assert!(orch.fast_path("click delete account"));
    let first = wait_state(&rx, |state| state.confirm.is_some())
        .confirm
        .unwrap()
        .id;
    orch.observe(observation(
        10,
        "Search Send Settings Delete Account",
        &[
            ("Search", Rect::new(0, 0, 20, 20)),
            ("Send", Rect::new(0, 40, 20, 20)),
            ("Settings", Rect::new(0, 80, 20, 20)),
            ("Delete Account", Rect::new(0, 200, 20, 20)),
        ],
    ));
    assert!(orch.confirm(&first, true));
    let second = wait_state(&rx, |state| {
        state
            .confirm
            .as_ref()
            .is_some_and(|confirm| confirm.id != first)
    })
    .confirm
    .unwrap()
    .id;
    assert!(ops.lock().unwrap().is_empty());
    assert!(orch.confirm(&second, true));
    {
        let ops = ops.lock().unwrap();
        let first_move = ops.iter().find(|op| op.kind == op::MOVE).unwrap();
        assert_eq!(first_move.x, 10.0);
        assert_eq!(first_move.y, 210.0);
    }
    assert!(orch.join().is_empty());
}

#[test]
fn describe_action_has_readable_labels() {
    let _serial = test_lock();
    let scene = Scene {
        screen_text: String::new(),
        elements: vec![ElementMark {
            id: 3,
            text: "Send".to_owned(),
        }],
    };
    assert_eq!(
        describe_action(&Action::Click { element: 3 }, &scene),
        "click #3 \"Send\""
    );
    assert_eq!(
        describe_action(
            &Action::Type {
                element: 3,
                text: "hi".to_owned(),
            },
            &scene,
        ),
        "type #3 \"hi\""
    );
    let long = "x".repeat(400);
    let described = describe_action(&Action::Say { text: long.clone() }, &scene);
    assert!(described.len() <= 120);
    assert!(described.ends_with("..."));
}

#[test]
fn daemon_confirm_description_uses_catalog_summary_and_values() {
    let catalog = lupa_mind::DaemonCatalog::parse_json(
        r#"{"catalog": [
            {"name": "notifications.dismissAll", "summary": "Dismiss every notification", "args": {"dismissAll": "boolean"}, "safety": "confirm"},
            {"name": "disk.delete", "summary": "Delete a path permanently", "args": {"path": "string"}, "safety": "confirm"},
            {"name": "network.dns", "summary": "Set DNS", "args": {"server": "string"}, "safety": "confirm"}
        ]}"#,
    )
    .unwrap();
    let scene = Scene::default();
    assert_eq!(
        describe_action_with_catalog(
            &Action::Daemon {
                name: "notifications.dismissAll".to_owned(),
                args: r#"{"dismissAll":true}"#.to_owned(),
            },
            &scene,
            Some(&catalog),
        ),
        "Dismiss every notification?"
    );
    assert_eq!(
        describe_action_with_catalog(
            &Action::Daemon {
                name: "disk.delete".to_owned(),
                args: r#"{"path":"/tmp/x"}"#.to_owned(),
            },
            &scene,
            Some(&catalog),
        ),
        "Delete a path permanently: /tmp/x?"
    );
    assert_eq!(
        describe_action_with_catalog(
            &Action::Daemon {
                name: "network.dns".to_owned(),
                args: r#"{"server":"1.1.1.1"}"#.to_owned(),
            },
            &scene,
            Some(&catalog),
        ),
        "Set DNS: 1.1.1.1?"
    );
}
