use dome_core::{Ctx, Out, Result, Tool, home, register, xdg};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize, serde::Serialize, JsonSchema, Clone, Copy, Debug)]
#[serde(rename_all = "UPPERCASE")]
pub enum Name { Desktop, Download, Documents, Music, Pictures, Videos, Templates, Publicshare }

#[derive(Deserialize, JsonSchema)]
pub struct UserDir { name: Name }

impl Tool for UserDir {
    const NAME: &'static str = "user_dir";
    const DESC: &'static str = "Path of an XDG user folder. Paths in other tools also accept $NAME/... directly.";
    async fn run(self, cx: Ctx) -> Result<Out> {
        let n = serde_json::to_value(self.name)?.as_str().unwrap().to_string();
        Ok(crate::rel(&cx, &get(&n).unwrap()).into())
    }
}
register!(UserDir);

pub fn get(name: &str) -> Option<PathBuf> {
    let name = name.to_uppercase();
    let key = format!("XDG_{name}_DIR=");
    let conf = std::fs::read_to_string(xdg("XDG_CONFIG_HOME", ".config").join("user-dirs.dirs")).unwrap_or_default();
    if let Some(v) = conf.lines().find_map(|l| l.trim().strip_prefix(&key)) {
        let v = v.trim_matches('"').replace("$HOME", &home().display().to_string());
        return Some(PathBuf::from(v));
    }
    let d = match name.as_str() {
        "DESKTOP" => "Desktop", "DOWNLOAD" => "Downloads", "DOCUMENTS" => "Documents", "MUSIC" => "Music",
        "PICTURES" => "Pictures", "VIDEOS" => "Videos", "TEMPLATES" => "Templates", "PUBLICSHARE" => "Public", _ => return None,
    };
    Some(home().join(d))
}
