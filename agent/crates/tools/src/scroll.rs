use dome_core::{Act, Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Scroll { dy: i32, #[serde(default)] x: i32, #[serde(default)] y: i32, window: Option<String> }

impl Tool for Scroll {
    const NAME: &'static str = "scroll";
    const DESC: &'static str = "Scroll a window by dy steps (negative is up), at x,y if given.";
    async fn run(self, cx: Ctx) -> Result<Out> {
        let w = crate::screen::window(self.window)?;
        cx.input()?.act(&w, Act::Scroll { x: self.x, y: self.y, dy: self.dy }).await?;
        Ok("ok".into())
    }
}
register!(Scroll);
