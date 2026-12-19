use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Open { target: String }

impl Tool for Open {
    const NAME: &'static str = "open";
    const DESC: &'static str = "Open a path or URL with its default app (xdg-open).";
    fn say(&self) -> String { format!("open {}", self.target) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let t = if self.target.contains("://") { self.target } else {
            let p = crate::path(&cx, &self.target);
            crate::guard(&cx, &p)?;
            anyhow::ensure!(p.exists(), "not found: {}", crate::rel(&cx, &p));
            p.display().to_string()
        };
        spawn("xdg-open", &[&t])?;
        Ok("opened".into())
    }
}
register!(Open);

pub fn spawn(cmd: &str, args: &[&str]) -> Result<()> {
    use std::process::{Command, Stdio};
    Command::new(cmd).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    Ok(())
}
