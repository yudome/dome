use std::fmt;
use std::path::PathBuf;

pub use lupa_core::ids::AgentId;
pub use lupa_eyes::{Element, ElementId, ElementKind, Rect, WaitCondition};
use lupa_hands::Batch;

pub mod client;
pub mod server;
pub mod tools;
pub mod transport;

pub use client::{Client, ClientError, bridge_stdio, bridge_stream, content_text};
pub use server::{Session, serve_io, serve_stdio};
pub use transport::{ShutdownHandle, UnixServer, serve_connection};

pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const SERVER_NAME: &str = "lupa";
pub const SOCKET_NAME: &str = "lupa-mcp.sock";
pub const PALETTE_COLORS: u8 = 6;
pub const MAX_BATCH_OPS: usize = 64;
pub const MAX_TEXT_BYTES: usize = 32_768;
pub const MAX_QUERY_BYTES: usize = 1024;
pub const MAX_TIMEOUT_MS: u32 = 600_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentHandle {
    pub id: AgentId,
    pub color: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ack {
    pub accepted: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Elements {
    pub marks: String,
    pub elements: Vec<Element>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    pub id: u64,
    pub title: String,
    pub app: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitOutcome {
    Fired,
    Timeout,
}

impl WaitOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fired => "fired",
            Self::Timeout => "timeout",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlError(pub String);

impl ControlError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ControlError {}

impl From<String> for ControlError {
    fn from(message: String) -> Self {
        Self(message)
    }
}

pub trait Control: Send + Sync {
    fn register_agent(&self, name: &str) -> AgentHandle;
    fn release_agent(&self, agent: AgentHandle);
    fn submit(&self, agent: AgentHandle, batch: Batch, window: u64) -> Result<Ack, ControlError>;
    fn elements(&self, window: u64) -> Result<Elements, ControlError>;
    fn find(&self, window: u64, query: &str) -> Result<Vec<ElementId>, ControlError>;
    fn wait_for(
        &self,
        window: u64,
        condition: WaitCondition,
        timeout_ms: u32,
    ) -> Result<WaitOutcome, ControlError>;
    fn windows(&self) -> Vec<WindowInfo>;
    fn say(&self, text: &str) -> Result<(), ControlError>;
    fn stop(&self, agent: AgentHandle) -> Result<(), ControlError>;
}

pub fn socket_path() -> PathBuf {
    if let Some(path) = std::env::var_os("LUPA_MCP_SOCKET").filter(|value| !value.is_empty()) {
        return PathBuf::from(path);
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    dir.join(SOCKET_NAME)
}
