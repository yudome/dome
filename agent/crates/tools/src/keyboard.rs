use crate::observe;
use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
pub struct Keyboard { combo: String, #[schemars(description = "Hold for this many ms.")] #[serde(default)] hold: u32, window: Option<String> }

impl Tool for Keyboard {
    const NAME: &'static str = "keyboard";
    const DESC: &'static str = "Press a key combo like ctrl+s, Return, alt+Tab. Answers with what changed.";
    fn say(&self) -> String { format!("key {}", self.combo) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let w = observe::window(&cx, self.window).await?;
        crate::risk::key(&cx, &w, &self.combo).await?;
        cx.input()?.send(&cx, &w, json!([{"do":"key","keys":self.combo,"hold":self.hold}])).await?;
        Ok(observe::after(&cx, &w).await.0.into())
    }
}
register!(Keyboard);
