use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct MemorySearch { q: String, app: Option<String> }

impl Tool for MemorySearch {
    const NAME: &'static str = "memory_search";
    const DESC: &'static str = "Search your memory of skills, lessons and preferences.";
    async fn run(self, cx: Ctx) -> Result<Out> {
        let v = cx.s.mem.search(&self.q, self.app.as_deref(), 5);
        Ok(if v.is_empty() { "none".into() } else { v.iter().map(line).collect::<Vec<_>>().join("\n").into() })
    }
}
register!(MemorySearch);

pub fn line(m: &dome_memory::Memory) -> String {
    let app = if m.app.is_empty() { String::new() } else { format!(" [{}]", m.app) };
    format!("{} {}{app}: {}", m.kind, m.title, m.body.replace('\n', " / "))
}
