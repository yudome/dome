use dome_core::{Ctx, Out, Result, Tool, register, xdg};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize, JsonSchema)]
pub struct OpenWith { target: String, app: String }

impl Tool for OpenWith {
    const NAME: &'static str = "open_with";
    const DESC: &'static str = "Open a path with a named app (desktop entry name or id).";
    fn say(&self) -> String { format!("open {} with {}", self.target, self.app) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let p = crate::path(&cx, &self.target);
        crate::guard(&cx, &p)?;
        let (id, exec) = find_app(&self.app).ok_or_else(|| anyhow::anyhow!("no app named {}", self.app))?;
        let argv = exec_line(&exec, &p.display().to_string());
        crate::open::spawn(&argv[0], &argv[1..].iter().map(String::as_str).collect::<Vec<_>>())?;
        Ok(format!("opened with {id}").into())
    }
}
register!(OpenWith);

fn app_dirs() -> Vec<PathBuf> {
    let mut v = vec![xdg("XDG_DATA_HOME", ".local/share").join("applications")];
    let sys = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    v.extend(sys.split(':').map(|d| PathBuf::from(d).join("applications")));
    v
}

pub fn find_app(name: &str) -> Option<(String, String)> {
    let n = name.to_lowercase();
    let mut best = None;
    for e in app_dirs().into_iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
        let id = e.file_name().to_string_lossy().trim_end_matches(".desktop").to_string();
        let Ok(s) = std::fs::read_to_string(e.path()) else { continue };
        let entry = s.split("\n[").next().unwrap_or("");
        let get = |k: &str| entry.lines().find_map(|l| l.strip_prefix(k).map(str::trim).map(String::from));
        let (Some(title), Some(exec)) = (get("Name="), get("Exec=")) else { continue };
        if get("NoDisplay=").as_deref() == Some("true") { continue }
        let (il, tl) = (id.to_lowercase(), title.to_lowercase());
        if il == n || tl == n || il.ends_with(&format!(".{n}")) { return Some((id, exec)) }
        if best.is_none() && (tl.contains(&n) || il.contains(&n)) { best = Some((id, exec)) }
    }
    best
}

pub fn exec_line(exec: &str, file: &str) -> Vec<String> {
    let mut out = vec![]; let mut put = false;
    for w in exec.split_whitespace() {
        match w {
            "%f" | "%F" | "%u" | "%U" => { out.push(file.to_string()); put = true }
            w if w.starts_with('%') => {}
            w => out.push(w.trim_matches('"').to_string()),
        }
    }
    if !put { out.push(file.into()) }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_desktop_entry_and_fills_exec() {
        let h = crate::testing::HOME.path();
        let d = h.join(".local/share/applications");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("org.gnome.Loupe.desktop"), "[Desktop Entry]\nName=Image Viewer\nExec=loupe %U\n[Desktop Action new]\nName=x\nExec=bad\n").unwrap();
        assert_eq!(find_app("loupe").unwrap().0, "org.gnome.Loupe");
        assert_eq!(find_app("image viewer").unwrap().1, "loupe %U");
        assert_eq!(exec_line("loupe %U", "/a b.png"), ["loupe", "/a b.png"]);
        assert_eq!(exec_line("gimp --new %i", "/x"), ["gimp", "--new", "/x"]);
    }
}
