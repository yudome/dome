use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Stat { path: String }

impl Tool for Stat {
    const NAME: &'static str = "stat";
    const DESC: &'static str = "Size, kind, modified time and MIME type of a path.";
    async fn run(self, cx: Ctx) -> Result<Out> {
        let p = crate::path(&cx, &self.path);
        crate::guard(&cx, &p)?;
        let m = std::fs::metadata(&p)?;
        let age = m.modified()?.elapsed().map(|d| d.as_secs()).unwrap_or(0);
        let ago = match age { 0..120 => format!("{age}s"), 120..7200 => format!("{}m", age / 60), 7200..172800 => format!("{}h", age / 3600), _ => format!("{}d", age / 86400) };
        let kind = if m.is_dir() { "dir".to_string() } else { crate::mime::of(&p) };
        Ok(format!("{kind} {} modified {ago} ago", crate::list_dir::size(m.len())).into())
    }
}
register!(Stat);
