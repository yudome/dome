use crate::observe;
use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use std::time::{Duration, Instant};

#[derive(Deserialize, JsonSchema)]
pub struct Wait {
    #[schemars(description = "Text to wait for; without it, any change counts.")] text: Option<String>,
    #[schemars(description = "Wait until the text is gone.")] #[serde(default)] gone: bool,
    #[schemars(description = "At most this long, up to 60.")] seconds: Option<u64>,
    window: Option<String>,
}

impl Tool for Wait {
    const NAME: &'static str = "wait";
    const DESC: &'static str = "Watch a window until text appears, disappears, or anything changes.";
    fn say(&self) -> String { "Waiting for the screen".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let w = observe::window(&cx, self.window).await?;
        let end = Instant::now() + Duration::from_secs(self.seconds.unwrap_or(10).clamp(1, 60));
        let start = observe::take(&cx, Some(&w)).await?;
        let mut v = start.clone();
        loop {
            anyhow::ensure!(!cx.stopped(), "stopped");
            let met = match &self.text {
                Some(t) => v.els.iter().any(|e| observe::has(&e.label, t)) != self.gone,
                None => v.frame != start.frame && v.changed,
            };
            if met { return Ok(Out::sure(format!("yes\n{}", observe::list(&v)))) }
            if Instant::now() >= end { return Ok(Out::doubtful(format!("no, it did not happen in time\n{}", observe::list(&v)))) }
            let left = end.saturating_duration_since(Instant::now()).as_millis() as u64;
            v = observe::next(&cx, &w, left.clamp(1, 500), false).await?;
        }
    }
}
register!(Wait);
