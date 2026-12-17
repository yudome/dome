use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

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
        ..Default::default()
    };
    let app = App::start(config).unwrap();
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
