use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use std::{path::PathBuf, time::SystemTime};

#[derive(Deserialize, JsonSchema, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Kind { File, Dir }

#[derive(Deserialize, JsonSchema)]
pub struct Find {
    #[schemars(description = "Folder; default the current one. Accepts ~ and $PICTURES-style names.")]
    dir: Option<String>,
    #[schemars(description = "Glob like *.pdf or a part of the name.")]
    name: Option<String>,
    kind: Option<Kind>,
    #[schemars(description = "Newest first.")]
    #[serde(default)] newest: bool,
    limit: Option<usize>,
}

impl Tool for Find {
    const NAME: &'static str = "find";
    const DESC: &'static str = "Find files under a folder (4 levels deep), by glob or name part; newest=true sorts by time.";
    fn say(&self) -> String { format!("find {}", self.name.as_deref().unwrap_or("*")) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let root = crate::path(&cx, self.dir.as_deref().unwrap_or("."));
        crate::guard(&cx, &root)?;
        let pat = self.name.unwrap_or_default();
        let pat = if pat.contains(['*', '?']) { pat } else { format!("*{pat}*") };
        let mut hits: Vec<(SystemTime, PathBuf)> = vec![];
        walk(&root, 4, &mut |p, is_dir| {
            let ok = match self.kind { Some(Kind::File) => !is_dir, Some(Kind::Dir) => is_dir, None => true };
            if ok && crate::glob(&pat, &p.file_name().unwrap().to_string_lossy()) {
                hits.push((p.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH), p.to_path_buf()));
            }
        });
        if self.newest { hits.sort_by_key(|h| std::cmp::Reverse(h.0)) } else { hits.sort_by(|a, b| a.1.cmp(&b.1)) }
        let n = hits.len();
        let lim = self.limit.unwrap_or(30);
        let mut s: String = hits.iter().take(lim).map(|(_, p)| crate::rel(&cx, p) + "\n").collect();
        if n > lim { s += &format!("… {} more\n", n - lim) }
        Ok(if n == 0 { "none".into() } else { s.trim_end().into() })
    }
}
register!(Find);

pub fn walk(dir: &std::path::Path, depth: usize, f: &mut dyn FnMut(&std::path::Path, bool)) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if e.file_name().to_string_lossy().starts_with('.') { continue }
        let p = e.path();
        let d = e.file_type().is_ok_and(|t| t.is_dir());
        f(&p, d);
        if d && depth > 1 { walk(&p, depth - 1, f) }
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::*;
    #[tokio::test]
    async fn newest_screenshot() {
        let cx = cx("find");
        let s = cx.cwd.join("Pictures/Screenshots");
        std::fs::create_dir_all(&s).unwrap();
        for (i, n) in ["old.png", "new.png", "notes.txt"].iter().enumerate() {
            let p = s.join(n);
            std::fs::write(&p, "x").unwrap();
            let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 + i as u64 * 10);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        let (_, o) = run(&cx, "find", serde_json::json!({"dir":"Pictures","name":"*.png","newest":true,"limit":1})).await.unwrap();
        assert_eq!(o.text, "Pictures/Screenshots/new.png\n… 1 more");
        let (_, o) = run(&cx, "find", serde_json::json!({"name":"Screen","kind":"dir"})).await.unwrap();
        assert_eq!(o.text, "Pictures/Screenshots");
    }
}
