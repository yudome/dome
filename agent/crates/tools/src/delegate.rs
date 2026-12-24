use dome_core::{Ctx, Out, Result, Tier, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize, JsonSchema)]
pub struct Delegate {
    #[schemars(description = "Project folder.")]
    project: String,
    #[schemars(description = "The request, keeping the user's words.")]
    prompt: String,
}

impl Tool for Delegate {
    const NAME: &'static str = "delegate";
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
            use std::process::Stdio;
            tokio::process::Command::new("xdg-terminal-exec").args([&format!("--app-id={app_id}"), &format!("--dir={}", dir.display()), "pi"])
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
            for _ in 0..50 { tokio::time::sleep(Duration::from_millis(100)).await; win = find().await?; if win.is_some() { break } }
        }
        let w = win.ok_or_else(|| anyhow::anyhow!("harness window {app_id} did not open"))?;
        crate::type_text::write(&cx, &w.id, &self.prompt, true).await?;
        Ok(Out { text: format!("sent to {app_id}"), target: Some(w.at), ..Default::default() })
    }
}
register!(Delegate);
