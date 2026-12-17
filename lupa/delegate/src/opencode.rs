use crate::{
    is_edit_tool, spawn_foot, BudgetTracker, Event, Harness, HarnessError, Task, Usage, Visibility,
};
use lupa_mind::{Client, Error as MindError, Events, SessionSpec, ensure_free_model};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct OpencodeConfig {
    pub model: String,
    pub bin: String,
}

impl Default for OpencodeConfig {
    fn default() -> Self {
        Self {
            model: "opencode/deepseek-v4.1-flash-free".to_string(),
            bin: "opencode".to_string(),
        }
    }
}

pub struct OpencodeHarness {
    config: OpencodeConfig,
    child: Option<Child>,
    client: Option<Client>,
    events: Option<Events>,
    base_url: String,
    session_id: Option<String>,
    tracker: BudgetTracker,
    pending: VecDeque<Event>,
    started: bool,
    cancelled: bool,
}

impl OpencodeHarness {
    pub fn new(config: OpencodeConfig) -> Result<Self, HarnessError> {
        ensure_free_model(&config.model, None).map_err(map_mind_error)?;
        Ok(Self {
            config,
            child: None,
            client: None,
            events: None,
            base_url: String::new(),
            session_id: None,
            tracker: BudgetTracker::new(crate::Budget::default()),
            pending: VecDeque::new(),
            started: false,
            cancelled: false,
        })
    }

    fn kill_server(&mut self) {
        if let Some(mut child) = self.child.take() {
            match child.try_wait() {
                Ok(Some(_)) => {}
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
    }

    fn start_inner(&mut self, task: &Task) -> Result<(), HarnessError> {
        if self.started {
            return Err(HarnessError::InvalidConfig("harness already started".to_string()));
        }
        self.tracker = BudgetTracker::new(task.budget.clone());
        self.tracker.check_before_turn().map_err(HarnessError::BudgetExceeded)?;
        self.started = true;
        self.cancelled = false;
        self.pending.clear();

        let password = format!(
            "{:x}{:x}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let port = {
            let listener = TcpListener::bind(("127.0.0.1", 0))?;
            listener.local_addr()?.port()
        };
        let mut cmd = Command::new(&self.config.bin);
        cmd.args(["serve", "--hostname", "127.0.0.1", "--port", &port.to_string()])
            .env("OPENCODE_SERVER_PASSWORD", &password)
            .env("OPENCODE_DB", ":memory:")
            .current_dir(&task.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn()?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| HarnessError::Process("opencode serve stdout unavailable".to_string()))?;
        self.child = Some(child);
        self.base_url = format!("http://127.0.0.1:{port}");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let _ = tx.send(line.trim_end().to_owned());
                    }
                }
            }
        });
        let ready_deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let remaining = ready_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(HarnessError::Protocol(
                    "opencode server did not become ready before deadline".to_string(),
                ));
            }
            match rx.recv_timeout(remaining) {
                Ok(line) => {
                    if line.contains("server listening on") {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err(HarnessError::Protocol(
                        "opencode server did not become ready before deadline".to_string(),
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    let status = self.child.as_mut().and_then(|child| child.try_wait().ok()).flatten();
                    return Err(HarnessError::Process(format!(
                        "opencode serve exited early: {status:?}"
                    )));
                }
            }
        }

        let client = Client::new(&self.base_url, Some(&password), Duration::from_secs(15)).map_err(map_mind_error)?;
        ensure_free_model(&self.config.model, Some(&client)).map_err(map_mind_error)?;
        let spec = SessionSpec::new(self.config.model.clone())
            .title("lupa delegate")
            .directory(task.cwd.to_string_lossy().into_owned())
            .permissions(vec![json!({"action": "*", "resource": "*", "effect": "allow"})]);
        let session_id = client.create_session(&spec).map_err(map_mind_error)?;
        self.session_id = Some(session_id.clone());
        let events = client.events(&session_id).map_err(map_mind_error)?;
        if let Visibility::Terminal { color } = task.visibility {
            let args = vec![
                "--server".to_string(),
                self.base_url.clone(),
                "--session".to_string(),
                session_id.clone(),
            ];
            spawn_foot(
                color,
                &self.config.bin,
                &args,
                &task.cwd,
                &[("OPENCODE_SERVER_PASSWORD", password)],
            )?;
        }
        client.prompt(&session_id, &task.prompt).map_err(map_mind_error)?;
        self.events = Some(events);
        self.client = Some(client);
        Ok(())
    }
}

impl Harness for OpencodeHarness {
    fn start(&mut self, task: &Task) -> Result<(), HarnessError> {
        let result = self.start_inner(task);
        if result.is_err() {
            self.kill_server();
            self.events = None;
            self.client = None;
            self.session_id = None;
            self.started = false;
        }
        result
    }

    fn next_event(&mut self, timeout: Duration) -> Result<Option<Event>, HarnessError> {
        if let Some(event) = self.pending.pop_front() {
            return Ok(Some(event));
        }
        let deadline = Instant::now() + timeout;
        loop {
            self.tracker.check().map_err(HarnessError::BudgetExceeded)?;
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            let request_remaining = deadline.saturating_duration_since(now);
            let budget_remaining = self.tracker.remaining();
            let wait = if budget_remaining.is_zero() {
                Duration::from_millis(1).min(request_remaining)
            } else {
                request_remaining.min(budget_remaining)
            };
            let value = {
                let events = self.events.as_mut().ok_or(HarnessError::NotStarted)?;
                match events.next_event(wait, None) {
                    Ok(Some(value)) => value,
                    Ok(None) => {
                        self.tracker.check().map_err(HarnessError::BudgetExceeded)?;
                        continue;
                    }
                    Err(error) => return Err(map_mind_error(error)),
                }
            };
            let parsed = parse_opencode_event(&value, self.session_id.as_deref().unwrap_or(""))?;
            if let Some((turns, tokens)) = parsed.usage {
                self.tracker.add_turns(turns);
                self.tracker.add_tokens(tokens);
                if let Err(kind) = self.tracker.check() {
                    let _ = self.cancel();
                    return Err(HarnessError::BudgetExceeded(kind));
                }
            }
            for event in parsed.events {
                self.pending.push_back(event);
            }
            if let Some(event) = self.pending.pop_front() {
                return Ok(Some(event));
            }
        }
    }

    fn send(&mut self, message: &str) -> Result<(), HarnessError> {
        if let Err(kind) = self.tracker.check_before_turn() {
            let _ = self.cancel();
            return Err(HarnessError::BudgetExceeded(kind));
        }
        let session_id = self.session_id.clone().ok_or(HarnessError::NotStarted)?;
        let client = self.client.as_ref().ok_or(HarnessError::NotStarted)?;
        client.prompt(&session_id, message).map_err(map_mind_error)?;
        Ok(())
    }

    fn cancel(&mut self) -> Result<(), HarnessError> {
        if self.cancelled {
            return Ok(());
        }
        self.cancelled = true;
        if let (Some(client), Some(session_id)) = (self.client.as_ref(), self.session_id.clone()) {
            let _ = client.interrupt(&session_id);
        }
        Ok(())
    }

    fn usage(&self) -> Usage {
        self.tracker.usage()
    }
}

impl Drop for OpencodeHarness {
    fn drop(&mut self) {
        self.cancelled = true;
        self.events = None;
        self.client = None;
        self.kill_server();
    }
}

fn map_mind_error(error: MindError) -> HarnessError {
    match error {
        MindError::PaidModelRejected(model) => {
            HarnessError::InvalidConfig(format!("model {model} is not in the free allowlist"))
        }
        MindError::Protocol(message) if message == "event stream closed" => HarnessError::Process(message),
        MindError::Protocol(message) => HarnessError::Protocol(message),
        MindError::Json(message) => HarnessError::Protocol(format!("invalid opencode event json: {message}")),
        MindError::Backend(message) => HarnessError::Protocol(message),
        MindError::Cancelled => HarnessError::Protocol("cancelled".to_string()),
        other => HarnessError::Http(other.to_string()),
    }
}

#[derive(Default)]
struct OpencodeParsed {
    events: Vec<Event>,
    usage: Option<(u32, u64)>,
}

fn parse_opencode_event(
    value: &Value,
    session_id: &str,
) -> Result<OpencodeParsed, HarnessError> {
    let mut parsed = OpencodeParsed::default();
    let event_type = value.get("type").and_then(Value::as_str).unwrap_or("");
    let data = value.get("data").cloned().unwrap_or(Value::Null);
    if let Some(found) = data.get("sessionID").and_then(Value::as_str)
        && found != session_id
    {
        return Ok(parsed);
    }
    match event_type {
        "session.text.delta" => {
            if let Some(delta) = data.get("delta").and_then(Value::as_str)
                && !delta.is_empty()
            {
                parsed.events.push(Event::Text(delta.to_string()));
            }
        }
        "session.tool.called" => {
            let name = data
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let input = data.get("input").cloned().unwrap_or(Value::Null);
            parsed.events.push(Event::ToolUse {
                name: name.clone(),
                input: input.to_string(),
            });
            if is_edit_tool(&name)
                && let Some(path) = input
                    .get("path")
                    .or_else(|| input.get("filePath"))
                    .or_else(|| input.get("file_path"))
                    .and_then(Value::as_str)
            {
                parsed.events.push(Event::FileEdit {
                    path: path.to_string(),
                });
            }
        }
        "session.step.ended" => {
            parsed.usage = Some((1, opencode_tokens(data.get("tokens"))));
        }
        "session.execution.succeeded" => parsed.events.push(Event::Done),
        "session.execution.failed" => {
            let message = data
                .get("error")
                .and_then(|error| {
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .or_else(|| error.as_str())
                })
                .unwrap_or("session execution failed")
                .to_string();
            parsed.events.push(Event::Error(message));
        }
        "session.execution.interrupted" => parsed
            .events
            .push(Event::Error("session execution interrupted".to_string())),
        _ => {}
    }
    Ok(parsed)
}

fn opencode_tokens(tokens: Option<&Value>) -> u64 {
    let Some(tokens) = tokens else {
        return 0;
    };
    let direct = ["input", "output", "reasoning"]
        .into_iter()
        .filter_map(|key| tokens.get(key).and_then(Value::as_u64))
        .fold(0u64, u64::saturating_add);
    let cache = tokens
        .get("cache")
        .map(|cache| {
            ["read", "write"]
                .into_iter()
                .filter_map(|key| cache.get(key).and_then(Value::as_u64))
                .fold(0u64, u64::saturating_add)
        })
        .unwrap_or(0);
    direct.saturating_add(cache)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_rejects_paid_model() {
        let error = OpencodeHarness::new(OpencodeConfig {
            model: "opencode-go/glm-5.4".to_string(),
            ..OpencodeConfig::default()
        })
        .err()
        .expect("paid model rejected");
        assert!(error.to_string().contains("free allowlist"));
        let ok = OpencodeHarness::new(OpencodeConfig::default());
        assert!(ok.is_ok());
    }

    #[test]
    fn parses_recorded_event_fixture() {
        let fixture = include_str!("../tests/fixtures/opencode_events.jsonl");
        let mut events = Vec::new();
        let mut total_turns = 0u32;
        let mut total_tokens = 0u64;
        for line in fixture.lines().filter(|l| !l.trim().is_empty()) {
            let value: Value = serde_json::from_str(line).expect("fixture json");
            let parsed = parse_opencode_event(&value, "ses_fixture_001").expect("parses");
            if let Some((turns, tokens)) = parsed.usage {
                total_turns += turns;
                total_tokens += tokens;
            }
            events.extend(parsed.events);
        }
        assert_eq!(total_turns, 1);
        assert_eq!(total_tokens, 52);
        assert!(events.iter().any(|e| matches!(e, Event::Text(t) if t == "pong")));
        assert!(events.iter().any(|e| matches!(e, Event::ToolUse { name, .. } if name == "write")));
        assert!(events.iter().any(|e| matches!(e, Event::FileEdit { path } if path == "/tmp/project/greeting.txt")));
        assert!(matches!(events.last(), Some(Event::Done)));
    }

    #[test]
    fn ignores_other_sessions() {
        let value: Value = serde_json::from_str(
            r#"{"type":"session.text.delta","data":{"sessionID":"ses_other","delta":"nope"}}"#,
        )
        .expect("json");
        let parsed = parse_opencode_event(&value, "ses_mine").expect("parses");
        assert!(parsed.events.is_empty());
    }
}
