use dome_core::{Ctx, home};
use std::path::{Path, PathBuf};

mod ask; mod bash; mod delegate; mod ids; mod keyboard; mod memory; mod mouse; mod observe; mod risk; mod say; mod show; mod steps;
mod type_text; mod verify; mod wait;
pub mod daemon;
pub mod files;
pub mod jobs;
pub mod open;

pub fn link() {}
pub use memory::line as memory_line;
pub use observe::{QUICK, named};
pub use risk::ADDED;

pub const RARE: &[(&str, &str)] = &[("jobs", "plan a request for later or on a schedule, list or remove planned ones"), ("memory", "find or save lessons, skills and preferences"), ("wait", "until something appears or is gone"),
    ("type", "text into one field, when steps does not fit"), ("keyboard", "hold a key, or many keys"), ("settings", "default and startup apps, themes, wallpaper"), ("vm", "virtual machines"), ("delegate", "coding requests"), ("choose", "let the user pick one of a few things, or type an answer, when you cannot tell"), ("show", "teach the user where things are by pointing at them"), ("undo", "take back a file change")];

pub fn path(cx: &Ctx, s: &str) -> PathBuf {
    let s = s.trim();
    let p = if let Some(r) = s.strip_prefix("~") { home().join(r.trim_start_matches('/')) }
    else if let Some(r) = s.strip_prefix('$') {
        let (name, rest) = r.split_once('/').unwrap_or((r, ""));
        user_dir(name).map(|d| d.join(rest)).unwrap_or_else(|| PathBuf::from(s))
    } else { PathBuf::from(s) };
    if p.is_absolute() { p } else { cx.cwd.join(p) }
}

pub fn rel(cx: &Ctx, p: &Path) -> String {
    if let Ok(r) = p.strip_prefix(&cx.cwd) { return r.display().to_string() }
    if let Ok(r) = p.strip_prefix(home()) { return format!("~/{}", r.display()) }
    p.display().to_string()
}

fn user_dir(name: &str) -> Option<PathBuf> {
    let name = name.to_uppercase();
    let key = format!("XDG_{name}_DIR=");
    let conf = std::fs::read_to_string(dome_core::xdg("XDG_CONFIG_HOME", ".config").join("user-dirs.dirs")).unwrap_or_default();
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

#[cfg(test)]
pub mod testing {
    use dome_core::*;
    use std::sync::{Arc, LazyLock, Mutex};

    pub static HOME: LazyLock<tempfile::TempDir> = LazyLock::new(|| {
        let d = tempfile::tempdir().unwrap();
        unsafe {
            std::env::set_var("HOME", d.path());
            std::env::set_var("XDG_CONFIG_HOME", d.path().join(".config"));
            std::env::set_var("XDG_DATA_HOME", d.path().join(".local/share"));
        }
        std::fs::create_dir_all(d.path().join(".config")).unwrap();
        std::fs::write(d.path().join(".config/user-dirs.dirs"),
            "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\nXDG_DOCUMENTS_DIR=\"$HOME/Docs\"\n").unwrap();
        d
    });

    pub struct Yes(pub bool, pub Mutex<Vec<String>>);
    impl Confirm for Yes {
        fn ask<'a>(&'a self, _: Front, q: &'a str) -> futures::future::BoxFuture<'a, bool> {
            self.1.lock().unwrap().push(q.into()); Box::pin(async move { self.0 })
        }
    }

    pub fn cx(name: &str) -> Ctx { answering(name, true) }

    pub fn answering(name: &str, yes: bool) -> Ctx {
        let root = HOME.path().join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let s = Shared { mem: dome_memory::Store::ram(), events: tokio::sync::broadcast::channel(64).0,
            confirm: Arc::new(Yes(yes, Mutex::new(vec![]))), screen: None, input: None, state_dir: root.join(".state"), stop: Default::default(), park: Default::default(), steer: Default::default() };
        Ctx { s: Arc::new(s), cwd: root, from: Front::Cli, since: 0, task: "t/1".into(), private: false, log: Default::default() }
    }

    pub async fn run(cx: &Ctx, name: &str, args: serde_json::Value) -> Result<(Tier, Out)> {
        let t = registry().into_iter().find(|t| t.spec().name == name).unwrap();
        let (tier, _, r) = t.prepare(args, cx)?;
        Ok((tier, r.await?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_expand() {
        let cx = testing::cx("paths");
        let h = testing::HOME.path();
        assert_eq!(path(&cx, "~/x"), h.join("x"));
        assert_eq!(path(&cx, "$DOWNLOAD/a.pdf"), h.join("Downloads/a.pdf"));
        assert_eq!(path(&cx, "$DOCUMENTS"), h.join("Docs"));
        assert_eq!(path(&cx, "sub/f"), cx.cwd.join("sub/f"));
    }
}

#[cfg(test)]
mod size {
    #[test]
    fn tool_list_is_compact() {
        let specs: Vec<_> = dome_core::registry().iter().filter(|t| t.spec().name != "bash").chain(&crate::daemon::all()).map(|t| { let s = t.spec(); serde_json::json!({"name": s.name, "description": s.desc, "parameters": s.schema}) }).collect();
        let n = specs.iter().filter(|s| !crate::RARE.iter().any(|r| s["name"] == r.0)).map(|s| s.to_string().len()).sum::<usize>();
        println!("tool list: {} tools, {n} chars (~{} tokens)", specs.len(), n / 4);
        assert!(n < 6850, "{n}");
        assert!(specs.iter().find(|s| s["name"] == "memory").unwrap()["parameters"]["properties"]["title"].is_object(), "an input called title stays");
        for name in ["mouse", "keyboard", "type"] {
            let s = specs.iter().find(|s| s["name"] == name).unwrap();
            assert!(s["parameters"]["required"].as_array().unwrap().iter().any(|r| r == "window"), "{s}");
        }
    }
}
