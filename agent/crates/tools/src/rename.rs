use crate::log::{self, Op};
use dome_core::{Ctx, Out, Result, Tier, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Rename { path: String, new_name: String }

impl Tool for Rename {
    const NAME: &'static str = "rename";
    const DESC: &'static str = "Rename a file or folder in place. Never overwrites. Undoable.";
    fn tier(&self, cx: &Ctx) -> Tier { crate::home_tier(&[crate::path(cx, &self.path)]) }
    fn say(&self) -> String { format!("rename {} to {}", self.path, self.new_name) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        anyhow::ensure!(!self.new_name.contains('/'), "new_name is a name, not a path");
        let p = crate::path(&cx, &self.path);
        crate::guard(&cx, &p)?;
        let to = p.with_file_name(&self.new_name);
        anyhow::ensure!(!to.exists(), "{} exists", crate::rel(&cx, &to));
        std::fs::rename(&p, &to)?;
        log::add(&cx, log::batch(), Op::Mv { from: p, to })?;
        Ok("renamed".into())
    }
}
register!(Rename);
