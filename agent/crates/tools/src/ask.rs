use dome_core::{Ctx, Out, Result, Tool, agent::DENIED, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Ask { #[schemars(description = "What exactly, and to whom.")] question: String }

impl Tool for Ask {
    const NAME: &'static str = "ask";
    const DESC: &'static str = "Ask the user yes or no in the chat. Do it right before you send a message or email, post, pay, or delete or change an account. files and system ask by themselves.";
    fn say(&self) -> String { "asking".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        anyhow::ensure!(!self.question.trim().is_empty(), "say what you want to do");
        if !cx.confirm(self.question.trim()).await { return Ok(DENIED.into()) }
        cx.log.lock().unwrap().leave = Some(self.question);
        Ok("the user said yes".to_string().into())
    }
}
register!(Ask);
