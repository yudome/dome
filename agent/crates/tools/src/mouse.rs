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
    #[schemars(description = "Only this word in it.")] word: Option<String>,
    x: Option<i32>, y: Option<i32>,
    #[schemars(description = "Drag end, or to_x, to_y.")] to_id: Option<u32>,
    to_x: Option<i32>, to_y: Option<i32>,
    #[schemars(description = "Scroll steps, down is positive.")] #[serde(default)] dy: i32,
    #[serde(default)] dx: i32,
    #[schemars(required)] window: Option<String>,
    #[schemars(description = "Follow, each: until this text shows.")] until: Option<String>,
    #[schemars(description = "Follow, each: up to 60.")] seconds: Option<u64>,
}

async fn spot(cx: &Ctx, w: &str, id: Option<u32>, x: Option<i32>, y: Option<i32>) -> Result<Rect> {
    match (id, x, y) {
        (Some(id), _, _) => observe::fresh(cx, w, id).await,
        (None, Some(x), Some(y)) => Ok(Rect { x, y, w: 1, h: 1 }),
        _ => anyhow::bail!("give id or x and y"),
    }
}

fn inside(line: Rect, label: &str, word: &str) -> Option<Rect> {
    let at = label.match_indices(word).find(|(i, m)| !label[..*i].ends_with(char::is_alphanumeric) && !label[i + m.len()..].starts_with(char::is_alphanumeric)).map(|m| m.0).or_else(|| label.find(word))?;
    let (all, before, len) = (label.chars().count() as i32, label[..at].chars().count() as i32, word.chars().count() as i32);
    (len > 0).then(|| Rect { x: line.x + line.w * before / all, w: (line.w * len / all).max(1), ..line })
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
        let (mut last, mut moves, mut seen) = (None, 0, Instant::now());
        let mut like = observe::known(&w).and_then(|v| v.els.into_iter().find(|e| e.id == id));
        while Instant::now() < end {
            anyhow::ensure!(!cx.stopped(), "stopped");
            let v = observe::take(&cx, Some(&w)).await?;
            if let Some(t) = &self.until && v.els.iter().any(|e| observe::has(&e.label, t)) { return Ok(format!("saw {t:?} after {moves} moves").into()) }
            let near = |a: i32, b: i32| (a - b).abs() * 5 <= b.max(10);
            let same = |l: &dome_core::Element| v.els.iter().filter(|e| e.label == l.label && near(e.at.w, l.at.w) && near(e.at.h, l.at.h)).min_by_key(|e| { let (a, b) = (e.at.center(), l.at.center()); (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2) });
            let Some(e) = v.els.iter().find(|e| like.as_ref().map_or(id, |l| l.id) == e.id).or_else(|| like.as_ref().and_then(same)) else {
                if like.is_some() && seen.elapsed() < Duration::from_millis(600) { tokio::time::sleep(Duration::from_millis(30)).await; continue }
                return Ok(format!("element {id} left the window after {moves} moves").into())
            };
            (like, seen) = (Some(e.clone()), Instant::now());
            let at = e.at.center();
            if last != Some(at) { cx.input()?.send(&cx, &w, step(What::Hover, at, None, (0, 0))).await?; last = Some(at); moves += 1; } else { tokio::time::sleep(Duration::from_millis(30)).await }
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
    const DESC: &'static str = "Mouse on an element id; x,y only for an unlisted spot. follow keeps the pointer on a moving element. each clicks all like id, new ones too, until time is up.";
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
        let at = match (self.id, self.word.as_deref().filter(|t| !t.is_empty())) {
            (Some(id), Some(word)) => {
                let label = observe::known(&w).and_then(|v| v.els.into_iter().find(|e| e.id == id)).map(|e| e.label).unwrap_or_default();
                inside(at, &label, word).ok_or_else(|| anyhow::anyhow!("nothing was done: {word:?} is not in {id} {label:?}"))?
            }
            _ => at,
        };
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
        Ok(Out { text, target: origin.map(|o| Rect { x: over.x + o.x, y: over.y + o.y, ..over }), ..Default::default() })
    }
}
register!(Mouse);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_word_is_found_inside_its_line() {
        let line = Rect { x: 100, y: 10, w: 140, h: 20 };
        assert_eq!(inside(line, "let total = 0;", "total"), Some(Rect { x: 140, y: 10, w: 50, h: 20 }));
        assert_eq!(inside(line, "subtotal total", "total").unwrap().x, 190, "a whole word goes first");
        assert_eq!(inside(line, "let total = 0;", "sum"), None);
    }
}
