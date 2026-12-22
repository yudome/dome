use crate::observe;
use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
pub struct Type { text: String, window: Option<String>, #[serde(default)] enter: bool }

pub async fn write(cx: &Ctx, w: &str, text: &str, enter: bool) -> Result<()> {
    let i = cx.input()?;
    if text.contains('\n') || text.chars().count() > 300 { i.paste(cx, w, text).await? } else { i.send(cx, w, json!([{"do":"text","text":text}])).await? }
    if enter { i.send(cx, w, json!([{"do":"key","keys":"Return"}])).await? }
    Ok(())
}

impl Tool for Type {
    const NAME: &'static str = "type";
    const DESC: &'static str = "Type text into a window; enter=true presses Enter after. Answers with what changed.";
    fn say(&self) -> String { "typing".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let w = observe::window(&cx, self.window).await?;
        crate::risk::text(&cx, &w, &self.text, self.enter).await?;
        write(&cx, &w, &self.text, self.enter).await?;
        Ok(observe::after(&cx, &w).await.0.into())
    }
}
register!(Type);
