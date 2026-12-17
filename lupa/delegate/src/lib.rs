pub mod claude;
pub mod opencode;
pub mod verify;

pub use claude::{ClaudeCodeHarness, ClaudeConfig};
pub use opencode::{OpencodeConfig, OpencodeHarness};
pub use verify::{
    verify_loop, CancelToken, Criteria, ItemResult, StopReason, Verifier, VerifyContext,
    VerifySummary,
};

use std::fmt;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Visibility {
    Headless,
    Terminal { color: [u8; 3] },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Budget {
    pub max_turns: u32,
    pub max_tokens: u64,
    pub max_wall_time: Duration,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_turns: 20,
            max_tokens: 200_000,
            max_wall_time: Duration::from_secs(600),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub prompt: String,
    pub cwd: PathBuf,
    pub visibility: Visibility,
    pub budget: Budget,
}

impl Task {
    pub fn new(prompt: impl Into<String>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            prompt: prompt.into(),
            cwd: cwd.into(),
            visibility: Visibility::Headless,
            budget: Budget::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Text(String),
    ToolUse { name: String, input: String },
    FileEdit { path: String },
    Done,
    Error(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub turns: u32,
    pub tokens: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetKind {
    Turns,
    Tokens,
    WallTime,
}

impl fmt::Display for BudgetKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Turns => f.write_str("turns"),
            Self::Tokens => f.write_str("tokens"),
            Self::WallTime => f.write_str("wall time"),
        }
    }
}

#[derive(Debug)]
pub enum HarnessError {
    Io(std::io::Error),
    Http(String),
    Protocol(String),
    Process(String),
    NotStarted,
    BudgetExceeded(BudgetKind),
    InvalidConfig(String),
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io error: {e}"),
            Self::Http(e) => write!(f, "http error: {e}"),
            Self::Protocol(e) => write!(f, "protocol error: {e}"),
            Self::Process(e) => write!(f, "process error: {e}"),
            Self::NotStarted => f.write_str("harness not started"),
            Self::BudgetExceeded(k) => write!(f, "budget exceeded: {k}"),
            Self::InvalidConfig(e) => write!(f, "invalid config: {e}"),
        }
    }
}

impl std::error::Error for HarnessError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for HarnessError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

pub trait Harness: Send {
    fn start(&mut self, task: &Task) -> Result<(), HarnessError>;
    fn next_event(&mut self, timeout: Duration) -> Result<Option<Event>, HarnessError>;
    fn send(&mut self, message: &str) -> Result<(), HarnessError>;
    fn cancel(&mut self) -> Result<(), HarnessError>;
    fn usage(&self) -> Usage;
}

pub(crate) struct BudgetTracker {
    budget: Budget,
    started: Instant,
    turns: u32,
    tokens: u64,
}

impl BudgetTracker {
    pub(crate) fn new(budget: Budget) -> Self {
        Self {
            budget,
            started: Instant::now(),
            turns: 0,
            tokens: 0,
        }
    }

    pub(crate) fn add_turns(&mut self, turns: u32) {
        self.turns = self.turns.saturating_add(turns);
    }

    pub(crate) fn add_tokens(&mut self, tokens: u64) {
        self.tokens = self.tokens.saturating_add(tokens);
    }

    pub(crate) fn usage(&self) -> Usage {
        Usage {
            turns: self.turns,
            tokens: self.tokens,
        }
    }

    pub(crate) fn check(&self) -> Result<(), BudgetKind> {
        if self.turns > self.budget.max_turns {
            return Err(BudgetKind::Turns);
        }
        if self.tokens > self.budget.max_tokens {
            return Err(BudgetKind::Tokens);
        }
        if self.started.elapsed() > self.budget.max_wall_time {
            return Err(BudgetKind::WallTime);
        }
        Ok(())
    }

    pub(crate) fn check_before_turn(&self) -> Result<(), BudgetKind> {
        self.check()?;
        if self.turns >= self.budget.max_turns {
            return Err(BudgetKind::Turns);
        }
        Ok(())
    }

    pub(crate) fn remaining(&self) -> Duration {
        self.budget.max_wall_time.saturating_sub(self.started.elapsed())
    }
}

pub(crate) fn wait_for_line(
    rx: &mpsc::Receiver<String>,
    tracker: &BudgetTracker,
    deadline: Instant,
) -> Result<Option<String>, HarnessError> {
    tracker.check().map_err(HarnessError::BudgetExceeded)?;
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Ok(None);
        }
        let request_remaining = deadline.saturating_duration_since(now);
        let budget_remaining = tracker.remaining();
        if budget_remaining.is_zero() {
            tracker.check().map_err(HarnessError::BudgetExceeded)?;
            std::thread::sleep(Duration::from_millis(1).min(request_remaining));
            continue;
        }
        let wait = request_remaining.min(budget_remaining);
        match rx.recv_timeout(wait) {
            Ok(line) => return Ok(Some(line)),
            Err(RecvTimeoutError::Timeout) => {
                tracker.check().map_err(HarnessError::BudgetExceeded)?;
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(HarnessError::Process("event stream closed".into()));
            }
        }
    }
}

pub(crate) fn title_tag(color: [u8; 3]) -> String {
    format!("lupa-{:02x}{:02x}{:02x}", color[0], color[1], color[2])
}

pub(crate) fn foot_args(color: [u8; 3], program: &str, args: &[String]) -> Vec<String> {
    let tag = title_tag(color);
    let mut out = vec![
        "-T".to_string(),
        tag.clone(),
        "-a".to_string(),
        tag,
        program.to_string(),
    ];
    out.extend(args.iter().cloned());
    out
}

pub(crate) fn spawn_foot(
    color: [u8; 3],
    program: &str,
    args: &[String],
    cwd: &std::path::Path,
    envs: &[(&str, String)],
) -> Result<(), HarnessError> {
    let mut cmd = std::process::Command::new("foot");
    cmd.args(foot_args(color, program, args))
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    for (key, value) in envs {
        cmd.env(key, value);
    }
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub(crate) fn is_edit_tool(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "write" | "edit" | "multiedit" | "notebookedit" | "patch" | "apply_patch"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foot_args_include_title_tag() {
        let args = foot_args([255, 128, 0], "foot-prog", &["--flag".to_string()]);
        assert_eq!(
            args,
            vec![
                "-T",
                "lupa-ff8000",
                "-a",
                "lupa-ff8000",
                "foot-prog",
                "--flag"
            ]
        );
    }

    #[test]
    fn budget_tracker_enforces_limits() {
        let budget = Budget {
            max_turns: 2,
            max_tokens: 10,
            max_wall_time: Duration::from_secs(60),
        };
        let mut tracker = BudgetTracker::new(budget.clone());
        assert!(tracker.check_before_turn().is_ok());
        tracker.add_turns(2);
        assert_eq!(tracker.check(), Ok(()));
        assert_eq!(tracker.check_before_turn(), Err(BudgetKind::Turns));
        tracker.add_tokens(11);
        assert_eq!(tracker.check(), Err(BudgetKind::Tokens));
        let mut fresh = BudgetTracker::new(budget);
        fresh.add_tokens(11);
        assert_eq!(fresh.check(), Err(BudgetKind::Tokens));
    }
}
