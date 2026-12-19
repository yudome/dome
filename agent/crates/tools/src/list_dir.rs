use dome_core::{Ctx, Out, Result, Tool, clip, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct ListDir { dir: Option<String> }

impl Tool for ListDir {
    const NAME: &'static str = "list_dir";
    const DESC: &'static str = "List a folder (default current). Dirs end with /.";
    async fn run(self, cx: Ctx) -> Result<Out> {
        let d = crate::path(&cx, self.dir.as_deref().unwrap_or("."));
        crate::guard(&cx, &d)?;
        let mut v: Vec<String> = std::fs::read_dir(&d)?.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            match e.metadata() { Ok(m) if m.is_dir() => format!("{n}/"), Ok(m) => format!("{n} {}", size(m.len())), _ => n }
        }).collect();
        v.sort();
        Ok(if v.is_empty() { "empty".into() } else { clip(&v.join("\n"), 80).into() })
    }
}
register!(ListDir);

pub fn size(b: u64) -> String {
    match b { 0..1024 => format!("{b}B"), 1024..1_048_576 => format!("{}K", b / 1024),
        1_048_576..1_073_741_824 => format!("{:.1}M", b as f64 / 1_048_576.0), _ => format!("{:.1}G", b as f64 / 1_073_741_824.0) }
}

#[cfg(test)]
mod tests {
    use crate::testing::*;
    #[tokio::test]
    async fn lists() {
        let cx = cx("ls");
        std::fs::create_dir(cx.cwd.join("sub")).unwrap();
        std::fs::write(cx.cwd.join("a.txt"), vec![0u8; 2048]).unwrap();
        let (_, o) = run(&cx, "list_dir", serde_json::json!({})).await.unwrap();
        assert_eq!(o.text, "a.txt 2K\nsub/");
        assert!(run(&cx, "list_dir", serde_json::json!({"dir":".mem"})).await.is_err(), "memory folder refused");
    }
}
