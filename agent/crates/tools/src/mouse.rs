use crate::observe;
use dome_core::{Ctx, Out, Rect, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
enum What { Click, Double, Right, Middle, Hover, Drag, Scroll, Follow, Each }

#[derive(Deserialize, JsonSchema)]
pub struct Mouse {
    #[serde(rename = "do")] what: What,
    #[schemars(required, description = "0 with x,y.")] id: Option<u32>,
    x: Option<i32>, y: Option<i32>,
    #[schemars(description = "Drag end: element id, or to_x and to_y.")] to_id: Option<u32>,
    to_x: Option<i32>, to_y: Option<i32>,
    #[schemars(description = "Scroll steps, down is positive.")] #[serde(default)] dy: i32,
    #[serde(default)] dx: i32,
    #[schemars(required)] window: Option<String>,
    #[schemars(description = "Follow, each: stop when this text appears.")] until: Option<String>,
    #[schemars(description = "Follow, each: up to 60.")] seconds: Option<u64>,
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
        let end = Instant::now() + Duration::from_secs(self.seconds.unwrap_or(10).clamp(1, 60));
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

impl Mouse {
    async fn each(self, cx: Ctx, w: String) -> Result<Out> {
        let id = self.id.ok_or_else(|| anyhow::anyhow!("each needs the id of one of them"))?;
        let like = observe::known(&w).and_then(|v| v.els.into_iter().find(|e| e.id == id)).ok_or_else(|| anyhow::anyhow!("no element {id}; look again"))?;
        let near = |a: i32, b: i32| (a - b).abs() * 5 <= b.max(10);
        let end = Instant::now() + Duration::from_secs(self.seconds.unwrap_or(10).clamp(1, 60));
        let (mut done, mut clicks): (Vec<Rect>, u32) = (vec![], 0);
        while Instant::now() < end {
            anyhow::ensure!(!cx.stopped(), "stopped");
            let v = observe::take(&cx, Some(&w)).await?;
            if let Some(t) = &self.until && v.els.iter().any(|e| observe::has(&e.label, t)) { return Ok(format!("saw {t:?} after {clicks} clicks").into()) }
            let all: Vec<Rect> = v.els.iter().filter(|e| near(e.at.w, like.at.w) && near(e.at.h, like.at.h) && (like.label.chars().count() < 2 || e.label == like.label)).map(|e| e.at).collect();
            done.retain(|d| all.contains(d));
            let Some(at) = all.into_iter().find(|a| !done.contains(a)) else { tokio::time::sleep(Duration::from_millis(30)).await; continue };
            crate::risk::click(&cx, &w, at.center(), None).await?;
            cx.input()?.send(&cx, &w, step(What::Click, at.center(), None, (0, 0))).await?;
            done.push(at);
            clicks += 1;
        }
        Ok(format!("time is up after {clicks} clicks{}\n{}", self.until.map(|t| format!(", {t:?} did not appear")).unwrap_or_default(), observe::known(&w).map(|v| observe::list(&v)).unwrap_or_default()).into())
    }
}

impl Tool for Mouse {
    const NAME: &'static str = "mouse";
    const DESC: &'static str = "Use the mouse on an element id; x,y only for a spot that is not listed. follow keeps the pointer on a moving element. each clicks everything like id, also new ones, until time is up: for games and repeated buttons.";
    fn say(&self) -> String { format!("{:?} {}", self.what, self.id.map(|i| i.to_string()).unwrap_or_default()).to_lowercase() }
    async fn run(mut self, cx: Ctx) -> Result<Out> {
        self.id = self.id.filter(|i| *i > 0);
        anyhow::ensure!(self.what != What::Click || !observe::dead(&cx, self.id), "nothing was done: this same click changed nothing just now. It may be the wrong thing or already chosen; do something else");
        let w = observe::window(&cx, self.window.clone()).await?;
        if self.what == What::Follow { return self.follow(cx, w).await }
        if self.what == What::Each { return self.each(cx, w).await }
        let at = if self.what == What::Scroll && self.id.is_none() && self.x.is_none() {
            let r = observe::bounds(&cx, &w).await?;
            Rect { x: 0, y: 0, w: r.w, h: r.h }
        } else { spot(&cx, &w, self.id, self.x, self.y).await? };
        let to = if self.what == What::Drag { Some(spot(&cx, &w, self.to_id, self.to_x, self.to_y).await?.center()) } else { None };
        if !matches!(self.what, What::Hover | What::Scroll) { crate::risk::click(&cx, &w, at.center(), to).await? }
        if !matches!(self.what, What::Hover | What::Scroll) { crate::type_text::moved() }
        let hit = |e: &dome_core::Element| e.kind != "area" && at.x >= e.at.x && at.y >= e.at.y && at.x < e.at.x + e.at.w && at.y < e.at.y + e.at.h;
        let empty = self.id.is_none() && !matches!(self.what, What::Scroll | What::Drag) && observe::known(&w).is_some_and(|v| !v.els.is_empty() && !v.els.iter().any(hit));
        let over = observe::known(&w).and_then(|v| v.els.iter().filter(|e| hit(e)).map(|e| e.at).min_by_key(|r| r.w * r.h)).unwrap_or(at);
        cx.input()?.send(&cx, &w, step(self.what, at.center(), to, (self.dx, self.dy))).await?;
        let name = observe::known(&w).and_then(|v| v.els.iter().filter(|e| hit(e)).min_by_key(|e| e.at.w * e.at.h).map(|e| match observe::called(e, &v) { Some(n) => format!("the {} {n:?}", e.kind), None if e.label.is_empty() => format!("the {}", e.kind), None => format!("{:?}", e.label) })).unwrap_or_else(|| "a spot".into());
        observe::did(&cx, format!("{} {name}", match self.what { What::Click => "clicked", What::Double => "double clicked", What::Right => "right clicked", What::Middle => "middle clicked", What::Hover => "pointed at", What::Drag => "dragged", _ => "scrolled" }));
        let (mut text, origin) = observe::after(&cx, &w).await;
        if empty { text = format!("There is nothing listed at {},{}, it was an empty spot; use the id of an element. {text}", at.x, at.y) }
        Ok(Out { text, target: origin.map(|o| Rect { x: over.x + o.x, y: over.y + o.y, ..over }), verified: false })
    }
}
register!(Mouse);
