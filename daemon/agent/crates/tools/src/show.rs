use crate::observe;
use dome_core::{Ctx, Event, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize, JsonSchema)]
pub struct Show {
    #[schemars(description = "One short sentence.")] text: String,
    id: u32,
    #[schemars(description = "Draw a stroke from id to this one.")] to_id: Option<u32>,
    window: Option<String>,
}

fn reading(text: &str) -> Duration { Duration::from_millis((1200 + 45 * text.chars().count() as u64).min(6000)) }

impl Tool for Show {
    const NAME: &'static str = "show";
    const DESC: &'static str = "Point at an element and say what it is or what to do with it, to teach the user. Nothing is pressed. One call per step.";
    fn say(&self) -> String { "Showing you how".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let text = self.text.trim().to_string();
        anyhow::ensure!(!text.is_empty(), "say what it is");
        let w = observe::window(&cx, self.window.clone()).await?;
        let find = async |id: u32| -> Result<dome_core::Rect> { let at = observe::fresh(&cx, &w, id).await?; Ok(at.on(observe::bounds(&cx, &w).await?)) };
        let at = find(self.id).await?;
        let to = match self.to_id.filter(|i| *i > 0) { Some(id) => Some(find(id).await?), None => None };
        let wait = reading(&text);
        cx.emit(Event::Show { text, at, to });
        tokio::time::sleep(wait).await;
        Ok(Out::sure("shown"))
    }
}
register!(Show);

#[cfg(test)]
mod tests {
    #[test]
    fn a_step_stays_long_enough_to_read_but_not_forever() {
        assert!(super::reading("This is Quick Selection").as_millis() > 2000);
        assert_eq!(super::reading(&"x".repeat(900)).as_millis(), 6000);
    }
}
