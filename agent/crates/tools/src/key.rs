use dome_core::{Act, Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Key { combo: String, window: Option<String> }

impl Tool for Key {
    const NAME: &'static str = "key";
    const DESC: &'static str = "Press a key combo like ctrl+s, Return, alt+Tab.";
    fn say(&self) -> String { format!("key {}", self.combo) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let w = crate::screen::window(self.window)?;
        cx.input()?.act(&w, Act::Key { combo: self.combo }).await?;
        Ok("ok".into())
    }
}
register!(Key);
