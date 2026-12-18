mod common;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use common::{FakeDaemon, FakeEngine, FakePlugin, PluginEvent};
use lupa_app::a11y::A11yProvider;
use lupa_app::{App, Config, WindowSpec};
use lupa_core::ids::AgentId;
use lupa_core::proto::op;
use lupa_eyes::a11y::{
    A11yEvent, A11yEventKind, A11yNode, A11ySnapshot, A11yTarget, Coverage, WindowQuery,
    node_kind,
};
use lupa_eyes::Rect;
use lupa_hands::Preset;
use lupa_mind::{Backend, Error as MindError, Request, Token, Usage};
use serde_json::{Value, json};

struct NoBackend;

impl Backend for NoBackend {
    fn complete(
        &self,
        _request: &Request,
        _sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        Err(MindError::Backend("no model".to_owned()))
    }
}

struct FakeInner {
    snapshot: A11ySnapshot,
    pending: Option<A11ySnapshot>,
}

struct FakeA11y {
    inner: Mutex<FakeInner>,
    cv: Condvar,
    hang_snapshot: AtomicBool,
    fail_activate: AtomicBool,
    fail_set_text: AtomicBool,
    activations: Mutex<Vec<A11yTarget>>,
    texts: Mutex<Vec<(A11yTarget, String)>>,
    snapshots: AtomicUsize,
    waits: AtomicUsize,
}

impl FakeA11y {
    fn new(snapshot: A11ySnapshot) -> Self {
        Self {
            inner: Mutex::new(FakeInner {
                snapshot,
                pending: None,
            }),
            cv: Condvar::new(),
            hang_snapshot: AtomicBool::new(false),
            fail_activate: AtomicBool::new(false),
            fail_set_text: AtomicBool::new(false),
            activations: Mutex::new(Vec::new()),
            texts: Mutex::new(Vec::new()),
            snapshots: AtomicUsize::new(0),
            waits: AtomicUsize::new(0),
        }
    }

    fn hang(&self) {
        self.hang_snapshot.store(true, Ordering::Release);
    }

    fn push_snapshot(&self, snapshot: A11ySnapshot) {
        self.inner.lock().unwrap().pending = Some(snapshot);
        self.cv.notify_all();
    }

    fn activations(&self) -> Vec<A11yTarget> {
        self.activations.lock().unwrap().clone()
    }

    fn texts(&self) -> Vec<(A11yTarget, String)> {
        self.texts.lock().unwrap().clone()
    }
}

impl A11yProvider for FakeA11y {
    fn snapshot(&self, _query: &WindowQuery) -> Result<A11ySnapshot, String> {
        if self.hang_snapshot.load(Ordering::Acquire) {
            loop {
                std::thread::park();
            }
        }
        self.snapshots.fetch_add(1, Ordering::Relaxed);
        Ok(self.inner.lock().unwrap().snapshot.clone())
    }

    fn wait_update(
        &self,
        _query: &WindowQuery,
        current: &mut A11ySnapshot,
        timeout: Duration,
    ) -> Result<Option<A11yEvent>, String> {
        self.waits.fetch_add(1, Ordering::Relaxed);
        let deadline = Instant::now() + timeout;
        let mut inner = self.inner.lock().unwrap();
        loop {
            if let Some(next) = inner.pending.take() {
                *current = next;
                let target = current
                    .app
                    .clone()
                    .unwrap_or_else(|| A11yTarget::new(":1.1", "/app"));
                return Ok(Some(A11yEvent {
                    target,
                    kind: A11yEventKind::BoundsChanged,
                }));
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            let remaining = deadline - now;
            let (guard, _) = self.cv.wait_timeout(inner, remaining).unwrap();
            inner = guard;
        }
    }

    fn activate(&self, target: &A11yTarget) -> Result<String, String> {
        self.activations.lock().unwrap().push(target.clone());
        if self.fail_activate.load(Ordering::Acquire) {
            Err("activate failed".to_owned())
        } else {
            Ok("click".to_owned())
        }
    }

    fn set_text(&self, target: &A11yTarget, text: &str) -> Result<bool, String> {
        self.texts
            .lock()
            .unwrap()
            .push((target.clone(), text.to_owned()));
        if self.fail_set_text.load(Ordering::Acquire) {
            Err("set_text failed".to_owned())
        } else {
            Ok(true)
        }
    }
}

fn app_target() -> Option<A11yTarget> {
    Some(A11yTarget::new(":1.1", "/app"))
}

fn node(
    path: &str,
    role: &str,
    name: &str,
    rect: Rect,
    states: &[&str],
    interfaces: &[&str],
    text: Option<&str>,
) -> A11yNode {
    let states: Vec<String> = states.iter().map(|value| (*value).to_owned()).collect();
    let interfaces: Vec<String> = interfaces.iter().map(|value| (*value).to_owned()).collect();
    A11yNode {
        target: A11yTarget::new(":1.1", path),
        parent: None,
        role: role.to_owned(),
        kind: node_kind(role, &states, &interfaces),
        name: name.to_owned(),
        description: String::new(),
        states,
        interfaces,
        rect,
        text: text.map(str::to_owned),
    }
}

fn snapshot(window: u64, size: (u32, u32), nodes: Vec<A11yNode>) -> A11ySnapshot {
    A11ySnapshot::from_nodes(window, app_target(), nodes, Some(size), Some((0, 0)))
}

fn window_spec(id: u64) -> WindowSpec {
    WindowSpec {
        id,
        pid: 1234,
        title: "Test".to_owned(),
        app: "Test".to_owned(),
        origin: (0, 0),
        size: (400, 300),
    }
}

fn base_config(
    plugin: &Path,
    daemon: &Path,
    engine: &Path,
    provider: Arc<dyn A11yProvider>,
) -> Config {
    Config {
        plugin_socket: Some(plugin.to_path_buf()),
        daemon_socket: Some(daemon.to_path_buf()),
        engine_socket: Some(engine.to_path_buf()),
        cmd_socket: Some(common::temp_path("a11y-cmd")),
        mcp_socket: Some(common::temp_path("a11y-mcp")),
        backend: Some(Arc::new(NoBackend)),
        capture: true,
        audio_capture: false,
        plugin_timeout: Duration::from_secs(2),
        engine_timeout: Duration::from_secs(2),
        log_dir: Some(common::temp_path("a11y-logs")),
        omni: false,
        a11y: true,
        a11y_timeout: Duration::from_millis(100),
        a11y_provider: Some(provider),
        memory_path: Some(common::temp_path("a11y-memory").with_extension("redb")),
        memory_embedder: Some(Arc::new(lupa_memory::HashingEmbedder::new(64))),
        orchestrator: lupa_agent::Config {
            motion: Preset::Instant,
            verify_timeout_ms: 5000,
            ..Default::default()
        },
        ..Default::default()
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

fn wait_logged(
    receiver: &std::sync::mpsc::Receiver<Value>,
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

fn wait_until(mut predicate: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if predicate() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::yield_now();
    }
}

fn stroke_bounds(stroke: &Value) -> (f64, f64, f64, f64) {
    let points = stroke["points"].as_array().expect("points");
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for point in points {
        let x = point[0].as_f64().expect("x");
        let y = point[1].as_f64().expect("y");
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    (min_x, min_y, max_x, max_y)
}

fn point_image_node() -> A11yNode {
    button_node("/save", "Save", Rect::new(280, 20, 80, 30))
}

fn button_node(path: &str, name: &str, rect: Rect) -> A11yNode {
    node(
        path,
        "push button",
        name,
        rect,
        &["showing", "visible", "enabled"],
        &["Action"],
        None,
    )
}

fn field_node(path: &str, name: &str, rect: Rect) -> A11yNode {
    node(
        path,
        "entry",
        name,
        rect,
        &["showing", "visible", "editable"],
        &["EditableText", "Text"],
        None,
    )
}

#[test]
fn a11y_window_skips_engine_ocr() {
    let plugin = FakePlugin::start("plugin-a11y-skip");
    let daemon = FakeDaemon::start("daemon-a11y-skip");
    let engine = FakeEngine::start("engine-a11y-skip");
    let fake = Arc::new(FakeA11y::new(snapshot(
        4242,
        (400, 300),
        vec![button_node("/search", "Search", Rect::new(10, 10, 20, 20))],
    )));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    assert!(wait_until(
        || app.elements(4242).marks.contains("Search"),
        Duration::from_secs(5)
    ));
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["windows"].as_array().is_some_and(|windows| {
                windows.iter().any(|window| {
                    window["id"] == "4242" && window["source"] == "a11y"
                })
            })
        })
    });
    let args = state_args(&state).unwrap();
    assert!(args["windows"].as_array().is_some_and(|windows| {
        windows.iter().any(|window| {
            window["id"] == "4242" && window["source"] == "a11y"
        })
    }));
    assert!(!engine
        .logs()
        .iter()
        .any(|entry| matches!(entry, common::EngineLog::Ocr { .. })));
    assert!(fake.snapshots.load(Ordering::Relaxed) >= 1);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn ocr_window_uses_pixel_path() {
    let plugin = FakePlugin::start("plugin-a11y-ocr");
    let daemon = FakeDaemon::start("daemon-a11y-ocr");
    let engine = FakeEngine::start("engine-a11y-ocr");
    let fake = Arc::new(FakeA11y::new(A11ySnapshot::empty(4242)));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    assert!(wait_until(
        || engine
            .logs()
            .iter()
            .any(|entry| matches!(entry, common::EngineLog::Ocr { .. }))
            && app.elements(4242).marks.contains("Send"),
        Duration::from_secs(5)
    ));
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["windows"].as_array().is_some_and(|windows| {
                windows.iter().any(|window| {
                    window["id"] == "4242" && window["source"] == "ocr"
                })
            })
        })
    });
    assert!(!state.is_null());
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

struct ImageProbe {
    images: Arc<Mutex<Vec<Option<Vec<u8>>>>>,
}

impl Backend for ImageProbe {
    fn accepts_images(&self) -> bool {
        true
    }

    fn complete(&self, request: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            sink(Token("worker 4242 do it".to_owned()));
        } else {
            self.images
                .lock()
                .unwrap()
                .push(request.image.as_ref().map(|image| image.data.clone()));
            sink(Token("done".to_owned()));
        }
        Ok(Usage {
            input_tokens: 1,
            output_tokens: 1,
            cached_tokens: 0,
        })
    }
}

#[test]
fn a11y_full_coverage_omits_screen_image() {
    let plugin = FakePlugin::start("plugin-image-a11y");
    let daemon = FakeDaemon::start("daemon-image-a11y");
    let engine = FakeEngine::start("engine-image-a11y");
    let fake = Arc::new(FakeA11y::new(snapshot(
        4242,
        (400, 300),
        vec![button_node("/search", "Search", Rect::new(10, 10, 20, 20))],
    )));
    let images = Arc::new(Mutex::new(Vec::new()));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.backend = Some(Arc::new(ImageProbe {
        images: images.clone(),
    }));
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    assert!(wait_until(
        || app.elements(4242).marks.contains("Search"),
        Duration::from_secs(5)
    ));
    common::ui_command(&cmd_path, json!({ "send": "do it" }));
    assert!(wait_until(
        || !images.lock().unwrap().is_empty(),
        Duration::from_secs(5)
    ));
    assert!(images.lock().unwrap()[0].is_none());
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn mixed_canvas_attaches_screen_image() {
    let plugin = FakePlugin::start("plugin-image-canvas");
    let daemon = FakeDaemon::start("daemon-image-canvas");
    let engine = FakeEngine::start("engine-image-canvas");
    plugin.set_capture_shape(1.0, 400, 100);
    engine.set_detection(10, 10, 20, 20);
    let canvas = node(
        "/canvas",
        "canvas",
        "Canvas",
        Rect::new(200, 0, 200, 100),
        &["showing", "visible"],
        &[],
        None,
    );
    let snapshot = A11ySnapshot {
        window: 4242,
        app: app_target(),
        nodes: vec![
            button_node("/search", "Search", Rect::new(10, 10, 20, 20)),
            canvas,
        ],
        coverage: Coverage::Accessibility,
        bogus: Vec::new(),
    };
    let fake = Arc::new(FakeA11y::new(snapshot));
    let images = Arc::new(Mutex::new(Vec::new()));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.backend = Some(Arc::new(ImageProbe {
        images: images.clone(),
    }));
    config.window_lister = Some(Arc::new(|| {
        vec![WindowSpec {
            id: 4242,
            pid: 1234,
            title: "Test".to_owned(),
            app: "Test".to_owned(),
            origin: (0, 0),
            size: (400, 100),
        }]
    }));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    assert!(wait_until(
        || {
            let elements = app.elements(4242).elements;
            engine.logs().iter().any(|entry| matches!(
                entry,
                common::EngineLog::Ocr {
                    width: 200,
                    height: 100,
                    ..
                }
            )) && app.elements(4242).marks.contains("Search")
                && elements.iter().any(|element| {
                    element.text.as_deref() == Some("Send")
                        && element.rect == Rect::new(210, 10, 20, 20)
                })
        },
        Duration::from_secs(5)
    ));
    common::ui_command(&cmd_path, json!({ "send": "do it" }));
    assert!(wait_until(
        || !images.lock().unwrap().is_empty(),
        Duration::from_secs(5)
    ));
    let image = images.lock().unwrap()[0].clone().expect("image attached");
    assert!(image.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn a11y_event_updates_index() {
    let plugin = FakePlugin::start("plugin-a11y-event");
    let daemon = FakeDaemon::start("daemon-a11y-event");
    let engine = FakeEngine::start("engine-a11y-event");
    let fake = Arc::new(FakeA11y::new(snapshot(
        4242,
        (400, 300),
        vec![button_node("/search", "Search", Rect::new(10, 10, 20, 20))],
    )));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let app = App::start(config).unwrap();
    assert!(wait_until(
        || app.elements(4242).marks.contains("Search"),
        Duration::from_secs(5)
    ));
    fake.push_snapshot(snapshot(
        4242,
        (400, 300),
        vec![button_node("/search", "Updated", Rect::new(30, 40, 20, 20))],
    ));
    assert!(wait_until(
        || app.elements(4242).marks.contains("Updated"),
        Duration::from_secs(5)
    ));
    let elements = app.elements(4242);
    assert_eq!(elements.elements[0].rect, Rect::new(30, 40, 20, 20));
    assert!(fake.waits.load(Ordering::Relaxed) >= 1);
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn point_a11y_hit_draws_circle_hovers_without_clicking() {
    let plugin = FakePlugin::start("plugin-point-hit");
    let daemon = FakeDaemon::start("daemon-point-hit");
    let engine = FakeEngine::start("engine-point-hit");
    let fake = Arc::new(FakeA11y::new(snapshot(
        4242,
        (400, 300),
        vec![point_image_node()],
    )));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    assert!(wait_until(
        || app.elements(4242).marks.contains("Save"),
        Duration::from_secs(5)
    ));
    let mut log = Vec::new();
    common::ui_command(&cmd_path, json!({ "send": "where is the Save button" }));
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["strokes"].as_array().is_some_and(|strokes| !strokes.is_empty())
                && args["bubbles"].as_array().is_some_and(|bubbles| {
                    bubbles.iter().any(|bubble| {
                        bubble["kind"] == "say" && bubble["text"] == "Save, top right"
                    })
                })
        })
    });
    let args = state_args(&state).unwrap();
    let strokes = args["strokes"].as_array().unwrap();
    assert_eq!(strokes.len(), 1);
    let stroke = &strokes[0];
    assert!(stroke["id"].is_string());
    assert!(stroke["agent"].is_string());
    assert_eq!(stroke["fading"], Value::Bool(false));
    let (min_x, min_y, max_x, max_y) = stroke_bounds(stroke);
    assert!((min_x - 280.0).abs() < 0.05, "min_x={min_x}");
    assert!((min_y - 20.0).abs() < 0.05, "min_y={min_y}");
    assert!((max_x - 360.0).abs() < 0.05, "max_x={max_x}");
    assert!((max_y - 50.0).abs() < 0.05, "max_y={max_y}");
    let hover = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["agents"].as_array().is_some_and(|agents| {
                agents.iter().any(|agent| agent["action"] == "hover")
            })
        })
    });
    assert!(state_args(&hover).is_some());
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if op.kind == op::MOVE
                    && op.window == 4242
                    && (op.x - 320.0).abs() < 0.6
                    && (op.y - 35.0).abs() < 0.6
        )
    });
    while let Ok(event) = plugin.events.try_recv() {
        if let PluginEvent::Op { op, .. } = event {
            assert_ne!(op.kind, op::BUTTON_DOWN);
        }
    }
    common::ui_command(&cmd_path, json!({ "send": "where is Missing" }));
    let cleared = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles
                    .iter()
                    .any(|bubble| bubble["text"] == "I can't find Missing")
            }) && args["strokes"].as_array().is_some_and(|strokes| strokes.is_empty())
        })
    });
    assert!(state_args(&cleared).is_some());
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn point_miss_says_bubble_without_strokes() {
    let plugin = FakePlugin::start("plugin-point-miss");
    let daemon = FakeDaemon::start("daemon-point-miss");
    let engine = FakeEngine::start("engine-point-miss");
    let fake = Arc::new(FakeA11y::new(snapshot(
        4242,
        (400, 300),
        vec![point_image_node()],
    )));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    assert!(wait_until(
        || app.elements(4242).marks.contains("Save"),
        Duration::from_secs(5)
    ));
    let mut log = Vec::new();
    common::ui_command(&cmd_path, json!({ "send": "show me Missing" }));
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles
                    .iter()
                    .any(|bubble| bubble["text"] == "I can't find Missing")
            })
        })
    });
    let args = state_args(&state).unwrap();
    assert!(args["strokes"].as_array().is_some_and(|strokes| strokes.is_empty()));
    while let Ok(event) = plugin.events.try_recv() {
        if let PluginEvent::Op { op, .. } = event {
            assert_ne!(op.kind, op::MOVE);
        }
    }
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn point_grounding_fallback_uses_fullres_hidpi_and_snaps_to_element() {
    let plugin = FakePlugin::start("plugin-point-ground");
    let daemon = FakeDaemon::start("daemon-point-ground");
    let engine = FakeEngine::start("engine-point-ground");
    plugin.set_capture_shape(2.0, 800, 600);
    engine.set_detection(360, 240, 160, 120);
    engine.set_omni_answer(Some("{\"x\": 500, \"y\": 500}"));
    let fake = Arc::new(FakeA11y::new(A11ySnapshot::empty(4242)));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.omni = true;
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    assert!(wait_until(
        || engine
            .logs()
            .iter()
            .any(|entry| matches!(entry, common::EngineLog::Ocr { .. })),
        Duration::from_secs(5)
    ));
    let mut log = Vec::new();
    common::ui_command(&cmd_path, json!({ "send": "where is Missing" }));
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(10), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles.iter().any(|bubble| bubble["text"] == "Send, center")
            }) && args["strokes"].as_array().is_some_and(|strokes| !strokes.is_empty())
        })
    });
    let args = state_args(&state).unwrap();
    let (min_x, min_y, max_x, max_y) = stroke_bounds(&args["strokes"][0]);
    assert!((min_x - 180.0).abs() < 0.05, "min_x={min_x}");
    assert!((min_y - 120.0).abs() < 0.05, "min_y={min_y}");
    assert!((max_x - 260.0).abs() < 0.05, "max_x={max_x}");
    assert!((max_y - 180.0).abs() < 0.05, "max_y={max_y}");
    let logs = engine.logs();
    assert!(logs.iter().any(|entry| matches!(
        entry,
        common::EngineLog::OmniAsk { question, grammar: Some(grammar), lora_scale, grounding, .. }
            if question.contains("Output only a JSON object {\"x\": <int>, \"y\": <int>}")
                && question.contains("Target: Missing")
                && grammar.contains("coord")
                && *lora_scale == 1.0
                && *grounding
    )));
    assert!(logs.iter().any(|entry| matches!(
        entry,
        common::EngineLog::OmniFrame { width: 800, height: 600, .. }
    )));
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn point_grounding_point_uses_radius_token() {
    let plugin = FakePlugin::start("plugin-point-radius");
    let daemon = FakeDaemon::start("daemon-point-radius");
    let engine = FakeEngine::start("engine-point-radius");
    plugin.set_capture_shape(1.0, 400, 300);
    engine.set_detection(10, 10, 40, 20);
    engine.set_omni_answer(Some("{\"x\": 750, \"y\": 500}"));
    let fake = Arc::new(FakeA11y::new(A11ySnapshot::empty(4242)));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.omni = true;
    config.point_radius = 10.0;
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    assert!(wait_until(
        || engine
            .logs()
            .iter()
            .any(|entry| matches!(entry, common::EngineLog::Ocr { .. })),
        Duration::from_secs(5)
    ));
    let mut log = Vec::new();
    common::ui_command(&cmd_path, json!({ "send": "where is Missing" }));
    let state = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles.iter().any(|bubble| bubble["text"] == "Missing, right")
            }) && args["strokes"].as_array().is_some_and(|strokes| !strokes.is_empty())
        })
    });
    let args = state_args(&state).unwrap();
    let (min_x, min_y, max_x, max_y) = stroke_bounds(&args["strokes"][0]);
    assert!((min_x - 290.0).abs() < 0.05, "min_x={min_x}");
    assert!((min_y - 140.0).abs() < 0.05, "min_y={min_y}");
    assert!((max_x - 310.0).abs() < 0.05, "max_x={max_x}");
    assert!((max_y - 160.0).abs() < 0.05, "max_y={max_y}");
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn point_stroke_fades_and_expires_after_ttl() {
    let plugin = FakePlugin::start("plugin-point-expire");
    let daemon = FakeDaemon::start("daemon-point-expire");
    let engine = FakeEngine::start("engine-point-expire");
    let fake = Arc::new(FakeA11y::new(snapshot(
        4242,
        (400, 300),
        vec![point_image_node()],
    )));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.stroke_ttl = Duration::from_millis(250);
    config.stroke_fade = Duration::from_millis(100);
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    assert!(wait_until(
        || app.elements(4242).marks.contains("Save"),
        Duration::from_secs(5)
    ));
    let mut log = Vec::new();
    common::ui_command(&cmd_path, json!({ "send": "where is Save" }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles.iter().any(|bubble| bubble["text"] == "Save, top right")
            }) && args["strokes"].as_array().is_some_and(|strokes| !strokes.is_empty())
        })
    });
    log.clear();
    let expired = wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["bubbles"].as_array().is_some_and(|bubbles| {
                bubbles.iter().any(|bubble| bubble["text"] == "Save, top right")
            }) && args["strokes"].as_array().is_some_and(|strokes| strokes.is_empty())
        })
    });
    assert!(state_args(&expired).is_some());
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn click_this_resolves_circled_a11y_element_without_gemma() {
    let plugin = FakePlugin::start("plugin-click-this");
    let daemon = FakeDaemon::start("daemon-click-this");
    let engine = FakeEngine::start("engine-click-this");
    let fake = Arc::new(FakeA11y::new(snapshot(
        4242,
        (400, 300),
        vec![point_image_node()],
    )));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    assert!(wait_until(
        || app.elements(4242).marks.contains("Save"),
        Duration::from_secs(5)
    ));
    let mut log = Vec::new();
    common::ui_command(
        &cmd_path,
        json!({"ink": {"points": [[270, 10], [370, 10], [370, 40], [270, 40], [270, 10]]}}),
    );
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| {
            args["strokes"].as_array().is_some_and(|strokes| {
                strokes.len() == 1 && strokes[0]["by"] == "user"
            })
        })
    });
    common::ui_command(&cmd_path, json!({ "send": "click this" }));
    common::wait_plugin_event(&plugin.events, Duration::from_secs(5), |event| {
        matches!(
            event,
            PluginEvent::Op { op, .. }
                if op.kind == op::BUTTON_DOWN
                    && op.window == 4242
                    && (op.x - 320.0).abs() < 0.6
                    && (op.y - 35.0).abs() < 0.6
        )
    });
    assert!(!engine.logs().iter().any(|entry| matches!(
        entry,
        common::EngineLog::OmniAsk { .. }
    )));
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn hung_a11y_provider_times_out_without_blocking() {
    let plugin = FakePlugin::start("plugin-a11y-hung");
    let daemon = FakeDaemon::start("daemon-a11y-hung");
    let engine = FakeEngine::start("engine-a11y-hung");
    let fake = Arc::new(FakeA11y::new(A11ySnapshot::empty(4242)));
    fake.hang();
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.a11y_timeout = Duration::from_millis(50);
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    common::ui_command(&cmd_path, json!({ "autonomy": true }));
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some_and(|args| args["autonomous"] == Value::Bool(true))
    });
    assert!(wait_until(
        || engine
            .logs()
            .iter()
            .any(|entry| matches!(entry, common::EngineLog::Ocr { .. })),
        Duration::from_secs(5)
    ));
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn mixed_canvas_ocrs_only_region() {
    let plugin = FakePlugin::start("plugin-a11y-canvas");
    let daemon = FakeDaemon::start("daemon-a11y-canvas");
    let engine = FakeEngine::start("engine-a11y-canvas");
    plugin.set_capture_shape(1.0, 400, 100);
    engine.set_detection(10, 10, 20, 20);
    let canvas = node(
        "/canvas",
        "canvas",
        "Canvas",
        Rect::new(200, 0, 200, 100),
        &["showing", "visible"],
        &[],
        None,
    );
    let snapshot = A11ySnapshot {
        window: 4242,
        app: app_target(),
        nodes: vec![
            button_node("/search", "Search", Rect::new(10, 10, 20, 20)),
            canvas,
        ],
        coverage: Coverage::Accessibility,
        bogus: Vec::new(),
    };
    let fake = Arc::new(FakeA11y::new(snapshot));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.window_lister = Some(Arc::new(|| {
        vec![WindowSpec {
            id: 4242,
            pid: 1234,
            title: "Test".to_owned(),
            app: "Test".to_owned(),
            origin: (0, 0),
            size: (400, 100),
        }]
    }));
    let app = App::start(config).unwrap();
    assert!(wait_until(
        || {
            let elements = app.elements(4242).elements;
            engine.logs().iter().any(|entry| matches!(
                entry,
                common::EngineLog::Ocr {
                    width: 200,
                    height: 100,
                    ..
                }
            )) && elements
                .iter()
                .any(|element| element.text.as_deref() == Some("Search"))
                && elements.iter().any(|element| {
                    element.text.as_deref() == Some("Send")
                        && element.rect == Rect::new(210, 10, 20, 20)
                })
        },
        Duration::from_secs(5)
    ));
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}

#[test]
fn act_via_a11y_uses_provider_and_falls_back() {
    let plugin = FakePlugin::start("plugin-a11y-act");
    let daemon = FakeDaemon::start("daemon-a11y-act");
    let engine = FakeEngine::start("engine-a11y-act");
    let fake = Arc::new(FakeA11y::new(snapshot(
        4242,
        (400, 300),
        vec![
            button_node("/info", "Info", Rect::new(10, 50, 40, 20)),
            field_node("/name", "Name", Rect::new(10, 10, 100, 20)),
        ],
    )));
    let mut config = base_config(&plugin.path, &daemon.path, &engine.path, fake.clone());
    config.act_via_a11y = true;
    config.window_lister = Some(Arc::new(|| vec![window_spec(4242)]));
    let cmd_path = config.cmd_socket.clone().unwrap();
    let app = App::start(config).unwrap();
    let mut log = Vec::new();
    wait_logged(&daemon.calls, &mut log, Duration::from_secs(5), |value| {
        state_args(value).is_some()
    });
    assert!(wait_until(
        || {
            let marks = app.elements(4242).marks;
            marks.contains("Info") && marks.contains("Name")
        },
        Duration::from_secs(5)
    ));
    common::ui_command(&cmd_path, json!({ "send": "click Info" }));
    assert!(wait_until(
        || fake
            .activations()
            .iter()
            .any(|target| target.path == "/info"),
        Duration::from_secs(5)
    ));
    fake.fail_activate.store(true, Ordering::Release);
    common::ui_command(&cmd_path, json!({ "send": "click Info" }));
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut button_downs = 0;
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("fallback click timeout");
        match plugin.events.recv_timeout(remaining) {
            Ok(PluginEvent::Op { op, .. }) if op.window == 4242 => {
                if op.kind == op::BUTTON_DOWN {
                    button_downs += 1;
                    if button_downs > 1 {
                        break;
                    }
                    if fake.activations().len() >= 2 {
                        break;
                    }
                }
            }
            Ok(_) => {}
            Err(_) => panic!("fallback click timeout"),
        }
    }
    assert_eq!(button_downs, 1);
    assert!(fake.activations().len() >= 2);
    fake.fail_activate.store(false, Ordering::Release);
    common::ui_command(&cmd_path, json!({ "send": "click Name" }));
    assert!(wait_until(
        || fake
            .activations()
            .iter()
            .any(|target| target.path == "/name"),
        Duration::from_secs(5)
    ));
    common::ui_command(&cmd_path, json!({ "send": "type hello" }));
    assert!(wait_until(
        || fake
            .texts()
            .iter()
            .any(|(target, text)| target.path == "/name" && text == "hello"),
        Duration::from_secs(5)
    ));
    fake.fail_set_text.store(true, Ordering::Release);
    common::ui_command(&cmd_path, json!({ "send": "type bye" }));
    assert!(wait_until(
        || fake
            .texts()
            .iter()
            .any(|(target, text)| target.path == "/name" && text == "bye"),
        Duration::from_secs(5)
    ));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("fallback type timeout");
        match plugin.events.recv_timeout(remaining) {
            Ok(PluginEvent::Op { agent, op })
                if op.window == 4242
                    && agent != AgentId(0xfffe)
                    && (op.kind == op::KEY_DOWN || op.kind == op::TEXT) =>
            {
                break;
            }
            Ok(_) => {}
            Err(_) => panic!("fallback type timeout"),
        }
    }
    app.stop();
    app.wait().unwrap();
    plugin.stop();
    daemon.stop();
    engine.stop();
}
