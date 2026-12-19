use dome_core::{Act, Ctx, Out, Rect, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Click { id: Option<u32>, x: Option<i32>, y: Option<i32>, window: Option<String>, #[serde(default)] right: bool }

impl Tool for Click {
    const NAME: &'static str = "click";
    const DESC: &'static str = "Click element id (from screen) or point x,y.";
    fn say(&self) -> String { format!("click {}", self.id.map(|i| i.to_string()).unwrap_or_default()) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let w = crate::screen::window(self.window)?;
        let at = match (self.id, self.x, self.y) {
            (Some(id), _, _) => crate::screen::element(&w, id)?.at,
            (None, Some(x), Some(y)) => Rect { x, y, w: 1, h: 1 },
            _ => anyhow::bail!("give id or x and y"),
        };
        let (x, y) = at.center();
        cx.input()?.act(&w, Act::Click { x, y, button: self.right as u8 }).await?;
        Ok(Out { text: "clicked".into(), image: None, target: Some(at) })
    }
}
register!(Click);
