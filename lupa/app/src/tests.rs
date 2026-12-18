use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lupa_core::ids::AgentId;
use lupa_core::proto::{InputOp, op};
use lupa_mind::{Backend, Error as MindError, Request, Token, Usage};
use serde_json::json;

use crate::ui;
use crate::{App, Config};

#[path = "../tests/common/mod.rs"]
mod common;

struct NoBackend;

impl Backend for NoBackend {
    fn complete(
        &self,
        _request: &Request,
        _sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        Err(MindError::Backend("none".to_owned()))
    }
}

#[test]
fn daemon_bridge_rejects_protected_commands_and_logs_name_only() {
    let plugin = common::FakePlugin::start("plugin-unit-denylist");
    let daemon = common::FakeDaemon::start("daemon-unit-denylist");
    let log_dir = common::temp_path("log-unit-denylist");
    let config = Config {
        plugin_socket: Some(plugin.path.clone()),
        daemon_socket: Some(daemon.path.clone()),
        cmd_socket: Some(common::temp_path("cmd-unit-denylist")),
        mcp_socket: Some(common::temp_path("mcp-unit-denylist")),
        backend: Some(Arc::new(NoBackend)),
        capture: false,
        audio_capture: false,
        a11y: false,
        engine_socket: Some(common::temp_path("engine-unit-denylist")),
        engine_bin: Some(PathBuf::from("/nonexistent/lupa-engine")),
        engine_timeout: Duration::from_millis(50),
        plugin_timeout: Duration::from_secs(1),
        log_dir: Some(log_dir.clone()),
        memory_path: Some(common::temp_path("memory-unit-denylist").with_extension("redb")),
        memory_embedder: Some(Arc::new(lupa_memory::HashingEmbedder::new(64))),
        ..Default::default()
    };
    let app = App::start(config).unwrap();
    let catalog = lupa_mind::DaemonCatalog::parse_json(
        r#"{"catalog": [
            {"name": "lupa.confirm", "summary": "Confirm", "args": {}, "safety": "safe"},
            {"name": "lockscreen.unlock", "summary": "Unlock", "args": {}, "safety": "safe"},
            {"name": "settings.set", "summary": "Set setting", "args": {"key": "string", "value": "string"}, "safety": "safe"},
            {"name": "audio.volume", "summary": "Set volume", "args": {"level": "number:0..1"}, "safety": "safe"}
        ]}"#,
    )
    .unwrap();
    app.shared.set_daemon_catalog(catalog);
    use lupa_agent::DaemonBridge;
    for (name, args) in [
        ("lupa.confirm", "{}"),
        ("lockscreen.unlock", "{}"),
        ("settings.set", r#"{"key":"x","value":"y"}"#),
    ] {
        let error = DaemonBridge::execute(&*app.shared, name, args).unwrap_err();
        assert!(error.contains("not allowed"), "{name}: {error}");
    }
    std::thread::sleep(Duration::from_millis(100));
    let mut calls = Vec::new();
    while let Ok(value) = daemon.calls.try_recv() {
        calls.push(value);
    }
    assert!(
        calls.iter().all(|value| {
            let call = value.get("call");
            let target = call.and_then(|call| call.get("target")).and_then(|v| v.as_str());
            let method = call.and_then(|call| call.get("method")).and_then(|v| v.as_str());
            let confirmed = target == Some("lupa") && method == Some("confirm");
            !confirmed && value.get("cmd").is_none()
        }),
        "unexpected daemon calls: {calls:?}"
    );
    DaemonBridge::execute(&*app.shared, "audio.volume", r#"{"level":0.25}"#).unwrap();
    let log = std::fs::read_to_string(log_dir.join("lupa.log")).unwrap();
    assert!(log.contains("daemon command: audio.volume"));
    assert!(!log.contains("0.25"));
    assert_eq!(
        crate::shared::redacted_args(r#"{"level":0.25,"id":1}"#),
        r#"{"id":"[redacted]","level":"[redacted]"}"#
    );
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
}

#[test]
fn input_boundary_blocks_unknown_locked_and_allows_key_release() {
    let plugin = common::FakePlugin::start("plugin-unit-gate");
    let config = Config {
        plugin_socket: Some(plugin.path.clone()),
        daemon_socket: Some(common::temp_path("daemon-unit-gate-missing")),
        cmd_socket: Some(common::temp_path("cmd-unit-gate")),
        mcp_socket: Some(common::temp_path("mcp-unit-gate")),
        backend: Some(Arc::new(NoBackend)),
        capture: false,
        audio_capture: false,
        a11y: false,
        engine_socket: Some(common::temp_path("engine-unit-gate-missing")),
        engine_bin: Some(PathBuf::from("/nonexistent/lupa-engine")),
        engine_timeout: Duration::from_millis(50),
        plugin_timeout: Duration::from_secs(1),
        log_dir: Some(common::temp_path("log-unit-gate")),
        memory_path: Some(common::temp_path("memory-unit-gate").with_extension("redb")),
        memory_embedder: Some(Arc::new(lupa_memory::HashingEmbedder::new(64))),
        ..Default::default()
    };
    let app = App::start(config).unwrap();
    let op = |kind| InputOp {
        kind,
        agent: AgentId(9),
        flags: 0,
        window: 77,
        timestamp_ns: 1,
        x: 0.0,
        y: 0.0,
        code: 42,
        reserved: 0,
        payload: [0; 24],
    };
    assert!(app.shared.emit_input(op(op::KEY_DOWN)).is_err());
    app.shared.emit_input(op(op::KEY_UP)).unwrap();
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            common::PluginEvent::Op { op, .. } if op.kind == op::KEY_UP && op.code == 42
        )
    });
    app.shared.set_input_lock(false);
    app.shared.emit_input(op(op::KEY_DOWN)).unwrap();
    app.shared.set_input_lock(true);
    assert!(app.shared.emit_input(op(op::KEY_DOWN)).is_err());
    app.shared.emit_input(op(op::KEY_UP)).unwrap();
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            common::PluginEvent::Op { op, .. } if op.kind == op::KEY_UP && op.code == 42
        )
    });
    app.stop();
    app.wait().unwrap();
    plugin.stop();
}

#[test]
fn latest_frame_revision_tracks_pixel_changes() {
    use lupa_agent::FrameSignal;
    let plugin = common::FakePlugin::start("plugin-unit-frames");
    let config = Config {
        plugin_socket: Some(plugin.path.clone()),
        daemon_socket: Some(common::temp_path("daemon-unit-frames-missing")),
        cmd_socket: Some(common::temp_path("cmd-unit-frames")),
        mcp_socket: Some(common::temp_path("mcp-unit-frames")),
        backend: Some(Arc::new(NoBackend)),
        capture: false,
        audio_capture: false,
        a11y: false,
        engine_socket: Some(common::temp_path("engine-unit-frames-missing")),
        engine_bin: Some(PathBuf::from("/nonexistent/lupa-engine")),
        engine_timeout: Duration::from_millis(50),
        plugin_timeout: Duration::from_secs(2),
        log_dir: Some(common::temp_path("log-unit-frames")),
        memory_path: Some(common::temp_path("memory-unit-frames").with_extension("redb")),
        memory_embedder: Some(Arc::new(lupa_memory::HashingEmbedder::new(64))),
        ..Default::default()
    };
    let app = App::start(config).unwrap();
    let image = lupa_eyes::Rgba::filled(2, 2, [0, 0, 0, 255]);
    app.shared.set_latest_frame(77, image.clone(), 1.0);
    let first = FrameSignal::frame_stamp(&*app.shared, 77).unwrap();
    assert_eq!(first.revision, 1);
    app.shared.set_latest_frame(77, image, 1.0);
    assert_eq!(FrameSignal::frame_stamp(&*app.shared, 77).unwrap().revision, 1);
    let mut changed = lupa_eyes::Rgba::filled(2, 2, [0, 0, 0, 255]);
    changed.data[0] = 1;
    app.shared.set_latest_frame(77, changed, 1.0);
    assert_eq!(FrameSignal::frame_stamp(&*app.shared, 77).unwrap().revision, 2);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
}

#[test]
fn ui_stop_releases_held_keys() {
    let plugin = common::FakePlugin::start("plugin-unit-held");
    let config = Config {
        plugin_socket: Some(plugin.path.clone()),
        daemon_socket: Some(common::temp_path("daemon-unit-missing")),
        cmd_socket: Some(common::temp_path("cmd-unit")),
        mcp_socket: Some(common::temp_path("mcp-unit")),
        backend: Some(Arc::new(NoBackend)),
        capture: false,
        audio_capture: false,
        a11y: false,
        engine_socket: Some(common::temp_path("engine-unit-missing")),
        engine_bin: Some(PathBuf::from("/nonexistent/lupa-engine")),
        engine_timeout: Duration::from_millis(50),
        plugin_timeout: Duration::from_secs(2),
        log_dir: Some(common::temp_path("log-unit")),
        memory_path: Some(common::temp_path("memory-unit").with_extension("redb")),
        memory_embedder: Some(Arc::new(lupa_memory::HashingEmbedder::new(64))),
        ..Default::default()
    };
    let app = App::start(config).unwrap();
    app.shared.set_input_lock(false);
    let key_down = InputOp {
        kind: op::KEY_DOWN,
        agent: AgentId(9),
        flags: 0,
        window: 77,
        timestamp_ns: 1,
        x: 0.0,
        y: 0.0,
        code: 42,
        reserved: 0,
        payload: [0; 24],
    };
    app.shared.emit_input(key_down).unwrap();
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            common::PluginEvent::Op { agent, op }
                if op.kind == op::KEY_DOWN
                    && op.code == 42
                    && op.window == 77
                    && *agent == AgentId(9)
        )
    });
    let ctx = ui::UiCtx {
        shared: app.shared.clone(),
        orchestrator: app.orchestrator.clone(),
    };
    ui::handle_command(&ctx, &json!({ "stop": true }));
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            common::PluginEvent::Op { agent, op }
                if op.kind == op::KEY_UP
                    && op.code == 42
                    && op.window == 77
                    && *agent == AgentId(9)
        )
    });
    app.stop();
    app.wait().unwrap();
    plugin.stop();
}

#[test]
fn gemma_preload_runs_in_background_and_waits_for_ready() {
    let plugin = common::FakePlugin::start("plugin-preload");
    let daemon = common::FakeDaemon::start("daemon-preload");
    let engine = common::FakeEngine::start("engine-preload");
    engine.hold_warm();
    let config = Config {
        plugin_socket: Some(plugin.path.clone()),
        daemon_socket: Some(daemon.path.clone()),
        cmd_socket: Some(common::temp_path("cmd-preload")),
        mcp_socket: Some(common::temp_path("mcp-preload")),
        backend: None,
        brain: Some("gemma".to_owned()),
        capture: false,
        audio_capture: false,
        a11y: false,
        omni: true,
        engine_socket: Some(engine.path.clone()),
        engine_timeout: Duration::from_millis(200),
        plugin_timeout: Duration::from_secs(1),
        log_dir: Some(common::temp_path("log-preload")),
        memory_path: Some(common::temp_path("memory-preload").with_extension("redb")),
        memory_embedder: Some(Arc::new(lupa_memory::HashingEmbedder::new(64))),
        ..Default::default()
    };
    let app = App::start(config).unwrap();
    assert!(common::wait_until(
        || engine.logs().iter().any(|entry| matches!(
            entry,
            common::EngineLog::Warm {
                omni: true,
                ..
            }
        )),
        Duration::from_secs(5)
    ));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let value = daemon
            .calls
            .recv_timeout(remaining)
            .expect("thinking state timeout");
        if value.pointer("/call/args/thinking") == Some(&json!(true)) {
            break;
        }
    }
    engine.set_omni_answer_with_usage(
        "click #1",
        lupa_engine::OmniUsage {
            input_tokens: 123,
            cached_tokens: 45,
            output_tokens: 6,
        },
    );
    let handle = app.shared.engine().unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (tx, rx) = std::sync::mpsc::channel();
    let ask = std::thread::spawn(move || {
        let _ = started_tx.send(());
        let result = handle.ask_gemma(
            "question",
            None,
            0.0,
            false,
            Duration::from_millis(200),
        );
        let _ = tx.send(result);
    });
    started_rx.recv().unwrap();
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "ask must wait for model ready instead of timing out during load"
    );
    engine.release_warm();
    let (answer, usage) = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("ask result")
        .expect("answer");
    assert_eq!(answer, "click #1");
    assert_eq!(
        usage,
        lupa_engine::OmniUsage {
            input_tokens: 123,
            cached_tokens: 45,
            output_tokens: 6,
        }
    );
    ask.join().unwrap();
    assert!(app.shared.engine().unwrap().omni_loaded());
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
#[ignore]
fn live_gemma_action_through_engine_backend() {
    let plugin = common::FakePlugin::start("plugin-live-gemma");
    let engine_bin = std::env::var_os("LUPA_LIVE_ENGINE_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/debug/lupa-engine")
        });
    let config = Config {
        plugin_socket: Some(plugin.path.clone()),
        daemon_socket: Some(common::temp_path("daemon-live-gemma")),
        cmd_socket: Some(common::temp_path("cmd-live-gemma")),
        mcp_socket: Some(common::temp_path("mcp-live-gemma")),
        backend: None,
        brain: None,
        capture: false,
        audio_capture: false,
        a11y: false,
        engine_socket: Some(common::temp_path("engine-live-gemma")),
        engine_bin: Some(engine_bin),
        engine_timeout: Duration::from_secs(10),
        omni: true,
        plugin_timeout: Duration::from_secs(2),
        log_dir: Some(common::temp_path("log-live-gemma")),
        memory_path: Some(common::temp_path("memory-live-gemma").with_extension("redb")),
        memory_embedder: Some(Arc::new(lupa_memory::HashingEmbedder::new(64))),
        ..Default::default()
    };
    let app = App::start(config).unwrap();
    let snapshot = lupa_eyes::a11y::A11ySnapshot::from_nodes(
        4242,
        Some(lupa_eyes::a11y::A11yTarget::new(":1.1", "/app")),
        vec![lupa_eyes::a11y::A11yNode {
            target: lupa_eyes::a11y::A11yTarget::new(":1.1", "/save"),
            parent: None,
            role: "push button".to_owned(),
            kind: lupa_eyes::ElementKind::Button,
            name: "Save".to_owned(),
            description: String::new(),
            states: vec![
                "showing".to_owned(),
                "visible".to_owned(),
                "enabled".to_owned(),
            ],
            interfaces: vec!["Action".to_owned()],
            rect: lupa_eyes::Rect::new(300, 120, 80, 30),
            text: None,
        }],
        Some((480, 320)),
        Some((0, 0)),
    );
    let mut index = lupa_eyes::ElementIndex::new();
    index.ingest_accessibility(4242, &snapshot);
    let observation = lupa_agent::observe(&index, 4242, "");
    let request = lupa_mind::build_request(&observation.scene, "click Save");
    let grammar = request.grammar.as_ref().expect("grammar");
    lupa_mind::validate_grammar(grammar.as_str()).expect("action grammar valid");
    let backend = crate::brain::EngineBackend::new(app.shared.clone());
    for attempt in 1..=2 {
        let mut output = String::new();
        let usage = backend
            .complete(&request, &mut |Token(chunk)| output.push_str(&chunk))
            .expect("gemma action");
        println!("live gemma attempt={attempt} output={output:?} usage={usage:?}");
        assert!(
            usage.input_tokens + usage.cached_tokens > 20,
            "expected real prompt token usage, got {usage:?}"
        );
        let action = lupa_mind::Action::parse(output.trim()).expect("valid action output");
        println!("live gemma action={action:?}");
    }
    app.stop();
    app.wait().unwrap();
    plugin.stop();
}

struct ChildGuard(std::process::Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct PidGuard(rustix::process::Pid);

impl Drop for PidGuard {
    fn drop(&mut self) {
        let _ = rustix::process::kill_process(self.0, rustix::process::Signal::KILL);
    }
}

#[test]
#[ignore]
fn engine_parent_spawn_helper() {
    if std::env::var_os("LUPA_TEST_ENGINE_HELPER").is_none() {
        return;
    }
    use std::os::fd::AsFd;
    let dir = PathBuf::from(std::env::var_os("LUPA_TEST_ENGINE_DIR").unwrap());
    let lock_path = PathBuf::from(std::env::var_os("LUPA_TEST_ENGINE_LOCK_FILE").unwrap());
    let lock = std::fs::File::open(lock_path).unwrap();
    rustix::io::fcntl_setfd(lock.as_fd(), rustix::io::FdFlags::empty()).unwrap();
    let stub = PathBuf::from(std::env::var_os("LUPA_TEST_ENGINE_STUB").unwrap());
    let config = Config {
        plugin_socket: Some(dir.join("plugin.sock")),
        daemon_socket: Some(dir.join("daemon.sock")),
        cmd_socket: Some(dir.join("cmd.sock")),
        mcp_socket: Some(dir.join("mcp.sock")),
        backend: Some(Arc::new(NoBackend)),
        brain: None,
        capture: false,
        audio_capture: false,
        a11y: false,
        engine_socket: Some(dir.join("engine.sock")),
        engine_bin: Some(stub),
        engine_timeout: Duration::from_secs(60),
        plugin_timeout: Duration::from_secs(1),
        log_dir: Some(dir.join("logs")),
        ..Default::default()
    };
    let _lock = lock;
    let _app = App::start(config).unwrap();
}

#[test]
fn engine_child_dies_with_parent_and_does_not_inherit_fds() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!(
        "lupa-engine-orphan-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stub = dir.join("engine-stub.sh");
    std::fs::write(
        &stub,
        "#!/bin/sh\necho $$ > \"$LUPA_TEST_ENGINE_PID_FILE\"\n{\n  for fd in /proc/$$/fd/*; do\n    target=$(readlink \"$fd\" 2>/dev/null || true)\n    echo \"$fd -> $target\"\n  done\n} > \"$LUPA_TEST_ENGINE_FD_FILE\"\n: > \"$LUPA_TEST_ENGINE_READY_FILE\"\nexec sleep 300\n",
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&stub).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&stub, permissions).unwrap();
    let pid_file = dir.join("engine.pid");
    let fd_file = dir.join("engine.fds");
    let ready_file = dir.join("engine.ready");
    let lock_file = dir.join("gpu.lock");
    std::fs::write(&lock_file, b"").unwrap();
    let helper = ChildGuard(
        std::process::Command::new(std::env::current_exe().unwrap())
            .arg("tests::engine_parent_spawn_helper")
            .arg("--exact")
            .arg("--ignored")
            .arg("--nocapture")
            .env("LUPA_TEST_ENGINE_HELPER", "1")
            .env("LUPA_TEST_ENGINE_DIR", &dir)
            .env("LUPA_TEST_ENGINE_STUB", &stub)
            .env("LUPA_TEST_ENGINE_PID_FILE", &pid_file)
            .env("LUPA_TEST_ENGINE_FD_FILE", &fd_file)
            .env("LUPA_TEST_ENGINE_READY_FILE", &ready_file)
            .env("LUPA_TEST_ENGINE_LOCK_FILE", &lock_file)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn helper"),
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !ready_file.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "engine stub did not start"
        );
        std::thread::yield_now();
    }
    let engine_pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let engine =
        PidGuard(rustix::process::Pid::from_raw(engine_pid).expect("engine pid"));
    let fd_list = std::fs::read_to_string(&fd_file).unwrap();
    assert!(
        !fd_list.contains(lock_file.to_str().unwrap()),
        "engine inherited lock fd: {fd_list}"
    );
    assert!(rustix::process::test_kill_process(engine.0).is_ok());
    let mut helper = helper;
    let _ = helper.0.kill();
    let _ = helper.0.wait();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::path::Path::new(&format!("/proc/{engine_pid}")).exists() {
        if std::time::Instant::now() >= deadline {
            panic!("engine pid {engine_pid} survived parent kill");
        }
        std::thread::yield_now();
    }
    let _ = std::fs::remove_dir_all(&dir);
}
