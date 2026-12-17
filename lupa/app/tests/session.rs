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
use lupa_engine::FeedbackEvent as EngineFeedback;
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
    fn complete(
        &self,
        request: &Request,
        sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            sink(Token("worker 42 do it".to_owned()));
            Ok(Usage {
                input_tokens: 1,
                output_tokens: 1,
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
    fn complete(
        &self,
        request: &Request,
        sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            sink(Token("worker 42 do the task".to_owned()));
        } else {
            sink(Token("click #1".to_owned()));
        }
        Ok(Usage {
            input_tokens: 1,
            output_tokens: 1,
        })
    }
}

struct SayBackend {
    calls: Arc<AtomicUsize>,
}

impl Backend for SayBackend {
    fn complete(
        &self,
        request: &Request,
        sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            sink(Token("worker 42 say hi".to_owned()));
        } else {
            sink(Token("say \"hello worker\"".to_owned()));
        }
        Ok(Usage {
            input_tokens: 1,
            output_tokens: 1,
        })
    }
}

fn window_spec(id: u64) -> WindowSpec {
    WindowSpec {
        id,
        pid: 0,
        title: String::new(),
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
        let value = receiver.recv_timeout(remaining).expect("daemon log timeout");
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
        "speaking",
        "levels",
        "ttsLevels",
        "transcript",
        "partial",
        "agents",
        "target",
        "strokes",
        "confirm",
        "autonomous",
        "commands",
        "omni",
    ] {
        assert!(object.contains_key(key), "missing state key {key}");
    }
    assert_eq!(state["running"], Value::Bool(true));
    assert_eq!(state["listening"].as_bool(), Some(false));
    assert_eq!(state["speaking"].as_bool(), Some(false));
    assert_eq!(state["levels"].as_array().map(Vec::len), Some(5));
    assert_eq!(state["ttsLevels"].as_array().map(Vec::len), Some(5));
    assert!(state["transcript"].is_string());
    assert!(state["partial"].is_string());
    assert!(state["agents"].is_array());
    assert!(state["target"].is_object());
    assert!(state["target"]["window"].is_string());
    assert!(state["target"]["agent"].is_string());
    assert!(state["strokes"].is_array());
    assert!(state["confirm"].is_null() || state["confirm"].is_object());
    assert!(state["autonomous"].is_boolean());
    assert!(state["commands"].is_array());
}

#[test]
fn fast_path_mcp_and_state_contract() {
    let plugin = FakePlugin::start("plugin-fast");
    let daemon = FakeDaemon::start("daemon-fast");
    let engine = FakeEngine::start("engine-fast");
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
    let commands = state["commands"].as_array().unwrap();
    assert_eq!(commands.len(), 3);
    let click = commands.iter().find(|c| c["id"] == "click").unwrap();
    assert_eq!(click["phrases"], json!(["click"]));
    assert_eq!(click["arg"], "target");
    assert_eq!(click["risky"], false);
    let press = commands.iter().find(|c| c["id"] == "press").unwrap();
    assert_eq!(press["phrases"], json!(["press"]));
    assert_eq!(press["arg"], "number");
    assert_eq!(press["risky"], false);
    let type_cmd = commands.iter().find(|c| c["id"] == "type").unwrap();
    assert_eq!(type_cmd["phrases"], json!(["type", "write", "enter", "say"]));
    assert_eq!(type_cmd["arg"], "text");
    assert_eq!(type_cmd["risky"], false);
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
        value
            .pointer("/call/method")
            .and_then(Value::as_str)
            == Some("cursor")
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
    assert_eq!(say.pointer("/structuredContent/ok").and_then(Value::as_bool), Some(true));
    assert!(common::wait_until(
        || engine
            .logs()
            .iter()
            .any(|entry| matches!(entry, EngineLog::Speak { text } if text == "hello there")),
        Duration::from_secs(5)
    ));
    drop(client);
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
    assert!(engine.emit(EngineFeedback::speaking_started(4)));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["speaking"] == Value::Bool(true))
    });
    assert!(engine.emit(EngineFeedback::tts_levels([0.1, 0.2, 0.3, 0.4, 0.5], 5)));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["ttsLevels"]
                .as_array()
                .and_then(|levels| levels.first())
                .and_then(Value::as_f64)
                .is_some_and(|value| (value - 0.1).abs() < 0.01)
        })
    });
    assert!(engine.emit(EngineFeedback::partial("hey", false, 0.5, 6)));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["partial"] == "hey" && args["speaking"] == Value::Bool(false)
        })
    });
    assert!(common::wait_until(
        || engine.logs().contains(&EngineLog::Cut),
        Duration::from_secs(5)
    ));
    assert!(engine.emit(EngineFeedback::speaking_done(7)));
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
    let listed = Arc::new(Mutex::new(vec![
        window_spec(1001),
        window_spec(1002),
    ]));
    let lister_list = listed.clone();
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, backend, true);
    config.window_lister = Some(Arc::new(move || lister_list.lock().unwrap().clone()));
    let app = App::start(config).unwrap();
    if !common::wait_until(
        || app.elements(1001).marks.contains("Send")
            && app.elements(1002).marks.contains("Send"),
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
                    agent["status"]
                        .as_str()
                        .is_some_and(|status| {
                            status.starts_with("error: ")
                                && status.contains("quota exceeded")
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
                agents.iter().any(|agent| {
                    agent["window"] == "42" && agent["status"] == "acting"
                })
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
                if op.kind == op::KEY_DOWN && op.window == 42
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
                if op.kind == op::KEY_DOWN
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
        state_args(value).is_some_and(|args| {
            args["listening"] == Value::Bool(true) && args["omni"] == "loaded"
        })
    });
    assert!(engine.logs().iter().any(|entry| matches!(
        entry,
        EngineLog::Warm {
            ears: true,
            omni: true,
            ..
        }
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
    assert!(engine.logs().iter().any(|entry| matches!(
        entry,
        EngineLog::OmniText { text, .. } if text.contains("Send")
    )));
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
        state_args(value).is_some_and(|args| {
            args["listening"] == Value::Bool(true) && args["omni"] == "loaded"
        })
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
    assert!(!engine
        .logs()
        .iter()
        .any(|entry| matches!(entry, EngineLog::Speak { .. })));
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn omni_reply_answer_speaks_and_stops_without_llm() {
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
        state_args(value).is_some_and(|args| {
            args["listening"] == Value::Bool(true) && args["omni"] == "loaded"
        })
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
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::Speak { text } if text == "hello from omni"
        )),
        Duration::from_secs(5)
    ));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniText { text, .. } if text == "lupa: hello from omni"
        )),
        Duration::from_secs(5)
    ));
    let speaks = engine
        .logs()
        .iter()
        .filter(|entry| matches!(entry, EngineLog::Speak { .. }))
        .count();
    assert_eq!(speaks, 1);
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
        state_args(value).is_some_and(|args| {
            args["listening"] == Value::Bool(true) && args["omni"] == "loaded"
        })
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
    assert!(!engine
        .logs()
        .iter()
        .any(|entry| matches!(entry, EngineLog::Speak { .. })));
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
        state_args(value).is_some_and(|args| {
            args["listening"] == Value::Bool(true) && args["omni"] == "loaded"
        })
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
    assert!(!engine
        .logs()
        .iter()
        .any(|entry| matches!(entry, EngineLog::Speak { .. })));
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
fn cut_cancels_omni_decode() {
    let plugin = FakePlugin::start("plugin-omni-cut");
    let daemon = FakeDaemon::start("daemon-omni-cut");
    let engine = FakeEngine::start("engine-omni-cut");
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
            text: Some("Send"),
            icon_label: None,
        }],
    );
    common::ui_command(&cmd_path, json!({ "listen": "toggle" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["listening"] == Value::Bool(true) && args["omni"] == "loaded"
        })
    });
    engine.set_omni_answer(None);
    assert!(engine.emit(EngineFeedback::final_text("delete it", 12)));
    let ask_id = {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(id) = engine.logs().iter().find_map(|entry| match entry {
                EngineLog::OmniAsk { id, question } if question.contains("delete it") => Some(*id),
                _ => None,
            }) {
                break id;
            }
            assert!(Instant::now() < deadline, "omni ask timeout");
            std::thread::yield_now();
        }
    };
    assert!(engine.emit(EngineFeedback::omni_token("tok", 13)));
    common::ui_command(&cmd_path, json!({ "stop": true }));
    assert!(common::wait_until(
        || engine.logs().contains(&EngineLog::Cut),
        Duration::from_secs(5)
    ));
    assert!(engine.emit(EngineFeedback::omni_done(true, 14)));
    assert!(engine.emit(EngineFeedback::omni_answer(ask_id, "ACT: click #1", 15)));
    log.clear();
    assert!(engine.emit(EngineFeedback::final_text("second", 16)));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniAsk { question, .. } if question.contains("second")
        )),
        Duration::from_secs(5)
    ));
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["transcript"] == "second")
    });
    let state = state_args(&state).unwrap();
    assert_eq!(state["agents"].as_array().map(Vec::len), Some(0));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert!(!engine
        .logs()
        .iter()
        .any(|entry| matches!(entry, EngineLog::Speak { .. })));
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
        let event = plugin.events.recv_timeout(remaining).expect("plugin marker timeout");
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
        let event = plugin.events.recv_timeout(remaining).expect("plugin press timeout");
        match &event {
            PluginEvent::Op { op, .. }
                if op.kind == op::BUTTON_DOWN && op.window == 42 =>
            {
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
fn worker_say_speaks_once_and_tags_omni() {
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
        state_args(value).is_some_and(|args| {
            args["listening"] == Value::Bool(true) && args["omni"] == "loaded"
        })
    });
    common::ui_command(&cmd_path, json!({ "send": "describe the weather" }));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::Speak { text } if text == "hello worker"
        )),
        Duration::from_secs(5)
    ));
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            EngineLog::OmniText { text, .. } if text == "lupa: hello worker"
        )),
        Duration::from_secs(5)
    ));
    let speaks = engine
        .logs()
        .iter()
        .filter(|entry| matches!(entry, EngineLog::Speak { .. }))
        .count();
    assert_eq!(speaks, 1);
    assert!(calls.load(Ordering::Relaxed) >= 2);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}
