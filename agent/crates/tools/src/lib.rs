use dome_core::{Ctx, Result, Tier, home};
use std::path::{Path, PathBuf};

mod bash; mod click; mod code_task; mod find; mod key; mod list_dir; mod memory_search; mod memory_write; mod mime;
mod mkdir; mod mv; mod open; mod open_with; mod organize; mod rename; mod screen; mod scroll; mod stat; mod trash;
mod type_text; mod undo; mod user_dir;
pub mod daemon;
pub mod log;

pub fn link() {}

pub fn path(cx: &Ctx, s: &str) -> PathBuf {
    let s = s.trim();
    let p = if let Some(r) = s.strip_prefix("~") { home().join(r.trim_start_matches('/')) }
    else if let Some(r) = s.strip_prefix('$') {
        let (name, rest) = r.split_once('/').unwrap_or((r, ""));
        user_dir::get(name).map(|d| d.join(rest)).unwrap_or_else(|| PathBuf::from(s))
    } else { PathBuf::from(s) };
    if p.is_absolute() { p } else { cx.cwd.join(p) }
}

pub fn guard(cx: &Ctx, p: &Path) -> Result<()> {
    let mem = cx.s.mem.dir();
    let canon = |x: &Path| x.canonicalize().unwrap_or_else(|_| x.to_path_buf());
    if canon(p).starts_with(canon(mem)) { anyhow::bail!("refused: dome's memory folder") }
    Ok(())
}

pub fn in_home(p: &Path) -> bool { p.starts_with(home()) }

pub fn home_tier(ps: &[PathBuf]) -> Tier { if ps.iter().all(|p| in_home(p)) { Tier::Undo } else { Tier::Confirm } }

pub fn rel(cx: &Ctx, p: &Path) -> String {
    if let Ok(r) = p.strip_prefix(&cx.cwd) { return r.display().to_string() }
    if let Ok(r) = p.strip_prefix(home()) { return format!("~/{}", r.display()) }
    p.display().to_string()
}

pub fn glob(pat: &str, s: &str) -> bool {
    fn m(p: &[char], s: &[char]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some('*'), _) => m(&p[1..], s) || (!s.is_empty() && m(p, &s[1..])),
            (Some('?'), Some(_)) => m(&p[1..], &s[1..]),
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b) && m(&p[1..], &s[1..]),
            _ => false,
        }
    }
    m(&pat.chars().collect::<Vec<_>>(), &s.chars().collect::<Vec<_>>())
}

pub fn expand(cx: &Ctx, s: &str) -> Result<Vec<PathBuf>> {
    let p = path(cx, s);
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if !name.contains(['*', '?']) { return Ok(vec![p]) }
    let dir = p.parent().unwrap();
    let mut v: Vec<_> = std::fs::read_dir(dir)?.flatten().map(|e| e.path())
        .filter(|x| glob(&name, &x.file_name().unwrap().to_string_lossy())).collect();
    v.sort();
    Ok(v)
}

#[cfg(test)]
pub mod testing {
    use dome_core::*;
    use std::sync::{Arc, LazyLock, Mutex, atomic::AtomicBool};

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

    pub fn cx(name: &str) -> Ctx {
        let root = HOME.path().join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let s = Shared { mem: Arc::new(dome_memory::Store::open(root.join(".mem")).unwrap()), events: tokio::sync::broadcast::channel(64).0,
            confirm: Arc::new(Yes(true, Mutex::new(vec![]))), screen: None, input: None, state_dir: root.join(".state"), stop: AtomicBool::new(false) };
        Ctx { s: Arc::new(s), cwd: root, from: Front::Cli }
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
    fn globs() {
        assert!(glob("*.pdf", "Report.PDF") && glob("a?c*", "abcde") && !glob("*.pdf", "a.png"));
    }
    #[test]
    fn paths_expand() {
        let cx = testing::cx("paths");
        let h = testing::HOME.path();
        assert_eq!(path(&cx, "~/x"), h.join("x"));
        assert_eq!(path(&cx, "$DOWNLOAD/a.pdf"), h.join("Downloads/a.pdf"));
        assert_eq!(path(&cx, "$DOCUMENTS"), h.join("Docs"));
        assert_eq!(path(&cx, "sub/f"), cx.cwd.join("sub/f"));
        assert!(guard(&cx, &cx.cwd.join(".mem/x.md")).is_err() && guard(&cx, &cx.cwd.join("ok")).is_ok());
        assert_eq!(home_tier(&[h.join("a")]), Tier::Undo);
        assert_eq!(home_tier(&["/etc/x".into()]), Tier::Confirm);
    }
}

#[cfg(test)]
mod size {
    #[test]
    fn tool_list_is_compact() {
        let specs: Vec<_> = dome_core::registry().iter().map(|t| { let s = t.spec(); serde_json::json!({"name": s.name, "description": s.desc, "parameters": s.schema}) }).collect();
        let n = serde_json::to_string(&specs).unwrap().len();
        println!("tool list: {} tools, {n} chars (~{} tokens)", specs.len(), n / 4);
        assert!(n < 7000, "{n}");
    }
}
