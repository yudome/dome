use crate::log::{self, Op};
use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Undo {}

impl Tool for Undo {
    const NAME: &'static str = "undo";
    const DESC: &'static str = "Undo the last file change dome made.";
    async fn run(self, cx: Ctx) -> Result<Out> {
        let ops = log::pop(&cx)?;
        if ops.is_empty() { return Ok("nothing to undo".into()) }
        let (n, mut errs) = (ops.len(), vec![]);
        for op in ops {
            let r = match &op {
                Op::Mv { from, to } if from.exists() => Err(anyhow::anyhow!("{} is back already", from.display())),
                Op::Mv { from, to } => crate::mv::mv(to, from),
                Op::Mkdir { path } => std::fs::remove_dir(path).map_err(Into::into),
                Op::Trash { path } => crate::trash::restore(path),
            };
            if let Err(e) = r { errs.push(e.to_string()) }
        }
        Ok(if errs.is_empty() { format!("undid {n}") } else { format!("undid {} of {n}; {}", n - errs.len(), errs.join("; ")) }.into())
    }
}
register!(Undo);

#[cfg(test)]
mod tests {
    use crate::testing::*;
    #[tokio::test]
    async fn trash_then_undo_restores() {
        let cx = cx("trash");
        let f = cx.cwd.join("old.txt");
        std::fs::write(&f, "x").unwrap();
        let (_, o) = run(&cx, "trash", serde_json::json!({"paths":["old.txt"]})).await.unwrap();
        assert_eq!(o.text, "trashed 1");
        assert!(!f.exists());
        let (_, o) = run(&cx, "undo", serde_json::json!({})).await.unwrap();
        assert_eq!(o.text, "undid 1");
        assert!(f.exists());
    }
    #[tokio::test]
    async fn rename_mkdir_undo() {
        let cx = cx("ren");
        std::fs::write(cx.cwd.join("a.txt"), "x").unwrap();
        run(&cx, "rename", serde_json::json!({"path":"a.txt","new_name":"b.txt"})).await.unwrap();
        assert!(cx.cwd.join("b.txt").exists());
        run(&cx, "mkdir", serde_json::json!({"path":"x/y"})).await.unwrap();
        assert!(cx.cwd.join("x/y").is_dir());
        run(&cx, "undo", serde_json::json!({})).await.unwrap();
        assert!(!cx.cwd.join("x").exists(), "mkdir undone first");
        run(&cx, "undo", serde_json::json!({})).await.unwrap();
        assert!(cx.cwd.join("a.txt").exists());
    }
}
