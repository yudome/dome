use std::sync::Arc;
use std::time::Duration;

use lupa_mind::{
    Backend, Client, Error as MindError, OpencodeBackend, Request, Token, Usage,
};

use crate::shared::Shared;
use crate::AppError;

const GEMMA_TIMEOUT: Duration = Duration::from_secs(10);
const OPENCODE_DISCOVER_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrainSpec {
    Gemma,
    Opencode(String),
}

pub fn parse_spec(spec: Option<&str>) -> Result<BrainSpec, AppError> {
    let Some(spec) = spec.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(BrainSpec::Gemma);
    };
    if spec.eq_ignore_ascii_case("gemma") {
        return Ok(BrainSpec::Gemma);
    }
    let Some((provider, model)) = spec.split_once('/') else {
        return Err(AppError(format!(
            "invalid LUPA_BRAIN {spec:?}: use opencode/<free model>, opencode-go/<free model> or gemma"
        )));
    };
    if !matches!(provider, "opencode" | "opencode-go") {
        return Err(AppError(format!(
            "invalid LUPA_BRAIN {spec:?}: use opencode/<free model>, opencode-go/<free model> or gemma"
        )));
    }
    if model.trim().is_empty() {
        return Err(AppError(format!(
            "invalid LUPA_BRAIN {spec:?}: missing model"
        )));
    }
    Ok(BrainSpec::Opencode(spec.to_owned()))
}

pub fn from_spec(
    spec: Option<&str>,
    shared: Arc<Shared>,
) -> Result<Arc<dyn Backend + Send + Sync>, AppError> {
    match parse_spec(spec)? {
        BrainSpec::Gemma => {
            shared.log_app("brain: gemma");
            Ok(Arc::new(EngineBackend::new(shared)))
        }
        BrainSpec::Opencode(model) => {
            let client = Client::discover(OPENCODE_DISCOVER_TIMEOUT)
                .map_err(|error| AppError(format!("brain {model}: {error}")))?;
            let backend = opencode_backend(client, model.clone())?;
            shared.log_app(&format!("brain: {model}"));
            Ok(backend)
        }
    }
}

fn opencode_backend(
    client: Client,
    model: String,
) -> Result<Arc<dyn Backend + Send + Sync>, AppError> {
    let backend = OpencodeBackend::from_client(client, model.clone())
        .map_err(|error| AppError(format!("brain {model}: {error}")))?;
    Ok(Arc::new(backend))
}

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
            cached_tokens: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brain_spec_parses_default_opencode_and_rejects_unknown() {
        assert_eq!(parse_spec(None).unwrap(), BrainSpec::Gemma);
        assert_eq!(parse_spec(Some("  ")).unwrap(), BrainSpec::Gemma);
        assert_eq!(parse_spec(Some("gemma")).unwrap(), BrainSpec::Gemma);
        assert_eq!(
            parse_spec(Some("opencode/nemotron-3.5-super-vl-free")).unwrap(),
            BrainSpec::Opencode("opencode/nemotron-3.5-super-vl-free".to_owned())
        );
        assert_eq!(
            parse_spec(Some("opencode-go/subq-savant-1.4-free")).unwrap(),
            BrainSpec::Opencode("opencode-go/subq-savant-1.4-free".to_owned())
        );
        assert!(parse_spec(Some("opencode/")).is_err());
        assert!(parse_spec(Some("openai/gpt-5")).is_err());
    }

    #[test]
    fn opencode_backend_builds_vision_and_text_models_without_network() {
        let client = Client::new("http://127.0.0.1:1", None, Duration::from_millis(50)).unwrap();
        let vision =
            opencode_backend(client, "opencode/nemotron-3.5-super-vl-free".to_owned()).unwrap();
        assert!(vision.accepts_images());
        let client = Client::new("http://127.0.0.1:1", None, Duration::from_millis(50)).unwrap();
        let text = opencode_backend(client, "opencode/mimo-v2.6-flash-free".to_owned()).unwrap();
        assert!(!text.accepts_images());
    }
}
