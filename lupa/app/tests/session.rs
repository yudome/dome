mod common;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{EngineLog, FakeDaemon, FakeEngine, FakePlugin, PluginEvent};
use lupa_app::{App, Config, WindowSpec};
use lupa_core::ids::AgentId;
use lupa_core::proto::op;
use lupa_engine::{FeedbackEvent as EngineFeedback, Placement, Placements, VramStatus};
use lupa_eyes::{Detection, ElementKind, Rect};
use lupa_hands::{FLAG_PASTE, Preset};
use lupa_mind::{Backend, Error as MindError, Request, Token, Usage};
use serde_json::{Value, json};

struct CountingBackend {
    calls: Arc<AtomicUsize>,
}

impl Backend for CountingBackend {
    fn complete(
        &self,
        _request: &Request,
        _sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Err(MindError::Backend("no model".to_owned()))
    }
}

struct ErrorBackend;

impl Backend for ErrorBackend {
    fn complete(&self, request: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            sink(Token("worker 42 do it".to_owned()));
            Ok(Usage {
                input_tokens: 1,
                output_tokens: 1,
                cached_tokens: 0,
            })
        } else {
            Err(MindError::Backend("quota exceeded".to_owned()))
        }
    }
}

struct ScriptedBackend {
    calls: Arc<AtomicUsize>,
}

impl Backend for ScriptedBackend {
    fn complete(&self, request: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            sink(Token("worker 42 do the task".to_owned()));
        } else {
            sink(Token("click #1".to_owned()));
        }
        Ok(Usage {
            input_tokens: 1,
            output_tokens: 1,
            cached_tokens: 0,
        })
    }
}

struct PlannerCaptureBackend {
    requests: Arc<Mutex<Vec<String>>>,
}

impl Backend for PlannerCaptureBackend {
    fn complete(
        &self,
        request: &Request,
        sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        if request.system.starts_with(lupa_agent::PLAN_SYSTEM_PROMPT) {
            let text = request
                .messages
                .iter()
                .map(|message| message.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            self.requests.lock().unwrap().push(text);
            sink(Token("worker 42 do it".to_owned()));
        } else {
            sink(Token("done".to_owned()));
        }
        Ok(Usage {
            input_tokens: 1,
            output_tokens: 1,
            cached_tokens: 0,
        })
    }
}

struct HoldWorkBackend {
    requests: Arc<Mutex<Vec<String>>>,
    release: Arc<(Mutex<bool>, std::sync::Condvar)>,
}

impl Backend for HoldWorkBackend {
    fn complete(
        &self,
        request: &Request,
        sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            let text = request
                .messages
                .iter()
                .map(|message| message.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            self.requests.lock().unwrap().push(text);
            sink(Token("worker 42 do it".to_owned()));
            return Ok(Usage {
                input_tokens: 1,
                output_tokens: 1,
                cached_tokens: 0,
            });
        }
        let (lock, cv) = &*self.release;
        let mut released = lock.lock().unwrap();
        while !*released {
            released = cv.wait(released).unwrap();
        }
        Err(MindError::Backend("done".to_owned()))
    }
}

struct SayBackend {
    calls: Arc<AtomicUsize>,
}

impl Backend for SayBackend {
    fn complete(&self, request: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            sink(Token("worker 42 say hi".to_owned()));
        } else {
            sink(Token("say \"hello worker\"".to_owned()));
        }
        Ok(Usage {
            input_tokens: 1,
            output_tokens: 1,
            cached_tokens: 0,
        })
    }
}

struct VisionBackend {
    images: Arc<Mutex<Vec<Option<Vec<u8>>>>>,
}

impl Backend for VisionBackend {
    fn accepts_images(&self) -> bool {
        true
    }

    fn complete(&self, request: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            sink(Token("worker 4242 do it".to_owned()));
            return Ok(Usage {
                input_tokens: 1,
                output_tokens: 1,
                cached_tokens: 0,
            });
        }
        let first = {
            let mut images = self.images.lock().unwrap();
            images.push(request.image.as_ref().map(|image| image.data.clone()));
            images.len() == 1
        };
        if first {
            sink(Token("say \"hi\"".to_owned()));
            Ok(Usage {
                input_tokens: 5,
                output_tokens: 2,
                cached_tokens: 3,
            })
        } else {
            sink(Token("done".to_owned()));
            Ok(Usage {
                input_tokens: 7,
                output_tokens: 1,
                cached_tokens: 4,
            })
        }
    }
}

struct OpenBackend;

impl Backend for OpenBackend {
    fn complete(&self, request: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            sink(Token("worker 42 open \"text editor\"".to_owned()));
        } else {
            sink(Token("open \"text editor\"".to_owned()));
        }
        Ok(Usage {
            input_tokens: 1,
            output_tokens: 1,
            cached_tokens: 0,
        })
    }
}

struct DaemonBackend {
    action: &'static str,
    plans: Arc<Mutex<Vec<String>>>,
    workers: Arc<Mutex<Vec<String>>>,
}

impl Backend for DaemonBackend {
    fn complete(&self, request: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        if request.system.starts_with(lupa_agent::PLAN_SYSTEM_PROMPT) {
            self.plans.lock().unwrap().push(request.system.clone());
            sink(Token("worker 42 do it".to_owned()));
        } else {
            self.workers.lock().unwrap().push(request.system.clone());
            sink(Token(self.action.to_owned()));
        }
        Ok(Usage {
            input_tokens: 1,
            output_tokens: 1,
            cached_tokens: 0,
        })
    }
}

fn daemon_catalog_message() -> Value {
    json!({
        "catalog": [
            {
                "name": "audio.volume",
                "summary": "Set a node volume",
                "args": {"id": "integer", "level": "number:0..1"},
                "safety": "safe"
            },
            {
                "name": "disk.delete",
                "summary": "Delete a path permanently",
                "args": {"path": "string"},
                "safety": "confirm"
            }
        ]
    })
}

fn window_spec(id: u64) -> WindowSpec {
    WindowSpec {
        id,
        pid: 0,
        title: String::new(),
        app: String::new(),
        origin: (0, 0),
        size: (800, 600),
    }
}

fn base_config(
    plugin: &Path,
    daemon: &Path,
    engine: &Path,
    backend: Arc<dyn Backend + Send + Sync>,
    capture: bool,
) -> Config {
    let orchestrator = lupa_agent::Config {
        motion: Preset::Instant,
        verify_timeout_ms: 5000,
        ..Default::default()
    };
    Config {
        plugin_socket: Some(plugin.to_path_buf()),
        daemon_socket: Some(daemon.to_path_buf()),
        engine_socket: Some(engine.to_path_buf()),
        cmd_socket: Some(common::temp_path("cmd")),
        mcp_socket: Some(common::temp_path("mcp")),
        backend: Some(backend),
        capture,
        audio_capture: false,
        plugin_timeout: Duration::from_secs(2),
        engine_timeout: Duration::from_secs(2),
        log_dir: Some(common::temp_path("logs")),
        omni: false,
        a11y: false,
        memory_path: Some(common::temp_path("memory").with_extension("redb")),
        memory_embedder: Some(Arc::new(lupa_memory::HashingEmbedder::new(64))),
        orchestrator,
        ..Default::default()
    }
}

fn wait_logged(
    receiver: &Receiver<Value>,
    log: &mut Vec<Value>,
    timeout: Duration,
    predicate: impl Fn(&Value) -> bool,
) -> Value {
    if let Some(found) = log.iter().find(|value| predicate(value)) {
        return found.clone();
    }
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("daemon log timeout");
        let value = receiver
            .recv_timeout(remaining)
            .expect("daemon log timeout");
        log.push(value);
        let last = log.last().unwrap();
        if predicate(last) {
            return last.clone();
        }
    }
}

fn state_args(value: &Value) -> Option<Value> {
    let call = value.get("call")?;
    if call.get("target").and_then(Value::as_str) != Some("lupa") {
        return None;
    }
    if call.get("method").and_then(Value::as_str) != Some("state") {
        return None;
    }
    call.get("args").cloned()
}

fn assert_state_contract(state: &Value) {
    let object = state.as_object().expect("state object");
    for key in [
        "running",
        "listening",
        "levels",
        "transcript",
        "partial",
        "agents",
        "target",
        "tools",
        "thinking",
        "strokes",
        "confirm",
        "autonomous",
        "commands",
        "omni",
        "placements",
        "vram",
        "bubbles",
    ] {
        assert!(object.contains_key(key), "missing state key {key}");
    }
    assert_eq!(state["running"], Value::Bool(true));
    assert_eq!(state["listening"].as_bool(), Some(false));
    assert_eq!(state["levels"].as_array().map(Vec::len), Some(5));
    assert!(state["transcript"].is_string());
    assert!(state["partial"].is_string());
    assert!(state["agents"].is_array());
    for agent in state["agents"].as_array().unwrap() {
        assert!(
            matches!(
                agent["action"].as_str(),
                Some("idle" | "move" | "click" | "hover" | "type" | "drag" | "wait" | "blocked")
            ),
            "invalid agent action: {agent}"
        );
        assert!(agent["steps"].is_u64(), "missing agent steps: {agent}");
        assert!(
            agent["tokens"]["input"].is_u64()
                && agent["tokens"]["output"].is_u64()
                && agent["tokens"]["cached"].is_u64(),
            "missing agent tokens: {agent}"
        );
    }
    assert!(state["target"].is_object());
    assert!(state["target"]["window"].is_string());
    assert!(state["target"]["agent"].is_string());
    assert!(state["tools"].is_array());
    assert!(state["thinking"].is_boolean());
    assert!(state["strokes"].is_array());
    assert!(state["confirm"].is_null() || state["confirm"].is_object());
    assert!(state["autonomous"].is_boolean());
    assert!(state["commands"].is_array());
    assert!(state["bubbles"].is_array());
}

#[test]
fn levels_publish_while_idle_and_suppress_silence() {
    let plugin = FakePlugin::start("plugin-levels");
    let daemon = FakeDaemon::start("daemon-levels");
    let engine = FakeEngine::start("engine-levels");
    let calls = Arc::new(AtomicUsize::new(0));
    let config = base_config(
        &plugin.path,
        &daemon.path,
        &engine.path,
        Arc::new(CountingBackend { calls }),
        false,
    );
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["listening"] == Value::Bool(false))
    });
    let loud = [0.25, 0.5, 0.75, 0.5, 0.25];
    assert!(engine.emit(EngineFeedback::levels(loud, 1_000_000_000)));
    let active = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["listening"] == Value::Bool(false)
                && args["levels"][0].as_f64().is_some_and(|level| (level - 0.25).abs() < 1e-3)
        })
    });
    let levels = state_args(&active).unwrap()["levels"].clone();
    assert_eq!(levels.as_array().unwrap().len(), 5);
    assert!((levels[2].as_f64().unwrap() - 0.75).abs() < 1e-3);
    log.clear();
    let next = [0.1, 0.2, 0.3, 0.4, 0.5];
    assert!(engine.emit(EngineFeedback::levels([0.9; 5], 1_010_000_000)));
    assert!(engine.emit(EngineFeedback::levels(next, 1_040_000_000)));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["levels"][0].as_f64().is_some_and(|level| (level - 0.1).abs() < 1e-3)
        })
    });
    assert!(
        log.iter().all(|value| {
            state_args(value).is_none_or(|args| {
                !args["levels"].as_array().is_some_and(|levels| {
                    levels
                        .iter()
                        .any(|level| level.as_f64().is_some_and(|value| (value - 0.9).abs() < 1e-3))
                })
            })
        }),
        "suppressed rate-limited levels were published: {log:?}"
    );
    log.clear();
    let quiet = [0.004, 0.0, 0.0, 0.0, 0.0];
    assert!(engine.emit(EngineFeedback::levels(quiet, 2_000_000_000)));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["levels"][0]
                .as_f64()
                .is_some_and(|level| (level - 0.004).abs() < 1e-4)
        })
    });
    log.clear();
    for step in 1..=3 {
        assert!(engine.emit(EngineFeedback::levels(
            [0.0; 5],
            2_000_000_000 + step * 40_000_000
        )));
    }
    assert!(engine.emit(EngineFeedback::levels(loud, 2_240_000_000)));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["levels"][0].as_f64().is_some_and(|level| (level - 0.25).abs() < 1e-3)
        })
    });
    assert!(
        log.iter().all(|value| {
            state_args(value).is_none_or(|args| {
                !args["levels"]
                    .as_array()
                    .is_some_and(|levels| levels.iter().all(|level| level == 0.0))
            })
        }),
        "silent repeat levels were published: {log:?}"
    );
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn continuous_listen_runs_requests_until_off() {
    let plugin = FakePlugin::start("plugin-session");
    let daemon = FakeDaemon::start("daemon-session");
    let engine = FakeEngine::start("engine-session");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let release = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let backend = Arc::new(HoldWorkBackend {
        requests: requests.clone(),
        release: release.clone(),
    });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    common::ui_command(&cmd_path, json!({ "listen": "toggle" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["listening"] == Value::Bool(true))
    });
    app.ingest(42, &[Rect::new(0, 0, 400, 400)], &[]);
    assert!(engine.emit(EngineFeedback::final_text("first request", 1)));
    assert!(common::wait_until(
        || requests.lock().unwrap().len() == 1,
        Duration::from_secs(5)
    ));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["thinking"] == Value::Bool(true))
    });
    assert!(engine.emit(EngineFeedback::final_text("second request", 2)));
    assert!(common::wait_until(
        || requests.lock().unwrap().len() == 2,
        Duration::from_secs(5)
    ));
    {
        let recorded = requests.lock().unwrap();
        assert!(recorded[0].contains("first request"));
        assert!(recorded[1].contains("second request"));
    }
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["listening"] == Value::Bool(true) && args["transcript"] == "second request"
        })
    });
    *release.0.lock().unwrap() = true;
    release.1.notify_all();
    log.clear();
    common::ui_command(&cmd_path, json!({ "listen": "off" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["listening"] == Value::Bool(false))
    });
    assert!(engine.logs().iter().any(|entry| matches!(
        entry,
        EngineLog::Listen { mode, down: false } if mode == "off"
    )));
    assert!(engine.emit(EngineFeedback::final_text("after off", 3)));
    std::thread::sleep(Duration::from_millis(120));
    assert_eq!(requests.lock().unwrap().len(), 2);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn fast_path_mcp_and_state_contract() {
    let plugin = FakePlugin::start("plugin-fast");
    let daemon = FakeDaemon::start("daemon-fast");
    let engine = FakeEngine::start("engine-fast");
    engine.set_placements(Placements {
        wake: Placement::Cpu,
        vad: Placement::Cpu,
        stt: Placement::Cpu,
        eot: Placement::Cpu,
        ocr: Placement::Gpu,
        embed: Placement::Cpu,
        detector: Placement::Gpu,
        omni: Placement::Gpu,
    });
    engine.set_vram(VramStatus {
        budget_mb: 8192,
        used_mb: 4096,
        free_mb: 4096,
        available_mb: 3584,
        device_free_mb: Some(2048),
    });
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let mcp_path = config.mcp_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    let initial = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args.get("commands").is_some())
    });
    let state = state_args(&initial).unwrap();
    assert_state_contract(&state);
    assert_eq!(state["placements"]["wake"], "cpu");
    assert_eq!(state["placements"]["omni"], "gpu");
    assert_eq!(state["vram"]["budget_mb"], 8192);
    assert_eq!(state["vram"]["used_mb"], 4096);
    assert_eq!(state["vram"]["free_mb"], 4096);
    assert_eq!(state["vram"]["available_mb"], 3584);
    assert_eq!(state["vram"]["device_free_mb"], 2048);
    let commands = state["commands"].as_array().unwrap();
    assert_eq!(commands.len(), 15);
    for key in [
        "open",
        "workspace",
        "scroll",
        "play",
        "next",
        "previous",
        "mute",
        "unmute",
        "volume-up",
        "volume-down",
    ] {
        assert!(
            commands.iter().any(|command| command["id"] == key),
            "missing fast command {key}"
        );
    }
    let click = commands.iter().find(|c| c["id"] == "click").unwrap();
    assert_eq!(click["phrases"], json!(["click"]));
    assert_eq!(click["arg"], "target");
    assert_eq!(click["risky"], false);
    let press = commands.iter().find(|c| c["id"] == "press").unwrap();
    assert_eq!(press["phrases"], json!(["press"]));
    assert_eq!(press["arg"], "number");
    assert_eq!(press["risky"], false);
    let type_cmd = commands.iter().find(|c| c["id"] == "type").unwrap();
    assert_eq!(
        type_cmd["phrases"],
        json!(["type", "write", "enter", "say"])
    );
    assert_eq!(type_cmd["arg"], "text");
    assert_eq!(type_cmd["risky"], false);
    let point = commands.iter().find(|c| c["id"] == "point").unwrap();
    assert_eq!(
        point["phrases"],
        json!(["where is", "show me", "draw", "circle", "point to", "point at"])
    );
    assert_eq!(point["arg"], "text");
    assert_eq!(point["risky"], false);
    let draw = commands.iter().find(|c| c["id"] == "draw").unwrap();
    assert_eq!(draw["label"], "Draw");
    assert_eq!(draw["phrases"], json!(["let me draw", "stop drawing"]));
    assert_eq!(draw["arg"], "none");
    assert_eq!(draw["risky"], false);
    assert_eq!(draw["tool"], true);
    assert_eq!(draw["icon"], "nf-md-pencil");
    let tools = state["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(
        tools[0],
        json!({"id": "draw", "label": "Draw", "icon": "nf-md-pencil", "active": false})
    );
    app.ingest(
        42,
        &[Rect::new(0, 0, 400, 400)],
        &[Detection {
            rect: Rect::new(10, 10, 40, 20),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Send"),
            icon_label: None,
        }],
    );
    common::ui_command(&cmd_path, json!({ "autonomy": true }));
    let autonomy_state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["autonomous"] == Value::Bool(true))
    });
    let autonomy_args = state_args(&autonomy_state).unwrap();
    assert!(!autonomy_args.as_object().unwrap().contains_key("commands"));
    common::ui_command(&cmd_path, json!({ "send": "click Send" }));
    let event = common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { agent, op }
                if op.kind == op::BUTTON_DOWN
                    && op.agent == AgentId(1)
                    && op.window == 42
                    && *agent == AgentId(1)
        )
    });
    match event {
        PluginEvent::Op { .. } => {}
        _ => panic!("expected op"),
    }
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["transcript"] == "click Send")
    });
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let cursor = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        value.pointer("/call/method").and_then(Value::as_str) == Some("cursor")
    });
    let cursors = cursor
        .pointer("/call/args/cursors")
        .and_then(Value::as_array)
        .expect("cursors array");
    assert!(!cursors.is_empty());
    assert!(cursors[0]["id"].is_string());
    assert!(cursors[0]["x"].is_number());
    assert!(cursors[0]["y"].is_number());
    assert!(cursors[0]["visible"].is_boolean());
    let mut client = lupa_mcp::Client::connect(&mcp_path).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let init = client.initialize("test").unwrap();
    let agent_id = init.pointer("/agent/id").and_then(Value::as_u64).unwrap();
    let result = client
        .call_tool(
            "lupa_act",
            json!({
                "window": 42,
                "ops": [
                    { "op": "move", "x": 30, "y": 40, "preset": "instant" },
                    { "op": "click", "button": "left" }
                ]
            }),
        )
        .unwrap();
    assert_eq!(
        result
            .pointer("/structuredContent/agent")
            .and_then(Value::as_u64),
        Some(agent_id)
    );
    assert!(
        result
            .pointer("/structuredContent/accepted")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            > 0
    );
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { agent, op }
                if op.kind == op::MOVE
                    && op.agent == AgentId(agent_id as u16)
                    && op.window == 42
                    && (op.x - 30.0).abs() < 0.01
                    && (op.y - 40.0).abs() < 0.01
                    && *agent == AgentId(agent_id as u16)
        )
    });
    let elements = client
        .call_tool("lupa_elements", json!({ "window": 42 }))
        .unwrap();
    assert!(
        elements
            .pointer("/structuredContent/marks")
            .and_then(Value::as_str)
            .is_some_and(|marks| marks.contains("Send"))
    );
    let say = client
        .call_tool("lupa_say", json!({ "text": "hello there" }))
        .unwrap();
    assert_eq!(
        say.pointer("/structuredContent/ok")
            .and_then(Value::as_bool),
        Some(true)
    );
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles.iter().any(|bubble| {
                    bubble["agent"] == 0
                        && bubble["kind"] == "say"
                        && bubble["text"] == "hello there"
                })
            })
        })
    });
    assert!(state_args(&state).is_some());
    drop(client);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn mcp_batch_rejected_while_locked() {
    let plugin = FakePlugin::start("plugin-mcp-locked");
    let daemon = FakeDaemon::start("daemon-mcp-locked");
    daemon.set_locked(true);
    let engine = FakeEngine::start("engine-mcp-locked");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend { calls });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let mcp_path = config.mcp_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut client = lupa_mcp::Client::connect(&mcp_path).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    client.initialize("locked").unwrap();
    let result = client.call_tool(
        "lupa_act",
        json!({
            "window": 42,
            "ops": [
                { "op": "move", "x": 30, "y": 40, "preset": "instant" },
                { "op": "click", "button": "left" }
            ]
        }),
    );
    assert!(result.is_err(), "expected locked batch rejection: {result:?}");
    std::thread::sleep(Duration::from_millis(100));
    while let Ok(event) = plugin.events.try_recv() {
        if let PluginEvent::Op { op, .. } = event {
            panic!("unexpected op while locked: kind={}", op.kind);
        }
    }
    drop(client);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn mcp_batch_rejected_after_lock_disconnect() {
    let plugin = FakePlugin::start("plugin-mcp-disconnect");
    let daemon = FakeDaemon::start("daemon-mcp-disconnect");
    let engine = FakeEngine::start("engine-mcp-disconnect");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend { calls });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let mcp_path = config.mcp_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut client = lupa_mcp::Client::connect(&mcp_path).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    client.initialize("disconnect").unwrap();
    client
        .call_tool(
            "lupa_act",
            json!({
                "window": 42,
                "ops": [
                    { "op": "move", "x": 30, "y": 40, "preset": "instant" }
                ]
            }),
        )
        .unwrap();
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. } if op.kind == op::MOVE && op.window == 42
        )
    });
    daemon.stop();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut rejected = false;
    while Instant::now() < deadline {
        let call = client.call_tool(
            "lupa_act",
            json!({
                "window": 42,
                "ops": [
                    { "op": "move", "x": 1, "y": 1, "preset": "instant" }
                ]
            }),
        );
        if call.is_err() {
            rejected = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(rejected, "input stayed allowed after daemon disconnect");
    drop(client);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    engine.stop();
}

#[test]
fn unmatched_fast_path_falls_through_to_planner_with_full_text() {
    let plugin = FakePlugin::start("plugin-planner-fallthrough");
    let daemon = FakeDaemon::start("daemon-planner-fallthrough");
    let engine = FakeEngine::start("engine-planner-fallthrough");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let backend = Arc::new(PlannerCaptureBackend {
        requests: requests.clone(),
    });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    app.ingest(
        42,
        &[Rect::new(0, 0, 400, 400)],
        &[Detection {
            rect: Rect::new(10, 10, 40, 20),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Settings"),
            icon_label: None,
        }],
    );
    for utterance in [
        "close settings",
        "search settings",
        "drag settings",
        "drag to settings",
        "delete settings",
        "select settings",
        "go to settings",
        "go to google.com",
        "switch to settings",
        "next",
        "previous",
        "close spotify",
        "open",
        "scroll",
        "type hello and click settings",
    ] {
        let before = requests.lock().unwrap().len();
        common::ui_command(&cmd_path, json!({ "send": utterance }));
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut captured = false;
        while Instant::now() < deadline {
            {
                let guard = requests.lock().unwrap();
                if guard
                    .iter()
                    .skip(before)
                    .any(|text| text.contains(&format!("User request: {utterance}")))
                {
                    captured = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            captured,
            "planner did not receive full text for {utterance:?}"
        );
    }
    while let Ok(event) = plugin.events.try_recv() {
        if let PluginEvent::Op { op, .. } = event {
            panic!("fast path acted on unmatched transcript: kind={}", op.kind);
        }
    }
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

fn assert_voice_daemon_calls(
    calls: &mut Vec<Value>,
    receiver: &Receiver<Value>,
    predicate: impl Fn(&Value) -> bool,
) {
    if calls.iter().any(&predicate) {
        return;
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("daemon call timeout");
        let value = receiver
            .recv_timeout(remaining)
            .expect("daemon call timeout");
        calls.push(value);
        if predicate(calls.last().unwrap()) {
            return;
        }
    }
}

#[test]
fn fast_voice_commands_dispatch_and_scroll() {
    let plugin = FakePlugin::start("plugin-voice-fast");
    let daemon = FakeDaemon::start("daemon-voice-fast");
    let engine = FakeEngine::start("engine-voice-fast");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    common::ui_command(
        &cmd_path,
        json!({
            "catalog": [
                {"name": "apps.open", "summary": "Launch an app", "args": {"open": "string"}, "safety": "safe"},
                {"name": "workspaces.focus", "summary": "Focus workspace", "args": {"focus": "integer"}, "safety": "safe"},
                {"name": "media.playPause", "summary": "Play or pause", "args": {}, "safety": "safe"},
                {"name": "media.next", "summary": "Next track", "args": {}, "safety": "safe"},
                {"name": "media.previous", "summary": "Previous track", "args": {}, "safety": "safe"},
                {"name": "audio.mute", "summary": "Mute or unmute", "args": {"id": "integer", "muted": "boolean"}, "safety": "safe"},
                {"name": "audio.step", "summary": "Nudge volume", "args": {"step": "any"}, "safety": "safe"}
            ]
        }),
    );
    std::thread::sleep(Duration::from_millis(50));
    app.ingest(
        42,
        &[Rect::new(0, 0, 400, 400)],
        &[Detection {
            rect: Rect::new(10, 10, 40, 20),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Settings"),
            icon_label: None,
        }],
    );
    let mut calls_log = Vec::new();
    #[allow(clippy::type_complexity)]
    type Check = (&'static str, fn(&Value) -> bool);
    let checks: Vec<Check> = vec![
        (
            "open firefox",
            |value: &Value| {
                value.pointer("/cmd/apps/open").and_then(Value::as_str) == Some("firefox")
            },
        ),
        (
            "workspace 2",
            |value: &Value| {
                value.pointer("/cmd/workspaces/focus").and_then(Value::as_i64) == Some(2)
            },
        ),
        (
            "volume down",
            |value: &Value| {
                value
                    .pointer("/cmd/audio/step")
                    .and_then(Value::as_f64)
                    .is_some_and(|step| (step + 0.1).abs() < 1e-6)
            },
        ),
        (
            "mute",
            |value: &Value| {
                value.pointer("/cmd/audio/mute/id").and_then(Value::as_i64) == Some(0)
                    && value.pointer("/cmd/audio/mute/muted").and_then(Value::as_bool) == Some(true)
            },
        ),
        (
            "play",
            |value: &Value| {
                value.pointer("/call/target").and_then(Value::as_str) == Some("media")
                    && value.pointer("/call/method").and_then(Value::as_str) == Some("playPause")
            },
        ),
    ];
    for (utterance, predicate) in checks {
        common::ui_command(&cmd_path, json!({ "send": utterance }));
        assert_voice_daemon_calls(&mut calls_log, &daemon.calls, predicate);
    }
    common::ui_command(&cmd_path, json!({ "send": "scroll down" }));
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { agent, op }
                if op.kind == op::SCROLL
                    && op.window == 42
                    && op.agent == AgentId(1)
                    && *agent == AgentId(1)
                    && op.x.abs() < 1e-6
                    && op.y < 0.0
        )
    });
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn slow_path_confirm_and_stop() {
    let plugin = FakePlugin::start("plugin-slow");
    let daemon = FakeDaemon::start("daemon-slow");
    let engine = FakeEngine::start("engine-slow");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(ScriptedBackend {
        calls: calls.clone(),
    });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(
        42,
        &[Rect::new(0, 0, 400, 400)],
        &[Detection {
            rect: Rect::new(10, 10, 40, 20),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Send"),
            icon_label: None,
        }],
    );
    common::ui_command(&cmd_path, json!({ "send": "do it" }));
    let confirm_state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["confirm"].is_object())
    });
    let confirm = state_args(&confirm_state).unwrap()["confirm"].clone();
    let confirm_id = confirm["id"].as_str().unwrap().to_owned();
    assert_eq!(confirm["agent"], Value::String("1".to_owned()));
    assert!(
        confirm["action"]
            .as_str()
            .is_some_and(|action| action.contains("Send"))
    );
    assert!(confirm["deadlineMs"].as_u64().is_some());
    common::ui_command(
        &cmd_path,
        json!({ "confirm": { "id": confirm_id, "yes": true } }),
    );
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if op.kind == op::BUTTON_DOWN && op.agent == AgentId(1) && op.window == 42
        )
    });
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["agents"].as_array().is_some_and(|agents| {
                agents
                    .iter()
                    .any(|agent| agent["window"] == "42" && agent["action"] == "click")
            })
        })
    });
    assert!(calls.load(Ordering::Relaxed) >= 2);
    common::ui_command(&cmd_path, json!({ "stop": true }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["agents"]
                .as_array()
                .is_some_and(|agents| agents.iter().any(|agent| agent["status"] == "stopped"))
        })
    });
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn capture_subscription_consumes_meta_and_tiles() {
    let plugin = FakePlugin::start("plugin-capture");
    let daemon = FakeDaemon::start("daemon-capture");
    let engine = FakeEngine::start("engine-capture");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend { calls });
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, true);
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Connected {
                agent,
                capture: true,
                fds: 7
            } if *agent == 0xfffe
        )
    });
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { agent, op }
                if op.kind == 10 && op.code == 3 && *agent == AgentId(0xfffe)
        )
    });
    assert!(common::wait_until(
        || app.windows().contains(&4242),
        Duration::from_secs(5)
    ));
    assert!(common::wait_until(
        || app.elements(4242).marks.contains("Send"),
        Duration::from_secs(5)
    ));
    assert!(engine.logs().iter().any(|entry| matches!(
        entry,
        EngineLog::Ocr {
            width: 100,
            height: 100,
            ..
        }
    )));
    common::ui_command(&cmd_path, json!({ "autonomy": true }));
    common::ui_command(&cmd_path, json!({ "send": "click Send" }));
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if op.kind == op::BUTTON_DOWN && op.agent == AgentId(1) && op.window == 4242
        )
    });
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn engine_events_drive_state_fast_path_listen_and_barge_in() {
    let plugin = FakePlugin::start("plugin-engine");
    let daemon = FakeDaemon::start("daemon-engine");
    let engine = FakeEngine::start("engine-events");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(
        42,
        &[Rect::new(0, 0, 400, 400)],
        &[Detection {
            rect: Rect::new(10, 10, 40, 20),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Send"),
            icon_label: None,
        }],
    );
    common::ui_command(&cmd_path, json!({ "autonomy": true }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["autonomous"] == Value::Bool(true))
    });
    log.clear();
    common::ui_command(&cmd_path, json!({ "listen": "toggle" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["listening"] == Value::Bool(true))
    });
    assert!(engine.logs().iter().any(|entry| matches!(
        entry,
        EngineLog::Listen { mode, down: false } if mode == "toggle"
    )));
    log.clear();
    common::ui_command(&cmd_path, json!({ "listen": "off" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["listening"] == Value::Bool(false))
    });
    log.clear();
    common::ui_command(&cmd_path, json!({ "ptt": true }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["listening"] == Value::Bool(true))
    });
    assert!(engine.logs().iter().any(|entry| matches!(
        entry,
        EngineLog::Listen { mode, down: true } if mode == "ptt"
    )));
    log.clear();
    common::ui_command(&cmd_path, json!({ "ptt": false }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["listening"] == Value::Bool(false))
    });
    log.clear();
    assert!(engine.emit(EngineFeedback::wake(0.9, 1)));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["listening"] == Value::Bool(true))
    });
    assert!(engine.emit(EngineFeedback::partial("click Send", true, 0.95, 2)));
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if op.kind == op::BUTTON_DOWN && op.agent == AgentId(1) && op.window == 42
        )
    });
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["partial"] == "click Send")
    });
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert!(engine.emit(EngineFeedback::final_text("do it", 3)));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["transcript"] == "do it" && args["partial"].as_str() == Some("")
        })
    });
    assert!(common::wait_until(
        || calls.load(Ordering::Relaxed) >= 1,
        Duration::from_secs(5)
    ));
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn capture_rescales_ocr_and_clicks_element_center() {
    let plugin = FakePlugin::start("plugin-scale");
    let daemon = FakeDaemon::start("daemon-scale");
    let engine = FakeEngine::start("engine-scale");
    plugin.set_capture_shape(0.5, 800, 400);
    engine.set_detection(167, 79, 41, 41);
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, true);
    config.window_lister = Some(Arc::new(|| vec![window_spec(500)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    assert!(common::wait_until(
        || app.windows().contains(&500),
        Duration::from_secs(5)
    ));
    assert!(common::wait_until(
        || app.elements(500).marks.contains("Send"),
        Duration::from_secs(5)
    ));
    let elements = app.elements(500).elements;
    assert_eq!(elements.len(), 1);
    assert_eq!(elements[0].rect, Rect::new(334, 158, 82, 82));
    assert!(engine.logs().iter().any(|entry| matches!(
        entry,
        EngineLog::Ocr {
            width: 800,
            height: 400,
            ..
        }
    )));
    common::ui_command(&cmd_path, json!({ "autonomy": true }));
    common::ui_command(&cmd_path, json!({ "send": "click Send" }));
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if op.kind == op::BUTTON_DOWN
                    && op.window == 500
                    && op.agent == AgentId(1)
                    && (op.x - 375.0).abs() < 0.6
                    && (op.y - 199.0).abs() < 0.6
        )
    });
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn capture_indexes_unfocused_windows_and_refreshes_on_focus() {
    let plugin = FakePlugin::start("plugin-windows");
    let daemon = FakeDaemon::start("daemon-windows");
    let engine = FakeEngine::start("engine-windows");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend { calls });
    let listed = Arc::new(Mutex::new(vec![window_spec(1001), window_spec(1002)]));
    let lister_list = listed.clone();
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, true);
    config.window_lister = Some(Arc::new(move || lister_list.lock().unwrap().clone()));
    let app = App::start(config).unwrap();
    if !common::wait_until(
        || app.elements(1001).marks.contains("Send") && app.elements(1002).marks.contains("Send"),
        Duration::from_secs(5),
    ) {
        panic!(
            "1001={:?} 1002={:?} windows={:?} ocr={:?}",
            app.elements(1001).marks,
            app.elements(1002).marks,
            app.windows(),
            engine.logs()
        );
    }
    assert!(app.windows().contains(&1001));
    assert!(app.windows().contains(&1002));
    listed.lock().unwrap().push(window_spec(1003));
    assert!(common::wait_until(
        || plugin.send_feedback(1002),
        Duration::from_secs(5)
    ));
    assert!(common::wait_until(
        || app.elements(1003).marks.contains("Send"),
        Duration::from_secs(5)
    ));
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn worker_error_status_includes_reason() {
    let plugin = FakePlugin::start("plugin-error");
    let daemon = FakeDaemon::start("daemon-error");
    let engine = FakeEngine::start("engine-error");
    let backend = Arc::new(ErrorBackend);
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(42, &[Rect::new(0, 0, 400, 400)], &[]);
    common::ui_command(&cmd_path, json!({ "send": "do it" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["agents"].as_array().is_some_and(|agents| {
                agents.iter().any(|agent| {
                    agent["status"].as_str().is_some_and(|status| {
                        status.starts_with("error: ") && status.contains("quota exceeded")
                    })
                })
            })
        })
    });
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn engine_listen_does_not_block_ui_commands() {
    let plugin = FakePlugin::start("plugin-listen");
    let daemon = FakeDaemon::start("daemon-listen");
    let engine = FakeEngine::start("engine-listen");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend { calls });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    engine.hold_listen();
    log.clear();
    common::ui_command(&cmd_path, json!({ "listen": "toggle" }));
    common::ui_command(&cmd_path, json!({ "autonomy": true }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(2), |value| {
        state_args(value).is_some_and(|args| args["autonomous"] == Value::Bool(true))
    });
    assert!(!log.iter().any(|value| {
        state_args(value).is_some_and(|args| args["listening"] == Value::Bool(true))
    }));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::Listen { mode, .. } if mode == "toggle"
        )),
        Duration::from_secs(5)
    ));
    engine.release_listen();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["listening"] == Value::Bool(true))
    });
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn type_fast_command_pastes_and_risky_text_confirms() {
    let plugin = FakePlugin::start("plugin-type");
    let daemon = FakeDaemon::start("daemon-type");
    let engine = FakeEngine::start("engine-type");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(
        42,
        &[Rect::new(0, 0, 400, 400)],
        &[Detection {
            rect: Rect::new(10, 10, 100, 20),
            kind: ElementKind::Field,
            score: 0.9,
            text: Some("Name"),
            icon_label: None,
        }],
    );
    common::ui_command(&cmd_path, json!({ "send": "type café hello" }));
    let expected = "café hello";
    let mut pasted = String::new();
    let mut saw_agent = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while pasted.len() < expected.len() && Instant::now() < deadline {
        let event = common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
            matches!(
                event,
                PluginEvent::Op { op, .. }
                    if op.kind == op::TEXT && op.flags & FLAG_PASTE != 0 && op.window == 42
            )
        });
        if let PluginEvent::Op { agent, op } = event {
            assert_eq!(agent, op.agent);
            saw_agent = Some(agent);
            let len = op.reserved as usize;
            pasted.push_str(std::str::from_utf8(&op.payload[..len]).unwrap());
        }
    }
    assert_eq!(pasted, expected);
    assert!(saw_agent.is_some());
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["agents"].as_array().is_some_and(|agents| {
                agents
                    .iter()
                    .any(|agent| agent["window"] == "42" && agent["status"] == "acting")
            })
        })
    });
    assert_eq!(calls.load(Ordering::Relaxed), 0);

    log.clear();
    common::ui_command(&cmd_path, json!({ "send": "type send the report" }));
    let confirm_state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["confirm"].is_object())
    });
    let confirm = state_args(&confirm_state).unwrap()["confirm"].clone();
    assert!(
        confirm["action"]
            .as_str()
            .is_some_and(|action| action.contains("type") && action.contains("send the report"))
    );
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    common::ui_command(
        &cmd_path,
        json!({ "confirm": { "id": confirm["id"], "yes": true } }),
    );
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if (op.kind == op::KEY_DOWN
                    || (op.kind == op::TEXT && op.flags & FLAG_PASTE != 0))
                    && op.window == 42
        )
    });
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn type_fast_clicks_last_field_clicked() {
    let plugin = FakePlugin::start("plugin-type-field");
    let daemon = FakeDaemon::start("daemon-type-field");
    let engine = FakeEngine::start("engine-type-field");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(
        42,
        &[Rect::new(0, 0, 400, 400)],
        &[Detection {
            rect: Rect::new(10, 10, 100, 20),
            kind: ElementKind::Field,
            score: 0.9,
            text: Some("Name"),
            icon_label: None,
        }],
    );
    common::ui_command(&cmd_path, json!({ "send": "click Name" }));
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if op.kind == op::BUTTON_DOWN
                    && op.window == 42
                    && (op.x - 60.0).abs() < 0.1
                    && (op.y - 20.0).abs() < 0.1
        )
    });
    common::ui_command(&cmd_path, json!({ "send": "type ok" }));
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { agent, op }
                if op.kind == op::MOVE
                    && *agent == op.agent
                    && op.window == 42
                    && (op.x - 60.0).abs() < 0.1
                    && (op.y - 20.0).abs() < 0.1
        )
    });
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { agent, op }
                if (op.kind == op::KEY_DOWN
                    || (op.kind == op::TEXT && op.flags & FLAG_PASTE != 0))
                    && *agent == op.agent
                    && op.window == 42
        )
    });
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn omni_context_forwards_transcript_and_rate_limits_frames() {
    let plugin = FakePlugin::start("plugin-omni-context");
    let daemon = FakeDaemon::start("daemon-omni-context");
    let engine = FakeEngine::start("engine-omni-context");
    plugin.set_capture_shape(0.5, 800, 400);
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let windows = Arc::new(Mutex::new(vec![window_spec(4242)]));
    let lister = windows.clone();
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, true);
    config.omni = true;
    config.window_lister = Some(Arc::new(move || lister.lock().unwrap().clone()));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["omni"] == "idle")
    });
    assert!(common::wait_until(
        || app.windows().contains(&4242)
            && engine
                .logs()
                .iter()
                .any(|entry| matches!(entry, EngineLog::Ocr { .. })),
        Duration::from_secs(5)
    ));
    common::ui_command(&cmd_path, json!({ "listen": "toggle" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value)
            .is_some_and(|args| args["listening"] == Value::Bool(true) && args["omni"] == "loaded")
    });
    assert!(engine.logs().iter().any(|entry| matches!(
        entry,
        EngineLog::Warm { ears: true, .. }
    )));
    assert!(engine.logs().iter().any(|entry| matches!(
        entry,
        EngineLog::Warm { omni: true, .. }
    )));
    *windows.lock().unwrap() = Vec::new();
    assert!(plugin.send_feedback(4242));
    assert!(common::wait_until(
        || engine
            .logs()
            .iter()
            .filter(|entry| matches!(entry, EngineLog::OmniFrame { .. }))
            .count()
            == 1,
        Duration::from_secs(5)
    ));
    let frame = engine
        .logs()
        .into_iter()
        .find_map(|entry| match entry {
            EngineLog::OmniFrame { width, height, .. } => Some((width, height)),
            _ => None,
        })
        .unwrap();
    assert_eq!(frame, (448, 224));
    let ocr_count = engine
        .logs()
        .iter()
        .filter(|entry| matches!(entry, EngineLog::Ocr { .. }))
        .count();
    plugin.set_capture_shape(1.0, 400, 400);
    *windows.lock().unwrap() = vec![window_spec(4243)];
    assert!(plugin.send_feedback(4243));
    assert!(common::wait_until(
        || engine
            .logs()
            .iter()
            .filter(|entry| matches!(entry, EngineLog::Ocr { .. }))
            .count()
            > ocr_count,
        Duration::from_secs(5)
    ));
    assert_eq!(
        engine
            .logs()
            .iter()
            .filter(|entry| matches!(entry, EngineLog::OmniFrame { .. }))
            .count(),
        1
    );
    assert!(engine.emit(EngineFeedback::final_text("hello screen", 77)));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniText { t_ns: 77, text } if text == "user: hello screen"
        )),
        Duration::from_secs(5)
    ));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniText { text, .. } if text.contains("Send")
        )),
        Duration::from_secs(5)
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn omni_ask_action_executes_through_orchestrator_without_llm() {
    let plugin = FakePlugin::start("plugin-omni-action");
    let daemon = FakeDaemon::start("daemon-omni-action");
    let engine = FakeEngine::start("engine-omni-action");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    config.omni = true;
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(
        42,
        &[Rect::new(0, 0, 400, 400)],
        &[Detection {
            rect: Rect::new(10, 10, 40, 20),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Info"),
            icon_label: None,
        }],
    );
    common::ui_command(&cmd_path, json!({ "listen": "toggle" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value)
            .is_some_and(|args| args["listening"] == Value::Bool(true) && args["omni"] == "loaded")
    });
    engine.set_omni_answer(Some("ACT: click #1"));
    assert!(engine.emit(EngineFeedback::final_text("press it", 10)));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniAsk { question, .. } if question.contains("press it")
        )),
        Duration::from_secs(5)
    ));
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if op.kind == op::BUTTON_DOWN
                    && op.window == 42
                    && (op.x - 30.0).abs() < 0.1
                    && (op.y - 20.0).abs() < 0.1
        )
    });
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn omni_reply_answer_bubbles_and_stops_without_llm() {
    let plugin = FakePlugin::start("plugin-omni-reply");
    let daemon = FakeDaemon::start("daemon-omni-reply");
    let engine = FakeEngine::start("engine-omni-reply");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    config.omni = true;
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(42, &[Rect::new(0, 0, 400, 400)], &[]);
    common::ui_command(&cmd_path, json!({ "listen": "toggle" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value)
            .is_some_and(|args| args["listening"] == Value::Bool(true) && args["omni"] == "loaded")
    });
    engine.set_omni_answer(Some("SAY: hello from omni"));
    assert!(engine.emit(EngineFeedback::final_text("describe the dashboard", 11)));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniAsk { question, .. } if question.contains("describe the dashboard")
        )),
        Duration::from_secs(5)
    ));
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles.iter().any(|bubble| {
                    bubble["agent"] == 0
                        && bubble["kind"] == "say"
                        && bubble["text"] == "hello from omni"
                })
            })
        })
    });
    let bubbles = state_args(&state).unwrap()["bubbles"].clone();
    assert_eq!(bubbles.as_array().unwrap().len(), 1);
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniText { text, .. } if text == "lupa: hello from omni"
        )),
        Duration::from_secs(5)
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    while let Ok(event) = plugin.events.try_recv() {
        if let PluginEvent::Op { op, .. } = event {
            assert_ne!(op.kind, op::BUTTON_DOWN);
        }
    }
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn omni_pass_uses_llm_without_speech() {
    let plugin = FakePlugin::start("plugin-omni-pass");
    let daemon = FakeDaemon::start("daemon-omni-pass");
    let engine = FakeEngine::start("engine-omni-pass");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    config.omni = true;
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(42, &[Rect::new(0, 0, 400, 400)], &[]);
    common::ui_command(&cmd_path, json!({ "listen": "toggle" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value)
            .is_some_and(|args| args["listening"] == Value::Bool(true) && args["omni"] == "loaded")
    });
    engine.set_omni_answer(Some("PASS"));
    assert!(engine.emit(EngineFeedback::final_text("purple elephant", 11)));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniAsk { question, .. } if question.contains("purple elephant")
        )),
        Duration::from_secs(5)
    ));
    assert!(common::wait_until(
        || calls.load(Ordering::Relaxed) >= 1,
        Duration::from_secs(5)
    ));
    while let Ok(event) = plugin.events.try_recv() {
        if let PluginEvent::Op { op, .. } = event {
            assert_ne!(op.kind, op::BUTTON_DOWN);
        }
    }
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn omni_timeout_uses_llm_without_speech() {
    let plugin = FakePlugin::start("plugin-omni-timeout");
    let daemon = FakeDaemon::start("daemon-omni-timeout");
    let engine = FakeEngine::start("engine-omni-timeout");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    config.omni = true;
    config.omni_timeout = Duration::from_millis(80);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(42, &[Rect::new(0, 0, 400, 400)], &[]);
    common::ui_command(&cmd_path, json!({ "listen": "toggle" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value)
            .is_some_and(|args| args["listening"] == Value::Bool(true) && args["omni"] == "loaded")
    });
    engine.set_omni_answer(None);
    assert!(engine.emit(EngineFeedback::final_text("purple elephant", 12)));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniAsk { question, .. } if question.contains("purple elephant")
        )),
        Duration::from_secs(5)
    ));
    assert!(common::wait_until(
        || calls.load(Ordering::Relaxed) >= 1,
        Duration::from_secs(5)
    ));
    while let Ok(event) = plugin.events.try_recv() {
        if let PluginEvent::Op { op, .. } = event {
            assert_ne!(op.kind, op::BUTTON_DOWN);
        }
    }
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn fast_path_partial_moves_then_final_presses() {
    let plugin = FakePlugin::start("plugin-early");
    let daemon = FakeDaemon::start("daemon-early");
    let engine = FakeEngine::start("engine-early");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let mcp_path = config.mcp_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(
        42,
        &[Rect::new(0, 0, 400, 400)],
        &[Detection {
            rect: Rect::new(10, 10, 20, 20),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Search"),
            icon_label: None,
        }],
    );
    assert!(engine.emit(EngineFeedback::wake(0.9, 0)));
    assert!(engine.emit(EngineFeedback::partial("click sea", true, 0.95, 1)));
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if op.kind == op::MOVE
                    && op.window == 42
                    && (op.x - 20.0).abs() < 0.1
                    && (op.y - 20.0).abs() < 0.1
        )
    });
    assert!(engine.emit(EngineFeedback::partial("click sear", true, 0.95, 2)));
    let mut client = lupa_mcp::Client::connect(&mcp_path).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let init = client.initialize("early-test").unwrap();
    let agent_id = init.pointer("/agent/id").and_then(Value::as_u64).unwrap();
    client
        .call_tool(
            "lupa_act",
            json!({
                "window": 42,
                "ops": [
                    { "op": "move", "x": 5, "y": 5, "preset": "instant" }
                ]
            }),
        )
        .unwrap();
    let ext = AgentId(agent_id as u16);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut before_marker = Vec::new();
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("plugin marker timeout");
        let event = plugin
            .events
            .recv_timeout(remaining)
            .expect("plugin marker timeout");
        match &event {
            PluginEvent::Op { op, .. }
                if op.kind == op::MOVE
                    && op.agent == ext
                    && op.window == 42
                    && (op.x - 5.0).abs() < 0.01
                    && (op.y - 5.0).abs() < 0.01 =>
            {
                break;
            }
            _ => before_marker.push(event),
        }
    }
    for event in before_marker {
        if let PluginEvent::Op { op, .. } = event {
            assert_eq!(op.kind, op::MOVE);
        }
    }
    assert!(engine.emit(EngineFeedback::final_text("click search", 3)));
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut before_press = Vec::new();
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("plugin press timeout");
        let event = plugin
            .events
            .recv_timeout(remaining)
            .expect("plugin press timeout");
        match &event {
            PluginEvent::Op { op, .. } if op.kind == op::BUTTON_DOWN && op.window == 42 => {
                assert_eq!(op.x, 20.0);
                assert_eq!(op.y, 20.0);
                break;
            }
            _ => before_press.push(event),
        }
    }
    for event in before_press {
        if let PluginEvent::Op { op, .. } = event {
            assert_ne!(op.kind, op::MOVE);
        }
    }
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    drop(client);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn worker_say_bubbles_once_and_tags_omni() {
    let plugin = FakePlugin::start("plugin-say");
    let daemon = FakeDaemon::start("daemon-say");
    let engine = FakeEngine::start("engine-say");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(SayBackend {
        calls: calls.clone(),
    });
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    config.omni = true;
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(42, &[Rect::new(0, 0, 400, 400)], &[]);
    common::ui_command(&cmd_path, json!({ "listen": "toggle" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value)
            .is_some_and(|args| args["listening"] == Value::Bool(true) && args["omni"] == "loaded")
    });
    common::ui_command(&cmd_path, json!({ "send": "describe the weather" }));
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles.iter().any(|bubble| {
                    bubble["agent"] == 1
                        && bubble["kind"] == "say"
                        && bubble["text"] == "hello worker"
                })
            })
        })
    });
    assert!(state_args(&state).is_some());
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniText { text, .. } if text == "lupa: hello worker"
        )),
        Duration::from_secs(5)
    ));
    assert!(calls.load(Ordering::Relaxed) >= 2);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn thinking_tracks_fake_engine_slow_ask() {
    let plugin = FakePlugin::start("plugin-thinking");
    let daemon = FakeDaemon::start("daemon-thinking");
    let engine = FakeEngine::start("engine-thinking");
    engine.hold_omni();
    engine.set_omni_answer(Some("click #1"));
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    config.backend = None;
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["thinking"] == Value::Bool(false))
    });
    app.ingest(
        42,
        &[Rect::new(0, 0, 400, 400)],
        &[Detection {
            rect: Rect::new(10, 10, 40, 20),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Info"),
            icon_label: None,
        }],
    );
    common::ui_command(&cmd_path, json!({ "send": "explain the dashboard" }));
    let asking = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["thinking"] == Value::Bool(true))
    });
    assert_eq!(state_args(&asking).unwrap()["thinking"], Value::Bool(true));
    assert!(
        common::wait_until(
            || engine
                .logs()
                .iter()
                .any(|entry| matches!(entry, EngineLog::OmniAsk { .. })),
            Duration::from_secs(5)
        )
    );
    engine.release_omni();
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if op.kind == op::BUTTON_DOWN
                    && op.window == 42
                    && (op.x - 30.0).abs() < 0.1
                    && (op.y - 20.0).abs() < 0.1
        )
    });
    log.clear();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["thinking"] == Value::Bool(false)
                && args["agents"].as_array().is_some_and(|agents| {
                    !agents.is_empty()
                        && agents
                            .iter()
                            .all(|agent| agent["status"] == Value::String("idle".to_owned()))
                })
        })
    });
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn vision_backend_gets_screen_image_for_ocr_window() {
    let plugin = FakePlugin::start("plugin-vision-image");
    let daemon = FakeDaemon::start("daemon-vision-image");
    let engine = FakeEngine::start("engine-vision-image");
    engine.set_detection(10, 10, 20, 20);
    let images = Arc::new(Mutex::new(Vec::new()));
    let backend = Arc::new(VisionBackend {
        images: images.clone(),
    });
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, true);
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    assert!(common::wait_until(
        || app.windows().contains(&4242) && app.elements(4242).marks.contains("Send"),
        Duration::from_secs(5)
    ));
    common::ui_command(&cmd_path, json!({ "send": "do it" }));
    assert!(common::wait_until(
        || !images.lock().unwrap().is_empty(),
        Duration::from_secs(5)
    ));
    {
        let images = images.lock().unwrap();
        let image = images[0].as_ref().expect("image attached");
        assert!(image.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
    }
    app.ingest(
        4242,
        &[Rect::new(0, 0, 100, 100)],
        &[Detection {
            rect: Rect::new(10, 10, 40, 20),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Send"),
            icon_label: None,
        }],
    );
    let mut log = Vec::new();
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["agents"].as_array().is_some_and(|agents| {
                agents.iter().any(|agent| {
                    agent["status"] == "done"
                        && agent["steps"] == 1
                        && agent["tokens"] == json!({"input": 12, "output": 3, "cached": 7})
                })
            })
        })
    });
    assert!(state_args(&state).is_some());
    assert_eq!(images.lock().unwrap().len(), 2);
    assert!(images.lock().unwrap()[1].is_some());
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn open_action_sends_daemon_command_and_waits_for_new_window() {
    let plugin = FakePlugin::start("plugin-open-app");
    let daemon = FakeDaemon::start("daemon-open-app");
    let engine = FakeEngine::start("engine-open-app");
    let config = base_config(
        &plugin.path,
        &daemon.path,
        &engine.path,
        Arc::new(OpenBackend),
        false,
    );
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    app.ingest(42, &[Rect::new(0, 0, 400, 400)], &[]);
    common::ui_command(&cmd_path, json!({ "send": "use the text editor" }));
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        value
            .pointer("/cmd/apps/open")
            .and_then(Value::as_str)
            == Some("text editor")
    });
    app.ingest(99, &[Rect::new(0, 0, 400, 400)], &[]);
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["agents"]
                .as_array()
                .is_some_and(|agents| agents.iter().any(|agent| agent["status"] == "done"))
        })
    });
    let args = state_args(&state).unwrap();
    let agent = args["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["steps"] == 1)
        .expect("open step");
    assert_eq!(agent["status"], "done");
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn daemon_catalog_action_runs_and_confirms() {
    let plugin = FakePlugin::start("plugin-daemon-action");
    let daemon = FakeDaemon::start("daemon-daemon-action");
    let engine = FakeEngine::start("engine-daemon-action");
    let plans = Arc::new(Mutex::new(Vec::new()));
    let workers = Arc::new(Mutex::new(Vec::new()));
    let backend = Arc::new(DaemonBackend {
        action: r#"daemon audio.volume {"id":1,"level":0.3}"#,
        plans: plans.clone(),
        workers: workers.clone(),
    });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    common::ui_command(&cmd_path, daemon_catalog_message());
    std::thread::sleep(Duration::from_millis(50));
    app.ingest(42, &[Rect::new(0, 0, 400, 400)], &[]);
    common::ui_command(&cmd_path, json!({ "send": "set volume to 30%" }));
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        value.pointer("/call/target").and_then(Value::as_str) == Some("audio")
            && value.pointer("/call/method").and_then(Value::as_str) == Some("volume")
            && value.pointer("/call/args/id").and_then(Value::as_u64) == Some(1)
            && value
                .pointer("/call/args/level")
                .and_then(Value::as_f64)
                .is_some_and(|level| (level - 0.3).abs() < 1e-6)
    });
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["agents"].as_array().is_some_and(|agents| {
                agents.iter().any(|agent| agent["status"] == "done" && agent["steps"] == 1)
            })
        })
    });
    {
        let plans = plans.lock().unwrap();
        assert_eq!(plans.len(), 1);
        assert!(plans[0].starts_with(lupa_agent::PLAN_SYSTEM_PROMPT));
        assert!(plans[0].contains("DAEMON COMMANDS"));
        assert!(plans[0].contains("audio.volume"));
    }
    {
        let workers = workers.lock().unwrap();
        assert_eq!(workers.len(), 1);
        assert_eq!(workers[0].matches("DAEMON COMMANDS").count(), 1);
        assert!(workers[0].contains("audio.volume"));
    }
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();

    let plugin = FakePlugin::start("plugin-daemon-confirm");
    let daemon = FakeDaemon::start("daemon-daemon-confirm");
    let engine = FakeEngine::start("engine-daemon-confirm");
    let plans = Arc::new(Mutex::new(Vec::new()));
    let workers = Arc::new(Mutex::new(Vec::new()));
    let backend = Arc::new(DaemonBackend {
        action: r#"daemon disk.delete {"path":"/tmp/x"}"#,
        plans,
        workers,
    });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    common::ui_command(&cmd_path, json!({ "autonomy": true }));
    common::ui_command(&cmd_path, daemon_catalog_message());
    std::thread::sleep(Duration::from_millis(50));
    app.ingest(42, &[Rect::new(0, 0, 400, 400)], &[]);
    common::ui_command(&cmd_path, json!({ "send": "delete /tmp/x" }));
    let mut log = Vec::new();
    let pending = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value)
            .and_then(|args| args["confirm"].as_object().cloned())
            .is_some()
    });
    let state = state_args(&pending).unwrap();
    assert!(
        !log.iter().any(|value| value.pointer("/cmd/disk/delete").is_some()),
        "confirm command ran before confirmation: {log:?}"
    );
    assert_eq!(
        state["confirm"]["action"].as_str(),
        Some("Delete a path permanently: /tmp/x?")
    );
    let confirm_id = state["confirm"]["id"].as_str().unwrap().to_owned();
    common::ui_command(
        &cmd_path,
        json!({ "confirm": { "id": confirm_id, "yes": true } }),
    );
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        value.pointer("/call/target").and_then(Value::as_str) == Some("disk")
            && value.pointer("/call/method").and_then(Value::as_str) == Some("delete")
            && value.pointer("/call/args/path").and_then(Value::as_str) == Some("/tmp/x")
    });
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn open_action_times_out_without_new_window() {
    let plugin = FakePlugin::start("plugin-open-timeout");
    let daemon = FakeDaemon::start("daemon-open-timeout");
    let engine = FakeEngine::start("engine-open-timeout");
    let mut config = base_config(
        &plugin.path,
        &daemon.path,
        &engine.path,
        Arc::new(OpenBackend),
        false,
    );
    config.orchestrator.open_timeout_ms = 50;
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    app.ingest(42, &[Rect::new(0, 0, 400, 400)], &[]);
    common::ui_command(&cmd_path, json!({ "send": "use the text editor" }));
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        value
            .pointer("/cmd/apps/open")
            .and_then(Value::as_str)
            == Some("text editor")
    });
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["agents"].as_array().is_some_and(|agents| {
                agents.iter().any(|agent| {
                    agent["status"]
                        .as_str()
                        .is_some_and(|status| status.starts_with("error"))
                })
            })
        })
    });
    assert!(state_args(&state).is_some());
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn engine_gemma_backend_runs_slow_path() {
    let plugin = FakePlugin::start("plugin-gemma");
    let daemon = FakeDaemon::start("daemon-gemma");
    let engine = FakeEngine::start("engine-gemma");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    config.backend = None;
    config.omni = true;
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(
        42,
        &[Rect::new(0, 0, 400, 400)],
        &[Detection {
            rect: Rect::new(10, 10, 40, 20),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Info"),
            icon_label: None,
        }],
    );
    engine.set_omni_answer(Some("click #1"));
    common::ui_command(&cmd_path, json!({ "send": "explain the dashboard" }));
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if op.kind == op::BUTTON_DOWN
                    && op.window == 42
                    && (op.x - 30.0).abs() < 0.1
                    && (op.y - 20.0).abs() < 0.1
        )
    });
    let logs = engine.logs();
    let asks: Vec<&EngineLog> = logs
        .iter()
        .filter(|entry| matches!(entry, EngineLog::OmniAsk { .. }))
        .collect();
    assert!(asks.len() >= 2);
    assert!(asks.iter().any(|entry| matches!(entry, EngineLog::OmniAsk { grammar: Some(grammar), .. } if grammar.contains("root ::= action"))));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

struct BubbleBackend;

impl Backend for BubbleBackend {
    fn complete(&self, request: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            sink(Token(
                "worker 42 bubble\nworker 43 bubble\nworker 44 bubble\nworker 45 bubble".to_owned(),
            ));
        } else {
            sink(Token("say \"worker bubble\"".to_owned()));
        }
        Ok(Usage {
            input_tokens: 1,
            output_tokens: 1,
            cached_tokens: 0,
        })
    }
}

#[test]
fn bubbles_caps_per_agent_and_monotonic_ids() {
    let plugin = FakePlugin::start("plugin-bubble-caps");
    let daemon = FakeDaemon::start("daemon-bubble-caps");
    let engine = FakeEngine::start("engine-bubble-caps");
    let backend = Arc::new(BubbleBackend);
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let mcp_path = config.mcp_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    for window in [42, 43, 44, 45] {
        app.ingest(window, &[Rect::new(0, 0, 400, 400)], &[]);
    }
    common::ui_command(&cmd_path, json!({ "send": "run the bubbles" }));
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles.len() == 3
                    && bubbles
                        .iter()
                        .all(|bubble| bubble["kind"] == "say" && bubble["text"] == "worker bubble")
            })
        })
    });
    let bubbles = state_args(&state).unwrap()["bubbles"]
        .as_array()
        .unwrap()
        .clone();
    let ids: Vec<u64> = bubbles
        .iter()
        .map(|bubble| bubble["id"].as_u64().unwrap())
        .collect();
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    let mut client = lupa_mcp::Client::connect(&mcp_path).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    client.initialize("bubble-test").unwrap();
    let long = "x".repeat(400);
    client
        .call_tool("lupa_say", json!({ "text": long }))
        .unwrap();
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles.iter().any(|bubble| {
                    bubble["agent"] == 0
                        && bubble["text"].as_str().map(|t| t.chars().count()) == Some(280)
                })
            })
        })
    });
    let args = state_args(&state).unwrap();
    let bubbles = args["bubbles"].as_array().unwrap();
    assert!(bubbles.len() <= 3);
    let long_bubble = bubbles.iter().find(|bubble| bubble["agent"] == 0).unwrap();
    let long_id = long_bubble["id"].as_u64().unwrap();
    assert!(ids.iter().all(|id| *id < long_id));
    client
        .call_tool("lupa_say", json!({ "text": "short" }))
        .unwrap();
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles
                    .iter()
                    .any(|bubble| bubble["agent"] == 0 && bubble["text"] == "short")
            })
        })
    });
    let args = state_args(&state).unwrap();
    let bubbles = args["bubbles"].as_array().unwrap();
    assert_eq!(bubbles.len(), 3);
    assert_eq!(
        bubbles.iter().filter(|bubble| bubble["agent"] == 0).count(),
        1
    );
    let short_id = bubbles.iter().find(|bubble| bubble["agent"] == 0).unwrap()["id"]
        .as_u64()
        .unwrap();
    assert!(short_id > long_id);
    drop(client);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn draw_tool_state_ink_validation_and_intents() {
    let plugin = FakePlugin::start("plugin-draw-tool");
    let daemon = FakeDaemon::start("daemon-draw-tool");
    let engine = FakeEngine::start("engine-draw-tool");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(CountingBackend {
        calls: calls.clone(),
    });
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, true);
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    config.stroke_ttl = Duration::from_secs(30);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    let initial = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["tools"].is_array())
    });
    let state = state_args(&initial).unwrap();
    assert_eq!(
        state["tools"],
        json!([{"id": "draw", "label": "Draw", "icon": "nf-md-pencil", "active": false}])
    );
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(event, PluginEvent::Connected { capture: true, .. })
    });
    common::ui_command(
        &cmd_path,
        json!({ "tool": { "id": "draw", "on": true } }),
    );
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["tools"][0]["active"] == Value::Bool(true))
    });
    common::ui_command(
        &cmd_path,
        json!({ "ink": { "points": [[10, 10], [20, 15], [30, 20]] } }),
    );
    let stroke_state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["strokes"].as_array().is_some_and(|strokes| {
                strokes.len() == 1
                    && strokes[0]["by"] == "user"
                    && strokes[0]["agent"] == ""
                    && strokes[0]["points"] == json!([[10.0, 10.0], [20.0, 15.0], [30.0, 20.0]])
            })
        })
    });
    assert!(state_args(&stroke_state).is_some());
    let many: Vec<[u32; 2]> = (0..=2048).map(|index| [index as u32 % 700, 0]).collect();
    common::ui_command(&cmd_path, json!({ "ink": { "points": many } }));
    common::ui_command(&cmd_path, json!({ "ink": { "points": [[-1, 0]] } }));
    common::ui_command(&cmd_path, json!({ "ink": { "points": [[900, 900]] } }));
    common::ui_command(
        &cmd_path,
        json!({ "tool": { "id": "draw", "on": false } }),
    );
    let off = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["tools"][0]["active"] == Value::Bool(false)
                && args["strokes"]
                    .as_array()
                    .is_some_and(|strokes| strokes.len() == 1)
        })
    });
    assert_eq!(state_args(&off).unwrap()["strokes"].as_array().unwrap().len(), 1);
    common::ui_command(&cmd_path, json!({ "send": "let me draw" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["tools"][0]["active"] == Value::Bool(true))
    });
    common::ui_command(&cmd_path, json!({ "send": "stop drawing" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["tools"][0]["active"] == Value::Bool(false))
    });
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn gemma_tool_action_toggles_draw_tool() {
    let plugin = FakePlugin::start("plugin-gemma-tool");
    let daemon = FakeDaemon::start("daemon-gemma-tool");
    let engine = FakeEngine::start("engine-gemma-tool");
    engine.set_omni_answer(Some("tool draw on"));
    let mut config = base_config(
        &plugin.path,
        &daemon.path,
        &engine.path,
        Arc::new(CountingBackend {
            calls: Arc::new(AtomicUsize::new(0)),
        }),
        false,
    );
    config.backend = None;
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["tools"].is_array())
    });
    app.ingest(42, &[Rect::new(0, 0, 400, 400)], &[]);
    common::ui_command(&cmd_path, json!({ "send": "do the thing" }));
    let active = wait_logged(&daemon.calls, &mut log, Duration::from_secs(10), |value| {
        state_args(value).is_some_and(|args| args["tools"][0]["active"] == Value::Bool(true))
    });
    assert!(state_args(&active).is_some());
    assert!(engine.logs().iter().any(|entry| matches!(
        entry,
        EngineLog::OmniAsk { grammar: Some(grammar), .. } if grammar.contains("tool")
    )));
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn user_ink_composites_frame_and_context_for_gemma() {
    let plugin = FakePlugin::start("plugin-ink-composite");
    let daemon = FakeDaemon::start("daemon-ink-composite");
    let engine = FakeEngine::start("engine-ink-composite");
    plugin.set_capture_shape(1.0, 400, 300);
    engine.set_detection(10, 10, 40, 20);
    engine.set_omni_answer(Some("done"));
    let mut config = base_config(
        &plugin.path,
        &daemon.path,
        &engine.path,
        Arc::new(CountingBackend {
            calls: Arc::new(AtomicUsize::new(0)),
        }),
        true,
    );
    config.backend = None;
    config.omni = true;
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::Ocr {
                width: 400,
                height: 300,
                ..
            }
        )) && app.elements(4242).marks.contains("Send"),
        Duration::from_secs(5)
    ));
    let mut log = Vec::new();
    common::ui_command(
        &cmd_path,
        json!({ "ink": { "points": [[20, 15], [40, 15]] } }),
    );
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["strokes"].as_array().is_some_and(|strokes| {
                strokes.len() == 1 && strokes[0]["by"] == "user"
            })
        })
    });
    common::ui_command(&cmd_path, json!({ "send": "what is this?" }));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniAsk { question, .. }
                if question.contains("User ink context") && question.contains("Send")
        )),
        Duration::from_secs(5)
    ));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniFrame { width: 400, height: 300, data, .. }
                if data.len() == 400 * 300 * 4
                    && data[(15 * 400 + 30) * 4..(15 * 400 + 30) * 4 + 4]
                        == [255, 255, 255, 255]
        )),
        Duration::from_secs(5)
    ));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["transcript"] == "what is this?"
                && args["strokes"].as_array().is_some_and(|strokes| strokes.is_empty())
        })
    });
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn worker_step_emits_rate_limited_status_bubble() {
    let plugin = FakePlugin::start("plugin-status-bubble");
    let daemon = FakeDaemon::start("daemon-status-bubble");
    let engine = FakeEngine::start("engine-status-bubble");
    let calls = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(ScriptedBackend {
        calls: calls.clone(),
    });
    let config = base_config(&plugin.path, &daemon.path, &engine.path, backend, false);
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    app.ingest(
        42,
        &[Rect::new(0, 0, 400, 400)],
        &[Detection {
            rect: Rect::new(10, 10, 40, 20),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Info"),
            icon_label: None,
        }],
    );
    common::ui_command(&cmd_path, json!({ "send": "do it" }));
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if op.kind == op::BUTTON_DOWN && op.window == 42
        )
    });
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles
                    .iter()
                    .any(|bubble| bubble["agent"] == 1 && bubble["kind"] == "status")
            })
        })
    });
    let args = state_args(&state).unwrap();
    let status_bubbles = args["bubbles"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|bubble| bubble["agent"] == 1 && bubble["kind"] == "status")
        .count();
    assert_eq!(status_bubbles, 1);
    assert!(
        args["bubbles"][0]["text"]
            .as_str()
            .is_some_and(|text| !text.is_empty())
    );
    assert!(calls.load(Ordering::Relaxed) >= 1);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}
