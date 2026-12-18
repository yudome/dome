use std::fmt;
use std::fmt::Write as _;

use lupa_core::ids::AgentId;
use lupa_mind::Usage;

use crate::types::CursorState;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentAction {
    #[default]
    Idle,
    Move,
    Click,
    Hover,
    Type,
    Drag,
    Wait,
    Blocked,
}

impl AgentAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Move => "move",
            Self::Click => "click",
            Self::Hover => "hover",
            Self::Type => "type",
            Self::Drag => "drag",
            Self::Wait => "wait",
            Self::Blocked => "blocked",
        }
    }
}

impl fmt::Display for AgentAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentState {
    pub id: AgentId,
    pub name: String,
    pub color: u8,
    pub status: String,
    pub action: AgentAction,
    pub window: u64,
    pub steps: u32,
    pub tokens: Usage,
    pub cursor: CursorState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmState {
    pub id: String,
    pub agent: AgentId,
    pub action: String,
    pub deadline_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LupaState {
    pub agents: Vec<AgentState>,
    pub confirm: Option<ConfirmState>,
    pub autonomous: bool,
}

pub trait StateSink: Send + Sync {
    fn publish(&self, state: &LupaState);
}

impl LupaState {
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(256);
        out.push_str("{\"agents\":[");
        for (index, agent) in self.agents.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"id\":");
            write_json_string(&mut out, &agent.id.to_string());
            out.push_str(",\"name\":");
            write_json_string(&mut out, &agent.name);
            let _ = write!(out, ",\"color\":{}", agent.color);
            out.push_str(",\"status\":");
            write_json_string(&mut out, &agent.status);
            out.push_str(",\"action\":");
            write_json_string(&mut out, agent.action.as_str());
            out.push_str(",\"window\":");
            write_json_string(&mut out, &agent.window.to_string());
            let _ = write!(out, ",\"steps\":{}", agent.steps);
            out.push_str(",\"tokens\":{\"input\":");
            let _ = write!(out, "{}", agent.tokens.input_tokens);
            out.push_str(",\"output\":");
            let _ = write!(out, "{}", agent.tokens.output_tokens);
            out.push_str(",\"cached\":");
            let _ = write!(out, "{}", agent.tokens.cached_tokens);
            out.push_str("},\"cursor\":{\"x\":");
            write_json_number(&mut out, agent.cursor.x);
            out.push_str(",\"y\":");
            write_json_number(&mut out, agent.cursor.y);
            let _ = write!(out, ",\"visible\":{}", agent.cursor.visible);
            out.push_str("}}");
        }
        out.push_str("],\"confirm\":");
        match &self.confirm {
            Some(confirm) => {
                out.push_str("{\"id\":");
                write_json_string(&mut out, &confirm.id);
                out.push_str(",\"agent\":");
                write_json_string(&mut out, &confirm.agent.to_string());
                out.push_str(",\"action\":");
                write_json_string(&mut out, &confirm.action);
                let _ = write!(out, ",\"deadlineMs\":{}", confirm.deadline_ms);
                out.push('}');
            }
            None => out.push_str("null"),
        }
        let _ = write!(out, ",\"autonomous\":{}", self.autonomous);
        out.push('}');
        out
    }
}

fn write_json_number(out: &mut String, value: f32) {
    let value = if value.is_finite() { value as f64 } else { 0.0 };
    if value == 0.0 {
        out.push('0');
    } else {
        let _ = write!(out, "{value}");
    }
}

fn write_json_string(out: &mut String, value: &str) {
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
