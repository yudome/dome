use std::io::{self, BufRead, Write};

use serde_json::{Value, json};

use crate::tools;
use crate::{AgentHandle, Control, PROTOCOL_VERSION, SERVER_NAME};

const MAX_MESSAGE_BYTES: usize = 1 << 20;
const PROTOCOL_VERSIONS: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
const ERR_PARSE: i64 = -32700;
const ERR_REQUEST: i64 = -32600;
const ERR_METHOD: i64 = -32601;
const ERR_PARAMS: i64 = -32602;

pub struct Session<'a, C: Control> {
    control: &'a C,
    agent: Option<AgentHandle>,
}

impl<'a, C: Control> Session<'a, C> {
    pub fn new(control: &'a C) -> Self {
        Self { control, agent: None }
    }

    pub fn agent(&self) -> Option<AgentHandle> {
        self.agent
    }

    fn ensure_agent(&mut self, name: &str) -> AgentHandle {
        if let Some(agent) = self.agent {
            return agent;
        }
        let trimmed: String = name.trim().chars().take(64).collect();
        let name = if trimmed.is_empty() { "client" } else { trimmed.as_str() };
        let agent = self.control.register_agent(name);
        self.agent = Some(agent);
        agent
    }

    fn dispatch(&mut self, method: &str, params: Value) -> Result<Value, (i64, String)> {
        match method {
            "initialize" => {
                let obj = params
                    .as_object()
                    .ok_or_else(|| invalid("params must be an object"))?;
                let requested = obj
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid("protocolVersion must be a string"))?;
                if let Some(caps) = obj.get("capabilities")
                    && !caps.is_object()
                {
                    return Err(invalid("capabilities must be an object"));
                }
                let name = match obj.get("clientInfo") {
                    Some(Value::Object(info)) => {
                        info.get("name").and_then(Value::as_str).unwrap_or("client")
                    }
                    Some(_) => return Err(invalid("clientInfo must be an object")),
                    None => "client",
                };
                let agent = self.ensure_agent(name);
                let version = PROTOCOL_VERSIONS
                    .iter()
                    .copied()
                    .find(|version| *version == requested)
                    .unwrap_or(PROTOCOL_VERSION);
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
                    "instructions": format!(
                        "lupa computer-use server. This connection is agent {} with cursor color {}. Use lupa_elements to read the element index, lupa_act for batched input, lupa_find to locate text, lupa_wait_for to wait for screen changes, lupa_windows for targets, lupa_say to speak and lupa_stop to stop.",
                        agent.id.0, agent.color
                    ),
                    "agent": { "id": agent.id.0, "color": agent.color }
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools::schemas() })),
            "tools/call" => {
                let obj = params
                    .as_object()
                    .ok_or_else(|| invalid("params must be an object"))?;
                let name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid("name must be a string"))?;
                let arguments = match obj.get("arguments") {
                    None | Some(Value::Null) => json!({}),
                    Some(Value::Object(_)) => obj.get("arguments").cloned().unwrap_or_else(|| json!({})),
                    Some(_) => return Err(invalid("arguments must be an object")),
                };
                let agent = self.ensure_agent("client");
                tools::call(self.control, agent, name, &arguments).map_err(invalid)
            }
            other => Err((ERR_METHOD, format!("method not found: {other}"))),
        }
    }

    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => return Some(error_line(Value::Null, ERR_PARSE, format!("parse error: {error}"))),
        };
        let Some(obj) = value.as_object() else {
            return Some(error_line(Value::Null, ERR_REQUEST, "invalid request".to_owned()));
        };
        let id_present = obj.contains_key("id");
        let id = obj.get("id").cloned().unwrap_or(Value::Null);
        let valid_version = obj.get("jsonrpc").and_then(Value::as_str) == Some("2.0");
        let method = obj.get("method").and_then(Value::as_str);
        if !valid_version || method.is_none() {
            if !id_present {
                return None;
            }
            return Some(error_line(id, ERR_REQUEST, "invalid request".to_owned()));
        }
        if !id_present {
            return None;
        }
        let method = method.unwrap_or_default();
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        match self.dispatch(method, params) {
            Ok(result) => Some(result_line(id, result)),
            Err((code, message)) => Some(error_line(id, code, message)),
        }
    }
}

impl<C: Control> Drop for Session<'_, C> {
    fn drop(&mut self) {
        if let Some(agent) = self.agent {
            self.control.release_agent(agent);
        }
    }
}

fn invalid(message: impl Into<String>) -> (i64, String) {
    (ERR_PARAMS, message.into())
}

fn result_line(id: Value, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn error_line(id: Value, code: i64, message: String) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

fn read_message<R: BufRead>(reader: &mut R) -> io::Result<Option<String>> {
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if bytes.is_empty() {
                return Ok(None);
            }
            break;
        }
        let found = available.iter().position(|&b| b == b'\n');
        let take = found.unwrap_or(available.len());
        if bytes.len() + take > MAX_MESSAGE_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "message too large"));
        }
        bytes.extend_from_slice(&available[..take]);
        let used = if found.is_some() { take + 1 } else { take };
        reader.consume(used);
        if found.is_some() {
            break;
        }
    }
    let text =
        String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(Some(text.trim_end_matches('\r').to_owned()))
}

pub fn serve_io<C: Control, R: BufRead, W: Write>(
    control: &C,
    mut reader: R,
    writer: &mut W,
) -> io::Result<()> {
    let mut session = Session::new(control);
    while let Some(line) = read_message(&mut reader)? {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(response) = session.handle_line(&line) {
            writer.write_all(response.as_bytes())?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
    }
    Ok(())
}

pub fn serve_stdio<C: Control>(control: &C) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    serve_io(control, stdin.lock(), &mut out)
}
