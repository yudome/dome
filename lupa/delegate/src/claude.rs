use crate::{
    is_edit_tool, spawn_foot, wait_for_line, BudgetTracker, Event, Harness, HarnessError, Task,
    Usage, Visibility,
};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct ClaudeConfig {
    pub bin: String,
    pub model: Option<String>,
    pub permission_mode: Option<String>,
}

impl Default for ClaudeConfig {
    fn default() -> Self {
        Self {
            bin: "claude".to_string(),
            model: None,
            permission_mode: None,
        }
    }
}

pub struct ClaudeCodeHarness {
    config: ClaudeConfig,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    rx: Option<Receiver<String>>,
    tracker: BudgetTracker,
    pending: VecDeque<Event>,
    started: bool,
    cancelled: bool,
    visibility: Visibility,
    cwd: PathBuf,
    viewer_spawned: bool,
}

impl ClaudeCodeHarness {
    pub fn new(config: ClaudeConfig) -> Self {
        Self {
            config,
            child: None,
            stdin: None,
            rx: None,
            tracker: BudgetTracker::new(crate::Budget::default()),
            pending: VecDeque::new(),
            started: false,
            cancelled: false,
            visibility: Visibility::Headless,
            cwd: PathBuf::new(),
            viewer_spawned: false,
        }
    }

    pub(crate) fn spawn_viewer(&mut self, session_id: &str) -> Result<(), HarnessError> {
        let Visibility::Terminal { color } = self.visibility else {
            return Ok(());
        };
        if self.viewer_spawned {
            return Ok(());
        }
        self.viewer_spawned = true;
        let args = vec!["--resume".to_string(), session_id.to_string()];
        spawn_foot(color, &self.config.bin, &args, &self.cwd, &[])
    }

    fn command_args(&self) -> Vec<String> {
        let mut args = vec![
            "-p".to_string(),
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--input-format".to_string(),
            "stream-json".to_string(),
            "--verbose".to_string(),
        ];
        if let Some(model) = &self.config.model {
            args.push("--model".to_string());
            args.push(model.clone());
        }
        if let Some(mode) = &self.config.permission_mode {
            args.push("--permission-mode".to_string());
            args.push(mode.clone());
        }
        args
    }

    fn write_user_message(&mut self, message: &str) -> Result<(), HarnessError> {
        let stdin = self.stdin.as_mut().ok_or(HarnessError::NotStarted)?;
        let line = json!({
            "type": "user",
            "message": {
                "role": "user",
                "content": [{"type": "text", "text": message}]
            }
        })
        .to_string();
        writeln!(stdin, "{line}")?;
        stdin.flush()?;
        Ok(())
    }

    fn kill_child(&mut self) {
        self.stdin.take();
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
            return Err(HarnessError::InvalidConfig(
                "harness already started".to_string(),
            ));
        }
        self.tracker = BudgetTracker::new(task.budget.clone());
        self.tracker
            .check_before_turn()
            .map_err(HarnessError::BudgetExceeded)?;
        self.started = true;
        self.cancelled = false;
        self.viewer_spawned = false;
        self.visibility = task.visibility.clone();
        self.cwd = task.cwd.clone();
        self.pending.clear();

        let mut cmd = Command::new(&self.config.bin);
        cmd.args(self.command_args())
            .current_dir(&task.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| {
            HarnessError::Process("claude stdin was not piped".to_string())
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            HarnessError::Process("claude stdout was not piped".to_string())
        })?;
        if let Some(stderr) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    line.clear();
                }
            });
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                match line {
                    Ok(line) if !line.trim().is_empty() => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        });
        self.stdin = Some(stdin);
        self.rx = Some(rx);
        self.child = Some(child);
        self.write_user_message(&task.prompt)?;
        Ok(())
    }
}

impl Harness for ClaudeCodeHarness {
    fn start(&mut self, task: &Task) -> Result<(), HarnessError> {
        let result = self.start_inner(task);
        if result.is_err() {
            self.kill_child();
            self.stdin = None;
            self.rx = None;
            self.pending.clear();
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
            let line = {
                let rx = self.rx.as_ref().ok_or(HarnessError::NotStarted)?;
                match wait_for_line(rx, &self.tracker, deadline) {
                    Ok(Some(line)) => line,
                    Ok(None) => return Ok(None),
                    Err(error) => {
                        if matches!(error, HarnessError::BudgetExceeded(_)) {
                            let _ = self.cancel();
                        }
                        return Err(error);
                    }
                }
            };
            let parsed = parse_claude_line(&line)?;
            if let Some(session_id) = parsed.session_id {
                self.spawn_viewer(&session_id)?;
            }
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
        self.write_user_message(message)
    }

    fn cancel(&mut self) -> Result<(), HarnessError> {
        if self.cancelled {
            return Ok(());
        }
        self.cancelled = true;
        self.kill_child();
        Ok(())
    }

    fn usage(&self) -> Usage {
        self.tracker.usage()
    }
}

impl Drop for ClaudeCodeHarness {
    fn drop(&mut self) {
        self.cancelled = true;
        self.kill_child();
    }
}

#[derive(Default)]
struct ClaudeParsed {
    events: Vec<Event>,
    usage: Option<(u32, u64)>,
    session_id: Option<String>,
}

fn parse_claude_line(line: &str) -> Result<ClaudeParsed, HarnessError> {
    let value: Value = serde_json::from_str(line).map_err(|e| {
        HarnessError::Protocol(format!("invalid claude stream-json line: {e}"))
    })?;
    let mut parsed = ClaudeParsed::default();
    match value.get("type").and_then(Value::as_str).unwrap_or("") {
        "system" => {
            if value.get("subtype").and_then(Value::as_str) == Some("init") {
                parsed.session_id = value
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
        }
        "assistant" => {
            if let Some(blocks) = value
                .pointer("/message/content")
                .and_then(Value::as_array)
            {
                for block in blocks {
                    match block.get("type").and_then(Value::as_str).unwrap_or("") {
                        "text" => {
                            if let Some(text) = block.get("text").and_then(Value::as_str)
                                && !text.is_empty()
                            {
                                parsed.events.push(Event::Text(text.to_string()));
                            }
                        }
                        "tool_use" => {
                            let name = block
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let input_value =
                                block.get("input").cloned().unwrap_or(Value::Null);
                            let input = input_value.to_string();
                            parsed.events.push(Event::ToolUse {
                                name: name.clone(),
                                input,
                            });
                            if is_edit_tool(&name)
                                && let Some(path) = input_value
                                    .get("file_path")
                                    .or_else(|| input_value.get("path"))
                                    .and_then(Value::as_str)
                            {
                                parsed.events.push(Event::FileEdit {
                                    path: path.to_string(),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        "result" => {
            let is_error = value.get("is_error").and_then(Value::as_bool).unwrap_or(false)
                || value
                    .get("subtype")
                    .and_then(Value::as_str)
                    .is_some_and(|subtype| subtype != "success");
            let turns = value
                .get("num_turns")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(1);
            let tokens = usage_tokens(value.get("usage"));
            parsed.usage = Some((turns, tokens));
            if is_error {
                let message = value
                    .get("result")
                    .and_then(Value::as_str)
                    .or_else(|| value.get("error").and_then(Value::as_str))
                    .unwrap_or("claude reported an error")
                    .to_string();
                parsed.events.push(Event::Error(message));
            } else {
                parsed.events.push(Event::Done);
            }
        }
        _ => {}
    }
    Ok(parsed)
}

fn usage_tokens(usage: Option<&Value>) -> u64 {
    let Some(usage) = usage else {
        return 0;
    };
    [
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ]
    .into_iter()
    .filter_map(|key| usage.get(key).and_then(Value::as_u64))
    .fold(0u64, u64::saturating_add)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_recorded_stream_fixture() {
        let fixture = include_str!("../tests/fixtures/claude_stream.jsonl");
        let mut events = Vec::new();
        let mut session_id = None;
        let mut total_turns = 0u32;
        let mut total_tokens = 0u64;
        for line in fixture.lines().filter(|l| !l.trim().is_empty()) {
            let parsed = parse_claude_line(line).expect("fixture line parses");
            if parsed.session_id.is_some() {
                session_id = parsed.session_id;
            }
            if let Some((turns, tokens)) = parsed.usage {
                total_turns += turns;
                total_tokens += tokens;
            }
            events.extend(parsed.events);
        }
        assert_eq!(session_id.as_deref(), Some("sess_fixture_001"));
        assert_eq!(total_turns, 2);
        assert!(events.iter().any(|e| matches!(e, Event::Text(t) if t.contains("creating"))));
        assert!(events.iter().any(|e| matches!(e, Event::ToolUse { name, .. } if name == "Write")));
        assert!(events.iter().any(|e| matches!(e, Event::FileEdit { path } if path == "/tmp/project/greeting.txt")));
        assert!(matches!(events.last(), Some(Event::Done)));
        assert_eq!(total_tokens, 120);
    }

    #[test]
    fn command_args_include_stream_json_flags() {
        let harness = ClaudeCodeHarness::new(ClaudeConfig {
            model: Some("example-model".to_string()),
            permission_mode: Some("acceptEdits".to_string()),
            ..ClaudeConfig::default()
        });
        let args = harness.command_args();
        assert!(args.contains(&"-p".to_string()));
        assert!(args.windows(2).any(|w| w == ["--output-format", "stream-json"]));
        assert!(args.windows(2).any(|w| w == ["--input-format", "stream-json"]));
        assert!(args.windows(2).any(|w| w == ["--model", "example-model"]));
        assert!(args.windows(2).any(|w| w == ["--permission-mode", "acceptEdits"]));
    }

    #[test]
    fn parses_error_result() {
        let parsed = parse_claude_line(
            r#"{"type":"result","subtype":"error","is_error":true,"result":"denied","num_turns":1}"#,
        )
        .expect("parses");
        assert!(matches!(parsed.events.first(), Some(Event::Error(msg)) if msg == "denied"));
        assert_eq!(parsed.usage, Some((1, 0)));
    }
}
