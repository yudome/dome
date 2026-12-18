use std::sync::Arc;
use std::time::Duration;

use lupa_mind::{Backend, Error as MindError, Request, Token, Usage};

use crate::shared::Shared;

const GEMMA_TIMEOUT: Duration = Duration::from_secs(10);

pub struct EngineBackend {
    shared: Arc<Shared>,
}

impl EngineBackend {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }
}

fn gemma_question(request: &Request, context: Option<&str>) -> String {
    let mut out = String::new();
    if !request.system.is_empty() {
        out.push_str(&request.system);
        out.push_str("\n\n");
    }
    for message in &request.messages {
        out.push_str(&message.content);
        out.push_str("\n\n");
    }
    if let Some(context) = context
        && !context.trim().is_empty()
    {
        out.push_str(context);
        out.push_str("\n\n");
    }
    out.push_str("Reply with only the required output.");
    out
}

impl Backend for EngineBackend {
    fn complete(
        &self,
        request: &Request,
        sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        if request.cancel.is_cancelled() {
            return Err(MindError::Cancelled);
        }
        let engine = self
            .shared
            .engine()
            .ok_or_else(|| MindError::Backend("engine unavailable".to_owned()))?;
        let action_grammar;
        let grammar = if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            None
        } else {
            action_grammar = request
                .grammar
                .clone()
                .unwrap_or_else(lupa_mind::action_grammar);
            Some(action_grammar.as_str())
        };
        if let Err(error) = self.shared.send_gemma_frame(&engine) {
            self.shared.log_app(&format!("ink frame: {error}"));
        }
        let context = self.shared.gemma_context_text();
        let _thinking = self.shared.thinking_guard();
        let answer = engine
            .ask_gemma(
                &gemma_question(request, context.as_deref()),
                grammar,
                GEMMA_TIMEOUT,
            )
            .map_err(MindError::Backend)?;
        drop(_thinking);
        if request.cancel.is_cancelled() {
            return Err(MindError::Cancelled);
        }
        let trimmed = answer.trim().to_owned();
        let input_tokens = request
            .messages
            .iter()
            .map(|message| message.content.split_whitespace().count() as u64)
            .sum();
        let output_tokens = trimmed.split_whitespace().count() as u64;
        sink(Token(trimmed));
        Ok(Usage {
            input_tokens,
            output_tokens,
        })
    }
}
