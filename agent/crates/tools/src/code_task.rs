use dome_core::{Act, Ctx, Out, Result, Tier, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize, JsonSchema)]
pub struct CodeTask {
    #[schemars(description = "Project folder.")]
    project: String,
    #[schemars(description = "The request, keeping the user's words.")]
    prompt: String,
}

impl Tool for CodeTask {
    const NAME: &'static str = "code_task";
    const DESC: &'static str = "Hand a coding request to the harness terminal for a project. You never write code yourself.";
    fn tier(&self, _: &Ctx) -> Tier { Tier::Confirm }
    fn say(&self) -> String { "Send to Pi".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let dir = crate::path(&cx, &self.project);
        anyhow::ensure!(dir.is_dir(), "no folder {}", crate::rel(&cx, &dir));
        let app_id = format!("dome.harness.{}", dir.file_name().unwrap().to_string_lossy());
        let find = || async { Ok::<_, anyhow::Error>(cx.screen()?.windows().await?.into_iter().find(|w| w.class == app_id)) };
        let mut win = find().await?;
        if win.is_none() {
            crate::open::spawn("xdg-terminal-exec", &[&format!("--app-id={app_id}"), &format!("--dir={}", dir.display()), "pi"])?;
            for _ in 0..50 { tokio::time::sleep(Duration::from_millis(100)).await; win = find().await?; if win.is_some() { break } }
        }
        let w = win.ok_or_else(|| anyhow::anyhow!("harness window {app_id} did not open"))?;
        let i = cx.input()?;
        i.act(&w.id, Act::Type { text: self.prompt }).await?;
        i.act(&w.id, Act::Key { combo: "Return".into() }).await?;
        Ok(Out { text: format!("sent to {app_id}"), image: None, target: Some(w.at) })
    }
}
register!(CodeTask);
