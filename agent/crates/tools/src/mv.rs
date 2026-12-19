use crate::log::{self, Op};
use dome_core::{Ctx, Out, Result, Tier, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize, JsonSchema)]
pub struct Move {
    #[schemars(description = "Paths; the last component may be a glob like $DOWNLOAD/*.pdf.")]
    from: Vec<String>,
    #[schemars(description = "Destination folder.")]
    to: String,
}

impl Tool for Move {
    const NAME: &'static str = "move";
    const DESC: &'static str = "Move files into a folder (made if missing). Globs allowed. Never overwrites. Undoable.";
    fn tier(&self, cx: &Ctx) -> Tier {
        let mut ps: Vec<PathBuf> = self.from.iter().map(|s| crate::path(cx, s)).collect();
        ps.push(crate::path(cx, &self.to));
        crate::home_tier(&ps)
    }
    fn say(&self) -> String { format!("move {} to {}", self.from.join(" "), self.to) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let to = crate::path(&cx, &self.to);
        crate::guard(&cx, &to)?;
        let mut files = vec![];
        for f in &self.from { files.extend(crate::expand(&cx, f)?) }
        anyhow::ensure!(!files.is_empty(), "nothing matches");
        let b = log::batch();
        mkdirs(&cx, b, &to)?;
        let mut n = 0; let mut skipped = vec![];
        for f in files {
            crate::guard(&cx, &f)?;
            let dest = to.join(f.file_name().unwrap());
            if dest.exists() { skipped.push(crate::rel(&cx, &dest)); continue }
            mv(&f, &dest)?;
            log::add(&cx, b, Op::Mv { from: f, to: dest })?;
            n += 1;
        }
        let mut s = format!("moved {n} to {}", crate::rel(&cx, &to));
        if !skipped.is_empty() { s += &format!("; skipped {} existing: {}", skipped.len(), skipped.join(" ")) }
        Ok(s.into())
    }
}
register!(Move);

pub fn mkdirs(cx: &Ctx, b: u128, d: &Path) -> Result<()> {
    let mut missing = vec![];
    let mut p = d;
    while !p.exists() { missing.push(p.to_path_buf()); p = p.parent().unwrap() }
    for m in missing.into_iter().rev() { std::fs::create_dir(&m)?; log::add(cx, b, Op::Mkdir { path: m })? }
    Ok(())
}

pub fn mv(from: &Path, to: &Path) -> Result<()> {
    if std::fs::rename(from, to).is_err() { std::fs::copy(from, to)?; std::fs::remove_file(from)? }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::testing::*;
    use dome_core::Tier;
    #[tokio::test]
    async fn pdfs_into_documents_then_undo() {
        let cx = cx("mv");
        let dl = cx.cwd.join("Downloads");
        std::fs::create_dir_all(&dl).unwrap();
        for n in ["a.pdf", "b.PDF", "c.png"] { std::fs::write(dl.join(n), n).unwrap() }
        let (tier, o) = run(&cx, "move", serde_json::json!({"from":["Downloads/*.pdf"],"to":"Docs/PDFs"})).await.unwrap();
        assert_eq!((tier, o.text.as_str()), (Tier::Undo, "moved 2 to Docs/PDFs"));
        assert!(cx.cwd.join("Docs/PDFs/b.PDF").exists() && dl.join("c.png").exists());
        std::fs::write(dl.join("a.pdf"), "new").unwrap();
        let (_, o) = run(&cx, "move", serde_json::json!({"from":["Downloads/a.pdf"],"to":"Docs/PDFs"})).await.unwrap();
        assert!(o.text.contains("skipped 1 existing"), "never overwrites: {}", o.text);
        std::fs::remove_file(dl.join("a.pdf")).unwrap();
        let (_, o) = run(&cx, "undo", serde_json::json!({})).await.unwrap();
        assert!(o.text.starts_with("undid 4"), "{}", o.text);
        assert!(dl.join("a.pdf").exists() && dl.join("b.PDF").exists() && !cx.cwd.join("Docs").exists());
        let (_, o) = run(&cx, "undo", serde_json::json!({})).await.unwrap();
        assert_eq!(o.text, "nothing to undo");
    }
    #[tokio::test]
    async fn outside_home_needs_confirm() {
        let cx = cx("mv2");
        let t = dome_core::registry().into_iter().find(|t| t.spec().name == "move").unwrap();
        let (tier, _, _) = t.prepare(serde_json::json!({"from":["/etc/hosts"],"to":"x"}), &cx).unwrap();
        assert_eq!(tier, Tier::Confirm);
    }
}
