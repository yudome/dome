use std::io::{Cursor, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use lupa_hands::{Batch, Button, Op, Point, Preset};
use lupa_mcp::*;
use serde_json::{Value, json};

#[derive(Default)]
struct State {
    active: Vec<(AgentHandle, String)>,
    released: Vec<AgentHandle>,
    submissions: Vec<(AgentHandle, Batch, u64)>,
    said: Vec<String>,
    stopped: Vec<AgentHandle>,
}

struct FakeControl {
    state: Mutex<State>,
    elements: Vec<Element>,
    windows: Vec<WindowInfo>,
}

impl FakeControl {
    fn new() -> Self {
        let elements = vec![
            Element {
                id: ElementId(1),
                rect: Rect::new(10, 20, 100, 30),
                kind: ElementKind::Button,
                score: 0.9,
                text: Some("Save".to_owned()),
                icon_label: None,
                source: lupa_eyes::Source::Ocr,
            },
            Element {
                id: ElementId(2),
                rect: Rect::new(200, 10, 80, 40),
                kind: ElementKind::Field,
                score: 0.8,
                text: Some("Name".to_owned()),
                icon_label: Some("user".to_owned()),
                source: lupa_eyes::Source::Ocr,
            },
        ];
        let windows = vec![
            WindowInfo { id: 101, title: "alpha".to_owned(), app: "foot".to_owned() },
            WindowInfo { id: 102, title: "beta".to_owned(), app: "firefox".to_owned() },
        ];
        Self { state: Mutex::new(State::default()), elements, windows }
    }

    fn active_len(&self) -> usize {
        self.state.lock().unwrap().active.len()
    }

    fn active_names(&self) -> Vec<String> {
        self.state.lock().unwrap().active.iter().map(|(_, name)| name.clone()).collect()
    }

    fn released(&self) -> Vec<AgentHandle> {
        self.state.lock().unwrap().released.clone()
    }

    fn check_window(window: u64) -> Result<(), ControlError> {
        if window == 999 {
            return Err(ControlError::new("no such window"));
        }
        Ok(())
    }
}

impl Control for FakeControl {
    fn register_agent(&self, name: &str) -> AgentHandle {
        let mut state = self.state.lock().unwrap();
        let id = (1u16..)
            .find(|id| !state.active.iter().any(|(agent, _)| agent.id.0 == *id))
            .unwrap();
        let color = (0..PALETTE_COLORS)
            .find(|color| !state.active.iter().any(|(agent, _)| agent.color == *color))
            .unwrap_or(0);
        let handle = AgentHandle { id: AgentId(id), color };
        state.active.push((handle, name.to_owned()));
        handle
    }

    fn release_agent(&self, agent: AgentHandle) {
        let mut state = self.state.lock().unwrap();
        if let Some(pos) = state.active.iter().position(|(active, _)| *active == agent) {
            state.active.remove(pos);
        }
        state.released.push(agent);
    }

    fn submit(&self, agent: AgentHandle, batch: Batch, window: u64) -> Result<Ack, ControlError> {
        Self::check_window(window)?;
        let accepted = batch.ops().len();
        self.state.lock().unwrap().submissions.push((agent, batch, window));
        Ok(Ack { accepted })
    }

    fn elements(&self, window: u64) -> Result<Elements, ControlError> {
        Self::check_window(window)?;
        let mut marks = String::new();
        for element in &self.elements {
            marks.push_str(&format!("#{} {}", element.id.0, element.kind));
            if let Some(text) = element.text.as_deref().or(element.icon_label.as_deref()) {
                marks.push_str(&format!(" \"{text}\""));
            }
            marks.push('\n');
        }
        Ok(Elements { marks, elements: self.elements.clone() })
    }

    fn find(&self, window: u64, query: &str) -> Result<Vec<ElementId>, ControlError> {
        Self::check_window(window)?;
        let query = query.to_lowercase();
        Ok(self
            .elements
            .iter()
            .filter(|element| {
                element
                    .text
                    .as_deref()
                    .is_some_and(|text| text.to_lowercase().contains(&query))
            })
            .map(|element| element.id)
            .collect())
    }

    fn wait_for(
        &self,
        window: u64,
        condition: WaitCondition,
        _timeout_ms: u32,
    ) -> Result<WaitOutcome, ControlError> {
        Self::check_window(window)?;
        let fired = matches!(condition, WaitCondition::TextAppears(text) if text == "ready");
        Ok(if fired { WaitOutcome::Fired } else { WaitOutcome::Timeout })
    }

    fn windows(&self) -> Vec<WindowInfo> {
        self.windows.clone()
    }

    fn say(&self, text: &str) -> Result<(), ControlError> {
        self.state.lock().unwrap().said.push(text.to_owned());
        Ok(())
    }

    fn stop(&self, agent: AgentHandle) -> Result<(), ControlError> {
        self.state.lock().unwrap().stopped.push(agent);
        Ok(())
    }
}

fn connect_pair(control: Arc<FakeControl>) -> (Client, thread::JoinHandle<()>) {
    let (client, server) = UnixStream::pair().unwrap();
    let handle = thread::spawn(move || {
        serve_connection(&*control, server).unwrap();
    });
    let client = Client::from_stream(client).unwrap();
    client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    client.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    (client, handle)
}

fn rpc_error(error: ClientError) -> (i64, String) {
    match error {
        ClientError::Rpc { code, message } => (code, message),
        other => panic!("expected rpc error, got {other:?}"),
    }
}

#[test]
fn in_memory_pipe_full_round_trip() {
    let control = Arc::new(FakeControl::new());
    let (mut client, server) = connect_pair(Arc::clone(&control));

    let init = client.initialize("test-agent").unwrap();
    assert_eq!(init["protocolVersion"], PROTOCOL_VERSION);
    assert_eq!(init["serverInfo"]["name"], SERVER_NAME);
    assert_eq!(init["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(init["agent"], json!({ "id": 1, "color": 0 }));
    assert_eq!(init["capabilities"]["tools"]["listChanged"], false);
    assert!(init["instructions"].as_str().unwrap().contains("agent 1"));
    assert_eq!(control.active_len(), 1);
    assert_eq!(control.active_names(), vec!["test-agent".to_owned()]);

    let pong = client.request("ping", Value::Null).unwrap();
    assert_eq!(pong, json!({}));

    client.notify("notifications/initialized", Value::Null).unwrap();
    assert_eq!(client.request("ping", Value::Null).unwrap(), json!({}));

    let listed = client.request("tools/list", json!({})).unwrap();
    let tools = listed["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        vec![
            "lupa_act",
            "lupa_elements",
            "lupa_find",
            "lupa_wait_for",
            "lupa_windows",
            "lupa_say",
            "lupa_stop"
        ]
    );
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert!(tool["description"].as_str().is_some_and(|text| !text.is_empty()));
    }

    let act = client
        .call_tool(
            "lupa_act",
            json!({
                "window": 77,
                "ops": [
                    { "op": "move", "x": 10, "y": 20, "preset": "fast" },
                    { "op": "click", "button": "right" },
                    { "op": "double" },
                    { "op": "drag", "from_x": 1, "from_y": 2, "to_x": 3, "to_y": 4 },
                    { "op": "scroll", "dx": 5, "dy": -5 },
                    { "op": "key", "chord": "ctrl+s" },
                    { "op": "type", "text": "hi" },
                    { "op": "wait_for_change", "timeout_ms": 100 }
                ]
            }),
        )
        .unwrap();
    assert_eq!(act["isError"], false);
    assert_eq!(act["structuredContent"], json!({ "accepted": 8, "agent": 1, "color": 0 }));
    {
        let state = control.state.lock().unwrap();
        assert_eq!(state.submissions.len(), 1);
        let (agent, batch, window) = &state.submissions[0];
        assert_eq!(*agent, AgentHandle { id: AgentId(1), color: 0 });
        assert_eq!(*window, 77);
        assert_eq!(batch.ops().len(), 8);
        assert_eq!(
            batch.ops()[0],
            Op::Move { to: Point::new(10.0, 20.0), preset: Preset::Fast }
        );
        assert_eq!(batch.ops()[1], Op::Click(Button::Right));
        assert_eq!(batch.ops()[2], Op::Double(Button::Left));
        assert_eq!(
            batch.ops()[3],
            Op::Drag { from: Point::new(1.0, 2.0), to: Point::new(3.0, 4.0), preset: Preset::Balanced }
        );
        assert_eq!(batch.ops()[4], Op::Scroll { dx: 5.0, dy: -5.0 });
        assert!(matches!(batch.ops()[5], Op::Key(_)));
        assert_eq!(batch.ops()[6], Op::Text("hi".to_owned()));
        assert_eq!(batch.ops()[7], Op::WaitForChange { timeout_ms: 100 });
    }

    let elements = client.call_tool("lupa_elements", json!({ "window": 5 })).unwrap();
    let marks = elements["structuredContent"]["marks"].as_str().unwrap();
    assert!(marks.contains("#1 button \"Save\""));
    assert_eq!(content_text(&elements).unwrap(), marks);
    let list = elements["structuredContent"]["elements"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["id"], 1);
    assert_eq!(list[0]["kind"], "button");
    assert_eq!(list[0]["rect"], json!({ "x": 10, "y": 20, "w": 100, "h": 30 }));
    assert_eq!(list[0]["text"], "Save");
    assert_eq!(list[1]["icon_label"], "user");
    assert!(list[0].get("icon_label").is_none());

    let found = client.call_tool("lupa_find", json!({ "window": 5, "query": "save" })).unwrap();
    assert_eq!(found["structuredContent"], json!({ "ids": [1] }));

    let fired = client
        .call_tool(
            "lupa_wait_for",
            json!({
                "window": 5,
                "condition": { "kind": "text_appears", "text": "ready" },
                "timeout_ms": 50
            }),
        )
        .unwrap();
    assert_eq!(content_text(&fired).unwrap(), "fired");
    assert_eq!(fired["structuredContent"], json!({ "outcome": "fired" }));

    let timed_out = client
        .call_tool(
            "lupa_wait_for",
            json!({
                "window": 5,
                "condition": { "kind": "region_changes", "rect": { "x": 1, "y": 2, "w": 3, "h": 4 } }
            }),
        )
        .unwrap();
    assert_eq!(content_text(&timed_out).unwrap(), "timeout");

    let windows = client.call_tool("lupa_windows", json!({})).unwrap();
    let list = windows["structuredContent"]["windows"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0], json!({ "id": 101, "title": "alpha", "app": "foot" }));

    client.call_tool("lupa_say", json!({ "text": "hello" })).unwrap();
    assert_eq!(control.state.lock().unwrap().said, vec!["hello".to_owned()]);

    client.call_tool("lupa_stop", json!({})).unwrap();
    assert_eq!(
        control.state.lock().unwrap().stopped,
        vec![AgentHandle { id: AgentId(1), color: 0 }]
    );

    let (code, _) = rpc_error(client.call_tool("lupa_act", json!({ "window": 5, "ops": [] })).unwrap_err());
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(
        client
            .call_tool("lupa_act", json!({ "window": 5, "ops": [{ "op": "move", "x": 1 }] }))
            .unwrap_err(),
    );
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(
        client
            .call_tool("lupa_act", json!({ "window": 5, "ops": [{ "op": "explode" }] }))
            .unwrap_err(),
    );
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(
        client
            .call_tool("lupa_act", json!({ "window": 5, "ops": [{ "op": "key", "chord": "ctrl+nope" }] }))
            .unwrap_err(),
    );
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(
        client
            .call_tool("lupa_act", json!({ "window": 5, "ops": [{ "op": "click" }], "extra": 1 }))
            .unwrap_err(),
    );
    assert_eq!(code, -32602);
    let many: Vec<Value> = (0..=MAX_BATCH_OPS).map(|_| json!({ "op": "click" })).collect();
    let (code, _) = rpc_error(
        client.call_tool("lupa_act", json!({ "window": 5, "ops": many })).unwrap_err(),
    );
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(
        client
            .call_tool(
                "lupa_act",
                json!({ "window": 5, "ops": [{ "op": "type", "text": "a".repeat(MAX_TEXT_BYTES + 1) }] }),
            )
            .unwrap_err(),
    );
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(
        client.call_tool("lupa_act", json!({ "window": -1, "ops": [{ "op": "click" }] })).unwrap_err(),
    );
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(client.call_tool("lupa_find", json!({ "query": "" })).unwrap_err());
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(client.call_tool("lupa_find", json!({ "window": 5 })).unwrap_err());
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(
        client
            .call_tool(
                "lupa_wait_for",
                json!({ "condition": { "kind": "text_appears", "text": "x" }, "timeout_ms": MAX_TIMEOUT_MS + 1 }),
            )
            .unwrap_err(),
    );
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(
        client
            .call_tool("lupa_wait_for", json!({ "condition": { "kind": "nope" } }))
            .unwrap_err(),
    );
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(
        client
            .call_tool(
                "lupa_wait_for",
                json!({ "condition": { "kind": "region_changes", "rect": { "x": 0, "y": 0, "w": 0, "h": 1 } } }),
            )
            .unwrap_err(),
    );
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(client.call_tool("lupa_windows", json!({ "x": 1 })).unwrap_err());
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(client.call_tool("lupa_say", json!({ "text": "  " })).unwrap_err());
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(client.call_tool("lupa_bogus", json!({})).unwrap_err());
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(client.request("tools/call", json!([])).unwrap_err());
    assert_eq!(code, -32602);
    let (code, _) = rpc_error(client.request("no/such/method", json!({})).unwrap_err());
    assert_eq!(code, -32601);

    match client.call_tool("lupa_act", json!({ "window": 999, "ops": [{ "op": "click" }] })) {
        Err(ClientError::Tool(message)) => assert!(message.contains("no such window")),
        other => panic!("expected tool error, got {other:?}"),
    }

    drop(client);
    server.join().unwrap();
    assert_eq!(control.active_len(), 0);
    assert_eq!(control.released(), vec![AgentHandle { id: AgentId(1), color: 0 }]);
}

#[test]
fn serve_io_handles_stdio_frames() {
    let control = FakeControl::new();
    let input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"pipe\"}}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"lupa_windows\",\"arguments\":{}}}\n",
        "not json\n",
        "{\"jsonrpc\":\"1.0\",\"id\":4,\"method\":\"ping\"}\n",
        "[]\n",
        "\n",
    );
    let mut output = Vec::new();
    serve_io(&control, Cursor::new(input), &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    let responses: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(responses.len(), 6);
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["agent"], json!({ "id": 1, "color": 0 }));
    assert_eq!(responses[1]["id"], 2);
    assert_eq!(responses[1]["result"]["tools"].as_array().unwrap().len(), 7);
    assert_eq!(responses[2]["id"], 3);
    assert_eq!(responses[2]["result"]["structuredContent"]["windows"].as_array().unwrap().len(), 2);
    assert_eq!(responses[3]["id"], Value::Null);
    assert_eq!(responses[3]["error"]["code"], -32700);
    assert_eq!(responses[4]["id"], 4);
    assert_eq!(responses[4]["error"]["code"], -32600);
    assert_eq!(responses[5]["id"], Value::Null);
    assert_eq!(responses[5]["error"]["code"], -32600);
    assert_eq!(control.active_len(), 0);
    assert_eq!(control.released().len(), 1);
}

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

fn temp_dir() -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("lupa-mcp-test-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn unix_socket_releases_agent_on_disconnect() {
    let dir = temp_dir();
    let path = dir.join(SOCKET_NAME);
    let server = UnixServer::bind(&path).unwrap();
    assert_eq!(server.path(), path.as_path());
    let control = Arc::new(FakeControl::new());
    let server_control = Arc::clone(&control);
    let handle = thread::spawn(move || -> std::io::Result<()> {
        let first = server.accept()?;
        serve_connection(&*server_control, first)?;
        let second = server.accept()?;
        serve_connection(&*server_control, second)?;
        Ok(())
    });

    let mut first = Client::connect(&path).unwrap();
    first.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    first.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    let init = first.initialize("first").unwrap();
    assert_eq!(init["agent"], json!({ "id": 1, "color": 0 }));
    let windows = first.call_tool("lupa_windows", json!({})).unwrap();
    assert_eq!(windows["structuredContent"]["windows"].as_array().unwrap().len(), 2);
    assert_eq!(control.active_len(), 1);
    drop(first);

    let mut second = Client::connect(&path).unwrap();
    second.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    second.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    let init = second.initialize("second").unwrap();
    assert_eq!(init["agent"], json!({ "id": 1, "color": 0 }));
    assert_eq!(control.active_names(), vec!["second".to_owned()]);
    let fired = second
        .call_tool(
            "lupa_wait_for",
            json!({ "condition": { "kind": "text_appears", "text": "ready" } }),
        )
        .unwrap();
    assert_eq!(content_text(&fired).unwrap(), "fired");
    drop(second);

    handle.join().unwrap().unwrap();
    assert_eq!(control.active_len(), 0);
    assert_eq!(
        control.released(),
        vec![
            AgentHandle { id: AgentId(1), color: 0 },
            AgentHandle { id: AgentId(1), color: 0 }
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn serve_until_shuts_down_idle_connection_and_releases_agent() {
    let dir = temp_dir();
    let path = dir.join(SOCKET_NAME);
    let server = UnixServer::bind(&path).unwrap();
    let control = Arc::new(FakeControl::new());
    let shutdown = ShutdownHandle::new().unwrap();
    let trigger = shutdown.clone();
    let (tx, rx) = mpsc::channel();
    let server_control = Arc::clone(&control);
    let server_thread = thread::spawn(move || {
        let result = server.serve_until(server_control, shutdown.fd());
        let _ = tx.send(result);
    });

    let mut client = Client::connect(&path).unwrap();
    client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    client.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    let init = client.initialize("idle").unwrap();
    assert_eq!(init["agent"], json!({ "id": 1, "color": 0 }));
    assert_eq!(control.active_len(), 1);
    assert!(!trigger.is_set());

    let started = Instant::now();
    trigger.trigger();
    assert!(trigger.is_set());
    let result = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("serve_until did not return after shutdown");
    result.unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(control.active_len(), 0);
    assert_eq!(control.released(), vec![AgentHandle { id: AgentId(1), color: 0 }]);
    assert!(!path.exists());
    server_thread.join().unwrap();
    drop(client);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bridge_forwards_stdio_frames() {
    let control = Arc::new(FakeControl::new());
    let (bridge_end, server_end) = UnixStream::pair().unwrap();
    let server_control = Arc::clone(&control);
    let server = thread::spawn(move || {
        serve_connection(&*server_control, server_end).unwrap();
    });
    let mut input = Cursor::new(concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"bridge\"}}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n",
    ));
    let mut output: Vec<u8> = Vec::new();
    bridge_stream(bridge_end, &mut input, &mut output).unwrap();
    output.flush().unwrap();
    let text = String::from_utf8(output).unwrap();
    let responses: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["agent"], json!({ "id": 1, "color": 0 }));
    assert_eq!(responses[1]["id"], 2);
    assert_eq!(responses[1]["result"], json!({}));
    server.join().unwrap();
    assert_eq!(control.active_len(), 0);
    assert_eq!(control.released().len(), 1);
}

#[test]
fn initialize_negotiates_version_and_rejects_bad_params() {
    let control = FakeControl::new();
    let mut session = Session::new(&control);
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": { "protocolVersion": "2024-11-05" }
    });
    let response: Value = serde_json::from_str(&session.handle_line(&request.to_string()).unwrap()).unwrap();
    assert_eq!(response["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(response["result"]["agent"], json!({ "id": 1, "color": 0 }));
    let request = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "initialize",
        "params": { "protocolVersion": "1999-01-01", "capabilities": {}, "clientInfo": { "name": "old" } }
    });
    let response: Value = serde_json::from_str(&session.handle_line(&request.to_string()).unwrap()).unwrap();
    assert_eq!(response["result"]["protocolVersion"], PROTOCOL_VERSION);
    assert_eq!(response["result"]["agent"], json!({ "id": 1, "color": 0 }));
    let bad = json!({ "jsonrpc": "2.0", "id": 3, "method": "initialize", "params": { "capabilities": {} } });
    let response: Value = serde_json::from_str(&session.handle_line(&bad.to_string()).unwrap()).unwrap();
    assert_eq!(response["error"]["code"], -32602);
    let bad = json!({ "jsonrpc": "2.0", "id": 4, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": "nope" } });
    let response: Value = serde_json::from_str(&session.handle_line(&bad.to_string()).unwrap()).unwrap();
    assert_eq!(response["error"]["code"], -32602);
    assert_eq!(session.handle_line(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string()), None);
    assert_eq!(control.active_len(), 1);
    drop(session);
    assert_eq!(control.active_len(), 0);
}
