use crate::observe;
use dome_core::{Ctx, Out, Rect, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
enum What { Click, Double, Right, Middle, Hover, Drag, Scroll, Follow }

#[derive(Deserialize, JsonSchema)]
pub struct Mouse {
    #[serde(rename = "do")] what: What,
    #[schemars(description = "Element id from screen.")] id: Option<u32>,
    x: Option<i32>, y: Option<i32>,
    #[schemars(description = "Drag end: element id, or to_x and to_y.")] to_id: Option<u32>,
    to_x: Option<i32>, to_y: Option<i32>,
    #[schemars(description = "Scroll steps, down is positive.")] #[serde(default)] dy: i32,
    #[serde(default)] dx: i32,
    window: Option<String>,
    #[schemars(description = "Follow: stop when this text appears.")] until: Option<String>,
    #[schemars(description = "Follow: at most this long, up to 30.")] seconds: Option<u64>,
}

async fn spot(cx: &Ctx, w: &str, id: Option<u32>, x: Option<i32>, y: Option<i32>) -> Result<Rect> {
    match (id, x, y) {
        (Some(id), _, _) => observe::fresh(cx, w, id).await,
        (None, Some(x), Some(y)) => Ok(Rect { x, y, w: 1, h: 1 }),
        _ => anyhow::bail!("give id or x and y"),
    }
}

fn step(what: What, at: (i32, i32), to: Option<(i32, i32)>, d: (i32, i32)) -> Value {
    let (x, y) = at;
    match (what, to) {
        (What::Drag, Some((a, b))) => json!([{"do":"drag","x":x,"y":y,"toX":a,"toY":b}]),
        (What::Scroll, _) => json!([{"do":"scroll","x":x,"y":y,"dx":d.0,"dy":d.1}]),
        (What::Click | What::Double, _) => json!([{"do":"click","x":x,"y":y,"count": 1 + (what == What::Double) as u8}]),
        (What::Right, _) => json!([{"do":"click","x":x,"y":y,"button":"right"}]),
        (What::Middle, _) => json!([{"do":"click","x":x,"y":y,"button":"middle"}]),
        _ => json!([{"do":"move","x":x,"y":y}]),
    }
}

impl Mouse {
    async fn follow(self, cx: Ctx, w: String) -> Result<Out> {
        let id = self.id.ok_or_else(|| anyhow::anyhow!("follow needs an id"))?;
        let end = Instant::now() + Duration::from_secs(self.seconds.unwrap_or(10).clamp(1, 30));
        let (mut last, mut moves) = (None, 0);
        while Instant::now() < end {
            anyhow::ensure!(!cx.stopped(), "stopped");
            let v = observe::take(&cx, Some(&w)).await?;
            if let Some(t) = &self.until && v.els.iter().any(|e| observe::has(&e.label, t)) { return Ok(format!("saw {t:?} after {moves} moves").into()) }
            let Some(e) = v.els.iter().find(|e| e.id == id) else { return Ok(format!("element {id} left the window after {moves} moves").into()) };
            let at = e.at.center();
            if last != Some(at) { cx.input()?.send(&cx, &w, step(What::Hover, at, None, (0, 0))).await?; last = Some(at); moves += 1; }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        Ok(format!("time is up after {moves} moves{}", self.until.map(|t| format!(", {t:?} did not appear")).unwrap_or_default()).into())
    }
}

impl Tool for Mouse {
    const NAME: &'static str = "mouse";
    const DESC: &'static str = "Use the mouse in a window, on an element id from screen or a point x,y in the window. follow keeps the pointer on a moving element. Answers with what changed.";
    fn say(&self) -> String { format!("{:?} {}", self.what, self.id.map(|i| i.to_string()).unwrap_or_default()).to_lowercase() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let w = observe::window(&cx, self.window.clone()).await?;
        if self.what == What::Follow { return self.follow(cx, w).await }
        let at = if self.what == What::Scroll && self.id.is_none() && self.x.is_none() {
            let r = observe::bounds(&cx, &w).await?;
            Rect { x: 0, y: 0, w: r.w, h: r.h }
        } else { spot(&cx, &w, self.id, self.x, self.y).await? };
        let to = if self.what == What::Drag { Some(spot(&cx, &w, self.to_id, self.to_x, self.to_y).await?.center()) } else { None };
        if !matches!(self.what, What::Hover | What::Scroll) { crate::risk::click(&cx, &w, at.center(), to).await? }
        cx.input()?.send(&cx, &w, step(self.what, at.center(), to, (self.dx, self.dy))).await?;
        let (text, origin) = observe::after(&cx, &w).await;
        Ok(Out { text, target: origin.map(|o| Rect { x: at.x + o.x, y: at.y + o.y, ..at }), verified: false })
    }
}
register!(Mouse);
