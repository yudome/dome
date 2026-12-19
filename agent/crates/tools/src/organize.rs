use crate::log::{self, Op};
use dome_core::{Ctx, Out, Result, Tier, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum By { Kind, Ext, Month }

#[derive(Deserialize, JsonSchema)]
pub struct Organize { dir: String, by: By }

fn plan(cx: &Ctx, o: &Organize) -> Result<BTreeMap<String, Vec<PathBuf>>> {
    let d = crate::path(cx, &o.dir);
    crate::guard(cx, &d)?;
    let mut m: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for e in std::fs::read_dir(&d)?.flatten() {
        let p = e.path();
        if !p.is_file() || e.file_name().to_string_lossy().starts_with('.') { continue }
        let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        let g = match o.by {
            By::Ext => if ext.is_empty() { "other".into() } else { ext },
            By::Kind => kind(&ext).into(),
            By::Month => month(p.metadata()?.modified()?),
        };
        m.entry(g).or_default().push(p);
    }
    Ok(m)
}

fn kind(ext: &str) -> &'static str {
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "heic" => "Images",
        "mp4" | "mkv" | "webm" | "mov" => "Videos", "mp3" | "flac" | "ogg" | "wav" | "m4a" => "Music",
        "pdf" | "doc" | "docx" | "odt" | "txt" | "md" | "epub" => "Documents",
        "xls" | "xlsx" | "ods" | "csv" => "Sheets", "zip" | "tar" | "gz" | "xz" | "zst" | "7z" | "rar" => "Archives",
        "deb" | "rpm" | "appimage" | "iso" | "img" => "Installers", _ => "Other",
    }
}

fn month(t: std::time::SystemTime) -> String {
    let days = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86400).unwrap_or(0) as i64;
    let z = days + 719468; let era = z.div_euclid(146097); let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{}-{m:02}", yoe + era * 400 + (m <= 2) as i64)
}

impl Tool for Organize {
    const NAME: &'static str = "organize";
    const DESC: &'static str = "Sort a folder's files into subfolders by kind, ext or month. Undoable.";
    fn tier(&self, cx: &Ctx) -> Tier {
        let n: usize = plan(cx, self).map(|m| m.values().map(Vec::len).sum()).unwrap_or(0);
        if n > 20 { Tier::Confirm } else { crate::home_tier(&[crate::path(cx, &self.dir)]) }
    }
    fn say(&self) -> String { format!("organize {}", self.dir) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let d = crate::path(&cx, &self.dir);
        let b = log::batch();
        let mut lines = vec![];
        for (g, files) in plan(&cx, &self)? {
            let to = d.join(&g);
            crate::mv::mkdirs(&cx, b, &to)?;
            let mut n = 0;
            for f in files {
                let dest = to.join(f.file_name().unwrap());
                if dest.exists() { continue }
                crate::mv::mv(&f, &dest)?;
                log::add(&cx, b, Op::Mv { from: f, to: dest })?;
                n += 1;
            }
            lines.push(format!("{g}/ {n}"));
        }
        Ok(if lines.is_empty() { "no files".into() } else { lines.join(", ").into() })
    }
}
register!(Organize);

#[cfg(test)]
mod tests {
    use crate::testing::*;
    #[tokio::test]
    async fn by_kind_and_undo() {
        let cx = cx("org");
        for n in ["a.png", "b.pdf", "c.zip", "d.png"] { std::fs::write(cx.cwd.join(n), "x").unwrap() }
        let (_, o) = run(&cx, "organize", serde_json::json!({"dir":".","by":"kind"})).await.unwrap();
        assert_eq!(o.text, "Archives/ 1, Documents/ 1, Images/ 2");
        run(&cx, "undo", serde_json::json!({})).await.unwrap();
        assert!(cx.cwd.join("a.png").exists() && !cx.cwd.join("Images").exists());
        assert_eq!(super::month(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_766_102_400)), "2025-12");
    }
}
