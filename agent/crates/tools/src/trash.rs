use crate::log::{self, Op};
use dome_core::{Ctx, Out, Result, Tier, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Trash { paths: Vec<String> }

impl Tool for Trash {
    const NAME: &'static str = "trash";
    const DESC: &'static str = "Move files to the Trash (globs allowed). Undoable.";
    fn tier(&self, cx: &Ctx) -> Tier { crate::home_tier(&self.paths.iter().map(|s| crate::path(cx, s)).collect::<Vec<_>>()) }
    fn say(&self) -> String { format!("trash {}", self.paths.join(" ")) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let b = log::batch();
        let mut n = 0;
        for s in &self.paths {
            for p in crate::expand(&cx, s)? {
                crate::guard(&cx, &p)?;
                ::trash::delete(&p)?;
                log::add(&cx, b, Op::Trash { path: p })?;
                n += 1;
            }
        }
        Ok(format!("trashed {n}").into())
    }
}
register!(Trash);

pub fn restore(path: &std::path::Path) -> Result<()> {
    let item = ::trash::os_limited::list()?.into_iter().filter(|i| i.original_path() == path)
        .max_by_key(|i| i.time_deleted).ok_or_else(|| anyhow::anyhow!("not in Trash: {}", path.display()))?;
    ::trash::os_limited::restore_all([item]).map_err(|e| anyhow::anyhow!("{e:?}"))
}
