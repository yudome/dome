use dome_core::{Act, Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Type { text: String, window: Option<String>, #[serde(default)] enter: bool }

impl Tool for Type {
    const NAME: &'static str = "type";
    const DESC: &'static str = "Type text into a window; enter=true presses Enter after.";
    fn say(&self) -> String { "typing".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let w = crate::screen::window(self.window)?;
        let i = cx.input()?;
        i.act(&w, Act::Type { text: self.text }).await?;
        if self.enter { i.act(&w, Act::Key { combo: "Return".into() }).await? }
        Ok("typed".into())
    }
}
register!(Type);
