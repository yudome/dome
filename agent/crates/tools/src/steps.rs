use crate::observe;
use dome_core::{Call, Ctx, DynTool, Each, Out, Reg, Result, Run, Spec, Tier};
use futures::future::BoxFuture;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Deserialize)]
struct Args { steps: Vec<Step>, #[serde(default)] window: Option<String> }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step { id: Option<u32>, on: Option<String>, text: Option<String>, key: Option<String> }

pub struct Steps;

fn parse(args: &Value) -> Result<(Vec<Call>, Option<String>)> {
    let a: Args = serde_json::from_value(args.clone()).map_err(|e| anyhow::anyhow!("bad args: {e}"))?;
    let mut calls = vec![];
    for s in a.steps {
        let n = calls.len();
        let at = match (s.id, s.on.filter(|o| !o.trim().is_empty())) { (Some(id), _) if id > 0 => Some(json!({"id": id})), (_, Some(on)) => Some(json!({"on": on})), _ => None };
        let mut add = |name: &str, args| calls.push(Call { id: String::new(), name: name.into(), args });
        match (s.text, at) {
            (Some(t), at) => { let mut a = at.unwrap_or_else(|| json!({"id": 0})); a["text"] = t.into(); add("type", a) }
            (None, Some(mut a)) => { a["do"] = "click".into(); add("mouse", a) }
            _ => {}
        }
        if let Some(k) = s.key { add("keyboard", json!({"keys": [k]})) }
        anyhow::ensure!(calls.len() > n, "nothing was done: a step needs an id, on, a text or a key");
    }
    anyhow::ensure!(!calls.is_empty(), "nothing was done: give at least one step");
    Ok((calls, a.window))
}

fn told(calls: &[Call]) -> String {
    let on = |c: &Call| if c.args["on"].is_string() { c.args["on"].to_string() } else { c.args["id"].to_string() };
    calls.iter().map(|c| match c.name.as_str() {
        "type" => format!("type {} in {}", c.args["text"], on(c)),
        "mouse" => format!("click {}", on(c)),
        _ => format!("press {}", c.args["keys"][0].as_str().unwrap_or("")),
    }).collect::<Vec<_>>().join(", ")
}

fn lost(w: &str, left: &[Call]) -> Option<usize> {
    let v = observe::known(w)?;
    left.iter().position(|c| c.args["id"].as_u64().is_some_and(|id| id > 0 && !v.els.iter().any(|e| e.id as u64 == id)))
}

async fn all(cx: &Ctx, mut calls: Vec<Call>, window: Option<String>, call: &Each<'_>) -> Result<Out> {
    let w = observe::window(cx, window.clone()).await.ok().or(window).unwrap_or_default();
    for c in &mut calls { c.args["window"] = json!(w) }
    let before = observe::known(&w).map(|v| observe::list(&v)).unwrap_or_default();
    let ids = |w: &str| observe::known(w).map(|v| v.els.iter().map(|e| e.id).collect::<Vec<_>>()).unwrap_or_default();
    let (mut last, mut idle, mut had) = (Out::default(), vec![], ids(&w));
    for i in 0..calls.len() {
        let next = if i == 0 { 0 } else { i + lost(&w, &calls[i..]).unwrap_or(0) };
        let mut c = calls[next].clone();
        let on = c.args.as_object_mut().and_then(|a| a.remove("on")).and_then(|o| o.as_str().map(String::from));
        let found = match (&on, observe::known(&w)) { (Some(on), Some(v)) => observe::labelled(&v, on, &had, c.name == "type").map(Some), (Some(_), None) => Err(anyhow::anyhow!("look first")), _ => Ok(None) };
        had = ids(&w);
        let ran = match found { Ok(id) => { if let Some(id) = id { c.args["id"] = id.into() } call(c).await } Err(e) => Err(e) };
        match ran {
            Ok(o) => last = o,
            Err(e) => {
                let e = e.to_string();
                let now = observe::known(&w).filter(|_| !e.contains("Now:\n")).map(|v| format!("\nNow:\n{}", observe::list(&v))).unwrap_or_default();
                anyhow::bail!("{e}\nStopped at: {}. Done: {}. Not done: {}.{now}", told(&calls[next..=next]), if i == 0 { "nothing".into() } else { told(&calls[..i]) }, told(&calls[i..]))
            }
        }
        if last.text.ends_with(observe::SAME) && i + 1 < calls.len() { idle.push(calls[i].clone()) }
    }
    let new: Vec<String> = observe::known(&w).map(|v| observe::list(&v)).unwrap_or_default().lines().filter(|l| !before.lines().any(|b| b == *l) && !last.text.contains(l)).map(String::from).collect();
    let part = |head: &str, t: String| if t.is_empty() { t } else { format!("\n{head}{t}") };
    last.text = format!("All done: {}. {}{}{}", told(&calls), last.text, part("Changed nothing: ", told(&idle)), part("Changed by the steps before:\n", new.join("\n")));
    Ok(last)
}

impl DynTool for Steps {
    fn spec(&self) -> Spec {
        Spec {
            name: "steps".into(),
            desc: "Several steps in one call: id clicks, id and text types, key presses.".into(),
            schema: json!({"type":"object","required":["steps","window"],"properties":{"window":{"type":"string"},"steps":{"type":"array","items":{"type":"object","properties":{"id":{"type":"integer"},"on":{"type":"string","description":"Or its label, even one that earlier steps bring up"},"text":{"type":"string"},"key":{"type":"string"}}}}}}),
        }
    }
    fn prepare(&self, args: Value, _: &Ctx) -> Result<(Tier, String, Run)> {
        parse(&args)?;
        anyhow::bail!("steps run only as part of a request")
    }
    fn each<'a>(&'a self, args: &Value, cx: &'a Ctx, call: &'a Each<'a>) -> Option<BoxFuture<'a, Result<Out>>> {
        let (calls, window) = parse(args).ok()?;
        Some(Box::pin(all(cx, calls, window, call)))
    }
}
dome_core::inventory::submit! { Reg(|| Arc::new(Steps)) }

#[cfg(test)]
mod tests {
    use crate::testing::*;
    use dome_core::*;
    use futures::future::BoxFuture;
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    struct Page { win: String, els: Mutex<Vec<Element>>, on: Mutex<u32>, new: Mutex<bool>, sent: Mutex<Vec<String>>, wipes: bool }
    impl Screen for Page {
        fn find<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Window>> { Box::pin(async { Ok(Window { id: self.win.clone(), ..Default::default() }) }) }
        fn windows(&self) -> BoxFuture<'_, Result<Vec<Window>>> { Box::pin(async { Ok(vec![]) }) }
        fn look<'a>(&'a self, _: Option<&'a str>) -> BoxFuture<'a, Result<View>> {
            let v = View { frame: 1, els: self.els.lock().unwrap().clone(), changed: std::mem::take(&mut *self.new.lock().unwrap()), win: Window { id: self.win.clone(), ..Default::default() } };
            Box::pin(async { Ok(v) })
        }
    }
    impl Input for Page {
        fn send<'a>(&'a self, _: &'a Ctx, _: &'a str, s: Value) -> BoxFuture<'a, Result<()>> {
            let (s, mut els) = (&s[0], self.els.lock().unwrap());
            match s["do"].as_str().unwrap() {
                "click" => {
                    *self.on.lock().unwrap() = els.iter().find(|e| json!(e.at.center().1) == s["y"]).map_or(0, |e| e.id);
                    let on = *self.on.lock().unwrap();
                    self.sent.lock().unwrap().push(format!("click {on}"));
                    if els.iter().any(|e| e.id == on && e.kind == "btn") {
                        if self.wipes { els.retain(|e| e.id == on) }
                        *self.new.lock().unwrap() = true;
                    }
                }
                "text" => {
                    self.sent.lock().unwrap().push(format!("text {}", s["text"].as_str().unwrap()));
                    let on = *self.on.lock().unwrap();
                    if let Some(e) = els.iter_mut().find(|e| e.id == on && e.kind == "field") { e.label = s["text"].as_str().unwrap().into(); *self.new.lock().unwrap() = true }
                }
                _ => self.sent.lock().unwrap().push(format!("key {}", s["keys"].as_str().unwrap())),
            }
            Box::pin(async { Ok(()) })
        }
        fn paste<'a>(&'a self, _: &'a Ctx, _: &'a str, _: &'a str) -> BoxFuture<'a, Result<()>> { Box::pin(async { Ok(()) }) }
    }

    async fn go(name: &str, save: &str, wipes: bool, yes: bool, steps: Value) -> (Ctx, Arc<Page>, Done, String) {
        let _one = crate::observe::tests::ONE.lock().await;
        let el = |id: u32, kind: &str, label: &str| Element { id, kind: kind.into(), label: label.into(), at: Rect { x: 0, y: id as i32 * 40, w: 100, h: 30 }, sure: 1.0, changed: false };
        let page = Arc::new(Page { win: format!("0xsteps{name}"), els: Mutex::new(vec![el(1, "field", ""), el(2, "field", ""), el(3, "text", "Notes"), el(4, "btn", save), el(5, "btn", "Next")]), on: Mutex::new(0), new: Mutex::new(false), sent: Mutex::new(vec![]), wipes });
        let c = answering(&format!("steps{name}"), yes);
        let mut s = Arc::try_unwrap(c.s).ok().unwrap();
        s.screen = Some(page.clone()); s.input = Some(page.clone());
        let cx = Ctx { s: Arc::new(s), ..c };
        let turn = |name: &str, args| Turn { calls: vec![Call { id: name.into(), name: name.into(), args }], ..Default::default() };
        let model = Arc::new(agent::Scripted(Mutex::new(vec![turn("steps", json!({"window": "page", "steps": steps})), turn("done", json!({})), turn("say", json!({"text": "Not all of it."}))])));
        let mut hist = vec![];
        let done = Agent::new(model, registry(), "").run(&cx, &mut hist, "Fill it in".into()).await.unwrap();
        let out = hist.iter().find_map(|m| match m { Msg::Tool { name, out, .. } if name == "steps" => Some(out.clone()), _ => None }).unwrap();
        (cx, page, done, out)
    }

    fn acts(cx: &Ctx) -> Vec<(String, bool)> { cx.log.lock().unwrap().acts.iter().filter(|a| !a.reads).map(|a| (a.tool.clone(), a.ok)).collect() }

    #[tokio::test]
    async fn all_steps_run_and_done_ends_it() {
        let (cx, page, done, out) = go("all", "Keep", false, true, json!([{"id": 1, "text": "Ana"}, {"id": 2, "text": "Vale", "key": "Tab"}, {"id": 4}])).await;
        assert_eq!(*page.sent.lock().unwrap(), ["click 1", "text Ana", "click 2", "text Vale", "key Tab", "click 4"]);
        assert_eq!(acts(&cx), [("type", true), ("type", true), ("keyboard", true), ("mouse", true)].map(|(t, ok)| (t.to_string(), ok)), "each is logged as itself");
        assert_eq!(cx.log.lock().unwrap().did.len(), 3);
        assert!(out.starts_with("All done: type \"Ana\" in 1, type \"Vale\" in 2, press Tab, click 4. sent. The window changed"), "{out}");
        assert!(out.contains("field \"Ana\"") && out.contains("Changed nothing: press Tab"), "{out}");
        assert_eq!((done.text.as_str(), done.end), ("", End::Completed));
    }

    #[tokio::test]
    async fn a_step_can_name_its_target() {
        let (cx, page, _, out) = go("named", "Keep", false, true, json!([{"id": 1, "text": "Ana"}, {"on": "keep"}, {"on": "Next"}])).await;
        assert_eq!(*page.sent.lock().unwrap(), ["click 1", "text Ana", "click 4", "click 5"], "{out}");
        assert_eq!(cx.log.lock().unwrap().acts.iter().filter(|a| a.tool == "mouse").map(|a| a.args["id"].clone()).collect::<Vec<_>>(), [json!(4), json!(5)]);
        let (_, page, _, out) = go("noname", "Keep", false, true, json!([{"id": 1, "text": "Ana"}, {"on": "Meals"}, {"on": "Next"}])).await;
        assert_eq!(page.sent.lock().unwrap().len(), 2);
        assert!(out.contains("nothing is called \"Meals\" here") && out.contains("Now:\n"), "{out}");
    }

    #[tokio::test]
    async fn the_first_failure_stops_the_rest() {
        let (cx, page, done, out) = go("fail", "Keep", false, true, json!([{"id": 1, "text": "Ana"}, {"id": 3, "text": "Vale"}, {"id": 4}])).await;
        assert!(!page.sent.lock().unwrap().contains(&"click 4".to_string()));
        assert_eq!(acts(&cx), [("type".to_string(), true), ("type".to_string(), false)]);
        assert!(out.contains("Done: type \"Ana\" in 1. Not done: type \"Vale\" in 3, click 4."), "{out}");
        assert!(out.contains("Now:\n1 field \"Ana\""), "{out}");
        assert_eq!(done.text, "Not all of it.", "done was refused");
    }

    #[tokio::test]
    async fn a_risky_step_asks_first() {
        let steps = json!([{"id": 1, "text": "Ana"}, {"id": 4}, {"id": 5}]);
        let (_, page, done, _) = go("yes", "Send", false, true, steps.clone()).await;
        assert!(page.sent.lock().unwrap().ends_with(&["click 4".into(), "click 5".into()]));
        assert_eq!(done.end, End::Completed);
        let (cx, page, done, out) = go("no", "Send", false, false, steps).await;
        assert_eq!(*page.sent.lock().unwrap(), ["click 1", "text Ana"]);
        assert!(cx.log.lock().unwrap().acts.last().unwrap().denied);
        assert!(out.contains("Not done: click 4, click 5."), "{out}");
        assert_eq!(done.end, End::Refused);
    }

    #[tokio::test]
    async fn a_later_id_that_is_gone_stops_before_the_next_step() {
        let (cx, page, done, out) = go("gone", "Keep", true, true, json!([{"id": 4}, {"key": "Return"}, {"id": 5}])).await;
        assert_eq!(*page.sent.lock().unwrap(), ["click 4"], "the key is not pressed either");
        assert_eq!(acts(&cx), [("mouse".to_string(), true), ("mouse".to_string(), false)]);
        assert!(out.contains("no element 5") && out.contains("Stopped at: click 5. Done: click 4. Not done: press Return, click 5."), "{out}");
        assert_eq!(done.text, "Not all of it.");
    }
}
