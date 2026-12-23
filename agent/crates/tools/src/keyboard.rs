use crate::observe;
use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
pub struct Keyboard { keys: Vec<String>, #[schemars(description = "Hold, ms.")] #[serde(default)] hold: u32, #[schemars(required)] window: Option<String> }

impl Tool for Keyboard {
    const NAME: &'static str = "keyboard";
    const DESC: &'static str = "Press keys in order, like ctrl+s, Return, Down.";
    fn say(&self) -> String { format!("key {}", self.keys.join(" ")) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let w = observe::window(&cx, self.window).await?;
        anyhow::ensure!(self.hold <= 5000, "hold is at most 5000 ms; nothing was pressed");
        anyhow::ensure!(!self.keys.is_empty() && self.keys.len() <= 50, "give 1 to 50 keys");
        crate::type_text::moved();
        let begun = crate::daemon::now_ms();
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
        let mut now = observe::after(&cx, &w).await.0;
        if self.keys.iter().any(|k| k.eq_ignore_ascii_case("ctrl+s")) && let Ok(list) = cx.screen()?.windows().await && let Some(win) = list.iter().find(|x| x.id == w)
            && let Some(p) = crate::daemon::written(begun, &win.title).await { now = format!("Saved: {p} was written just now.\n{now}") }
        let copies = self.keys.iter().any(|k| ["ctrl+c", "ctrl+x", "ctrl+insert", "ctrl+shift+c"].contains(&k.to_lowercase().as_str()));
        Ok(match if copies { crate::daemon::copied(begun).await } else { None } {
            Some(Some(0)) => format!("The app copied an empty text, trying again will not help. If the text is on the screen, put it on the clipboard with clipboard do=copy. {now}"),
            Some(Some(n)) => format!("{now}\nCopied, {n} characters are on the clipboard now."),
            Some(None) => format!("Nothing was copied. {now}"),
            None => now,
        }.into())
    }
}
register!(Keyboard);
