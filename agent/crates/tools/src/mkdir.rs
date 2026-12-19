use dome_core::{Ctx, Out, Result, Tier, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Mkdir { path: String }

impl Tool for Mkdir {
    const NAME: &'static str = "mkdir";
    const DESC: &'static str = "Make a folder (and parents). Undoable.";
    fn tier(&self, cx: &Ctx) -> Tier { crate::home_tier(&[crate::path(cx, &self.path)]) }
    fn say(&self) -> String { format!("mkdir {}", self.path) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let p = crate::path(&cx, &self.path);
        crate::guard(&cx, &p)?;
        crate::mv::mkdirs(&cx, crate::log::batch(), &p)?;
        Ok("made".into())
    }
}
register!(Mkdir);
