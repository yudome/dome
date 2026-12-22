use crate::observe;
use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
pub struct Keyboard { keys: Vec<String>, #[schemars(description = "Hold each, ms, up to 5000. Rarely needed.")] #[serde(default)] hold: u32, #[schemars(required)] window: Option<String> }

impl Tool for Keyboard {
    const NAME: &'static str = "keyboard";
    const DESC: &'static str = "Press keys in order, one or many per call, like ctrl+s, Return, Down.";
    fn say(&self) -> String { format!("key {}", self.keys.join(" ")) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let w = observe::window(&cx, self.window).await?;
        anyhow::ensure!(self.hold <= 5000, "hold is at most 5000 ms; nothing was pressed");
        anyhow::ensure!(!self.keys.is_empty() && self.keys.len() <= 50, "give 1 to 50 keys");
        crate::type_text::moved();
        let mut steps = vec![];
        for (i, k) in self.keys.iter().enumerate() {
            if i > 0 && crate::risk::guarded(k) {
                cx.input()?.send(&cx, &w, std::mem::take(&mut steps).into()).await?;
                observe::after(&cx, &w).await;
            }
            crate::risk::key(&cx, &w, k).await?;
            steps.push(json!({"do":"key","keys":k,"hold":self.hold}));
        }
        cx.input()?.send(&cx, &w, steps.into()).await?;
        Ok(observe::after(&cx, &w).await.0.into())
    }
}
register!(Keyboard);
