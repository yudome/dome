use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize, JsonSchema)]
pub struct Mime { path: String }

impl Tool for Mime {
    const NAME: &'static str = "mime";
    const DESC: &'static str = "MIME type of a file and its default app.";
    async fn run(self, cx: Ctx) -> Result<Out> {
        let p = crate::path(&cx, &self.path);
        let m = of(&p);
        let app = run("xdg-mime", &["query", "default", &m]).unwrap_or_default();
        Ok(format!("{m} default:{}", if app.is_empty() { "none" } else { &app }).into())
    }
}
register!(Mime);

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let o = std::process::Command::new(cmd).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

pub fn of(p: &Path) -> String {
    let s = p.display().to_string();
    run("xdg-mime", &["query", "filetype", &s]).or_else(|| run("file", &["-b", "--mime-type", &s])).filter(|m| !m.is_empty())
        .unwrap_or_else(|| match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
            "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "pdf" => "application/pdf", "txt" | "md" => "text/plain",
            "mp4" => "video/mp4", "mp3" => "audio/mpeg", _ => "application/octet-stream" }.into())
}
