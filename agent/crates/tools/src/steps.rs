use crate::observe;
use dome_core::{Call, Ctx, DynTool, Each, Out, Reg, Result, Run, Spec, Tier};
use futures::future::BoxFuture;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Deserialize)]
struct Args { steps: Vec<Step>, #[serde(default)] window: Option<String>, #[serde(default)] done: Option<Proof> }

#[derive(Deserialize)]
#[serde(untagged)]
enum Proof { One(String), Each(Vec<String>) }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step { id: Option<u32>, #[serde(alias = "label", alias = "click")] on: Option<String>, text: Option<String>, key: Option<String>, x: Option<i32>, y: Option<i32> }

pub struct Steps;

fn tidy(step: &mut Value) {
    let Some(m) = step.as_object_mut() else { return };
    if m.get("do").is_some_and(|d| d == "click") { m.remove("do"); }
    for k in ["click", "on", "label"] {
        match m.get(k).cloned() {
            Some(Value::Bool(true) | Value::Null) => { m.remove(k); }
            Some(id @ Value::Number(_)) => { m.remove(k); m.entry("id").or_insert(id); }
            Some(Value::Object(at)) => { m.remove(k); for (k, v) in at { m.entry(k).or_insert(v); } }
            _ => {}
        }
    }
    if let Some(t) = m.get_mut("text") && t.is_number() { *t = t.to_string().into() }
}

fn parse(args: &Value) -> Result<(Vec<Call>, Option<String>, Vec<String>)> {
    let mut args = args.clone();
    args.get_mut("steps").and_then(Value::as_array_mut).into_iter().flatten().for_each(tidy);
    let a: Args = serde_json::from_value(args).map_err(|e| anyhow::anyhow!("bad args: {e}"))?;
    let mut calls = vec![];
    for s in a.steps {
        let n = calls.len();
        let at = match (s.id, s.on.filter(|o| !o.trim().is_empty())) { (Some(id), _) if id > 0 => Some(json!({"id": id})), (_, Some(on)) => Some(json!({"on": on})), _ => None };
        let mut add = |name: &str, args| calls.push(Call { id: String::new(), name: name.into(), args });
        if at.is_none() && let (Some(x), Some(y)) = (s.x, s.y) { add("mouse", json!({"do": "click", "id": 0, "x": x, "y": y})) }
        match (s.text, at) {
            (Some(t), at) => { let mut a = at.unwrap_or_else(|| json!({"id": 0})); a["text"] = t.into(); add("type", a) }
            (None, Some(mut a)) => { a["do"] = "click".into(); add("mouse", a) }
            _ => {}
        }
        if let Some(k) = s.key { add("keyboard", json!({"keys": k.split_whitespace().collect::<Vec<_>>()})) }
        anyhow::ensure!(calls.len() > n, "nothing was done: a step needs an id, on, a text or a key");
    }
    anyhow::ensure!(!calls.is_empty(), "nothing was done: give at least one step");
    let mut proofs = match a.done { Some(Proof::One(d)) => vec![d], Some(Proof::Each(d)) => d, None => vec![] };
    proofs.retain(|d| !d.trim().is_empty());
    Ok((calls, a.window, proofs))
}

fn told(calls: &[Call]) -> String {
    let on = |c: &Call| if c.args["x"].is_i64() { format!("{},{}", c.args["x"], c.args["y"]) } else if c.args["on"].is_string() { c.args["on"].to_string() } else { c.args["id"].to_string() };
    calls.iter().map(|c| match c.name.as_str() {
        "type" => format!("type {} in {}", c.args["text"], on(c)),
        "mouse" => format!("click {}", on(c)),
        _ => format!("press {}", c.args["keys"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
    }).collect::<Vec<_>>().join(", ")
}

fn lost(w: &str, left: &[Call]) -> Option<usize> {
    let v = observe::known(w)?;
    left.iter().position(|c| c.args["id"].as_u64().is_some_and(|id| id > 0 && !v.els.iter().any(|e| e.id as u64 == id)))
}

fn moved(out: &str) -> Option<String> {
    let rest = out.split_once(observe::OPENED).or_else(|| out.split_once(observe::FRONT))?.1;
    rest.split([' ', ',']).next().filter(|w| !w.is_empty()).map(String::from)
}

const STILL: &[&str] = &["home", "end", "up", "down", "left", "right", "backspace", "delete", "a", "c"];

fn stays(c: &Call) -> bool {
    let still = |k: &str| { let mut parts: Vec<String> = k.split('+').map(|p| p.trim().to_lowercase()).collect(); let last = parts.pop().unwrap_or_default(); STILL.contains(&last.as_str()) && parts.iter().all(|p| ["ctrl", "shift"].contains(&p.as_str())) && (last.len() > 1 || parts == ["ctrl"]) };
    match c.name.as_str() { "type" => !c.args["text"].as_str().unwrap_or("\n").contains('\n'), "keyboard" => c.args["keys"].as_array().is_some_and(|k| k.iter().all(|k| k.as_str().is_some_and(still))), _ => false }
}

fn blind(c: &Call) -> bool { c.name != "mouse" && c.args["on"].is_null() && c.args["id"].as_u64().unwrap_or(0) == 0 }

fn whole(out: &str, proofs: &[String]) -> bool {
    let lines = |sign: &str| out.lines().filter_map(|l| l.trim().strip_prefix(sign)?.strip_suffix('"')).filter(|l| !l.trim().is_empty()).map(|l| l.trim().to_lowercase()).collect::<Vec<_>>();
    let (lost, new) = (lines("- \""), lines("+ \""));
    !out.lines().any(|l| l.starts_with('(') && l.ends_with(" more)") || l.trim() == "+ (an empty line)") && (lost.is_empty() || lost.len() <= new.len() && proofs.iter().any(|p| new.contains(&p.trim().to_lowercase())))
}

fn shows(w: &str, out: &str, proof: &str) -> bool {
    let flat = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let proof = flat(proof);
    flat(out).contains(&proof) || observe::known(w).is_some_and(|v| flat(&v.win.title).contains(&proof) || v.els.iter().any(|e| flat(&e.label).contains(&proof)))
}

async fn target(cx: &Ctx, w: &str, on: &str, had: &[u32], typing: bool) -> Result<u32> {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    loop {
        let r = observe::known(w).ok_or_else(|| anyhow::anyhow!("look first")).and_then(|v| observe::labelled(&v, on, had, typing));
        if r.is_ok() || std::time::Instant::now() >= end || !r.as_ref().is_err_and(|e| e.to_string().starts_with("nothing is called")) { return r }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        observe::take(cx, Some(w)).await?;
    }
}

async fn all(cx: &Ctx, mut calls: Vec<Call>, window: Option<String>, proofs: Vec<String>, call: &Each<'_>) -> Result<Out> {
    let mut w = observe::window(cx, window.clone()).await.ok().or(window).unwrap_or_default();
    let home = w.clone();
    for c in &mut calls { c.args["window"] = json!(w) }
    let before = observe::known(&w).map(|v| observe::list(&v)).unwrap_or_default();
    let ids = |w: &str| observe::known(w).map(|v| v.els.iter().map(|e| e.id).collect::<Vec<_>>()).unwrap_or_default();
    let (mut last, mut idle, mut had, mut heard) = (Out::default(), vec![], ids(&w), String::new());
    for i in 0..calls.len() {
        let next = if i == 0 { 0 } else { i + lost(&home, &calls[i..]).unwrap_or(0) };
        let mut c = calls[next].clone();
        let on = c.args.as_object_mut().and_then(|a| a.remove("on")).and_then(|o| o.as_str().map(String::from));
        let found = match &on { Some(on) => target(cx, &w, on, &had, c.name == "type").await.map(Some), None => Ok(None) };
        had = ids(&w);
        let ran = match found { Ok(id) => { if let Some(id) = id { c.args["id"] = id.into() } observe::brief(calls.get(i + 1).is_some_and(blind) && stays(&c)); let r = call(c).await; observe::brief(false); r } Err(e) => Err(e) };
        match ran {
            Ok(o) => last = o,
            Err(e) => {
                let e = e.to_string();
                let now = observe::known(&w).filter(|_| !e.contains("Now:\n")).map(|v| format!("\nNow:\n{}", observe::list(&v))).unwrap_or_default();
                anyhow::bail!("{e}\nStopped at: {}. Done: {}. Not done: {}.{now}", told(&calls[next..=next]), if i == 0 { "nothing".into() } else { told(&calls[..i]) }, told(&calls[i..]))
            }
        }
        heard += &last.text;
        heard.push('\n');
        if let Some(to) = moved(&last.text) {
            w = to;
            had.clear();
            for c in calls[i + 1..].iter_mut().filter(|c| !c.args["id"].as_u64().is_some_and(|id| id > 0)) { c.args["window"] = json!(w) }
        }
        if last.text.ends_with(observe::SAME) && i + 1 < calls.len() { idle.push(calls[i].clone()) }
    }
    let new: Vec<String> = observe::known(&w).map(|v| observe::list(&v)).unwrap_or_default().lines().filter(|l| !before.lines().any(|b| b == *l) && !last.text.contains(l)).map(String::from).collect();
    let part = |head: &str, t: String| if t.is_empty() { t } else { format!("\n{head}{t}") };
    last.text = format!("All done: {}. {}{}{}", told(&calls), last.text, part("Changed nothing: ", told(&idle)), part("Changed by the steps before:\n", new.join("\n")));
    if !proofs.is_empty() {
        let why = if !idle.is_empty() { Some("a step changed nothing".to_string()) } else if last.text.contains(crate::daemon::ASIS) { Some("the saved file is unchanged".into()) } else if !whole(&last.text, &proofs) { Some("lines of the file were changed, lost or left empty, see above; check that only what was asked is different, then call done".into()) } else if let Some(p) = proofs.iter().find(|p| !shows(&w, &heard, p)) { Some(format!("{p:?} is not shown")) } else {
            call(Call { id: String::new(), name: dome_agent::FINISH.into(), args: json!({}) }).await.err().map(|e| e.to_string())
        };
        if let Some(why) = why { last.text += &format!("\nNot ended: {why}.") }
    }
    Ok(last)
}

impl DynTool for Steps {
    fn spec(&self) -> Spec {
        Spec {
            name: "steps".into(),
            desc: "Click, type and press keys, as many steps as you can foresee in one call. id or on clicks, with text it types there, text alone types at the cursor, key presses. Follows a window that opens.".into(),
            schema: json!({"type":"object","required":["steps","window"],"properties":{"window":{"type":"string"},"done":{"type":"array","items":{"type":"string"},"description":"Only if these steps finish all that was asked: for each thing asked, a text that a result, the title or the window shows once it is done, like Saved, Copied, or the whole changed line. Each is checked, then the job ends."},"steps":{"type":"array","items":{"type":"object","properties":{"id":{"type":"integer"},"on":{"type":"string","description":"Or its label, even one that earlier steps bring up"},"x":{"type":"integer","description":"Or a spot, with y"},"y":{"type":"integer"},"text":{"type":"string"},"key":{"type":"string","description":"Like ctrl+s, or several: Down Down Return"}}}}}}),
        }
    }
    fn prepare(&self, args: Value, _: &Ctx) -> Result<(Tier, String, Run)> {
        parse(&args)?;
        anyhow::bail!("steps run only as part of a request")
    }
    fn each<'a>(&'a self, args: &Value, cx: &'a Ctx, call: &'a Each<'a>) -> Option<BoxFuture<'a, Result<Out>>> {
        let (calls, window, proofs) = parse(args).ok()?;
        Some(Box::pin(all(cx, calls, window, proofs, call)))
    }
}
dome_core::inventory::submit! { Reg(|| Arc::new(Steps)) }

#[cfg(test)]
mod tests {
    use crate::testing::*;
    use dome_agent::{Agent, Done};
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
        let model = Arc::new(dome_agent::Scripted(Mutex::new(vec![turn("steps", json!({"window": "page", "steps": steps})), turn("done", json!({})), turn("say", json!({"text": "Not all of it.", "about": "not_done"}))])));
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

    #[test]
    fn a_saved_file_that_lost_a_line_does_not_end_it() {
        let whole = |out: &str, proof: &str| super::whole(out, &[proof.to_string()]);
        assert!(!whole("+ (an empty line)\n+ \"555\"", "555"));
        assert!(whole("Saved: a was written.\n+ \"Call at 5.\"\nsent.", "call at 5."));
        assert!(!whole("- \"Buy milk\"\n- \"Water\"\n+ \"Water\"\n+ (an empty line)", "Water"));
        assert!(!whole("- \"Water\"\n+ \"WaterCall at 5.\"", "Call at 5."));
        assert!(!whole("+ \"Call at 5.\"\n(3 more)", "Call at 5."));
        assert!(whole("- \"prnt(x)\"\n+ \"print(x)\"", "print(x)"));
        let call = |name: &str, args: Value| Call { id: String::new(), name: name.into(), args };
        for (k, yes) in [("ctrl+End", true), ("shift+Down", true), ("ctrl+a", true), ("a", false), ("ctrl+h", false), ("Return", false), ("alt+Left", false)] { assert_eq!(super::stays(&call("keyboard", json!({"keys": [k]}))), yes, "{k}") }
        assert!(super::stays(&call("type", json!({"text": "Ana"}))) && !super::stays(&call("type", json!({"text": "Ana\n"}))));
        assert!(super::blind(&call("type", json!({"id": 0}))) && !super::blind(&call("type", json!({"on": "Name"}))));
    }

    #[test]
    fn a_plan_follows_the_window_in_front() {
        assert_eq!(super::moved(&format!("sent.\n{}w7 app \"Replace\". In it:", crate::observe::OPENED)).as_deref(), Some("w7"));
        assert_eq!(super::moved(&format!("sent. The window is gone. {}w2 \"Notes\":", crate::observe::FRONT)).as_deref(), Some("w2"));
        assert_eq!(super::moved("sent. The window changed."), None);
        let calls = |s: Value| super::parse(&json!({"steps": [s]})).unwrap().0.into_iter().map(|c| (c.name, c.args)).collect::<Vec<_>>();
        let spot = ("mouse".to_string(), json!({"do":"click","id":0,"x":174,"y":211}));
        assert_eq!(calls(json!({"x":174,"y":211})), [spot.clone()]);
        assert_eq!(calls(json!({"click":{"x":174,"y":211},"text":55})), [spot, ("type".into(), json!({"id":0,"text":"55"}))]);
        for s in [json!({"click":12}), json!({"on":12}), json!({"id":12,"click":true}), json!({"id":12,"do":"click"})] { assert_eq!(calls(s), [("mouse".into(), json!({"do":"click","id":12}))]) }
        assert!(super::parse(&json!({})).is_err() && super::parse(&json!("no")).is_err() && super::parse(&json!({"steps":[{"x":4}]})).is_err());
        assert_eq!(super::parse(&json!({"steps":[{"key":"Down Down Return"}]})).unwrap().0[0].args["keys"], json!(["Down", "Down", "Return"]));
    }

    #[tokio::test]
    async fn a_plan_that_shows_its_proof_ends_the_job() {
        let end = |proof: &str| { let p = proof.to_string(); async move {
            let _one = crate::observe::tests::ONE.lock().await;
            let el = |id: u32, kind: &str| Element { id, kind: kind.into(), label: String::new(), at: Rect { x: 0, y: id as i32 * 40, w: 100, h: 30 }, sure: 1.0, changed: false };
            let page = Arc::new(Page { win: format!("0xproof{p}"), els: Mutex::new(vec![el(1, "field")]), on: Mutex::new(0), new: Mutex::new(false), sent: Mutex::new(vec![]), wipes: false });
            let c = cx(&format!("proof{p}"));
            let mut s = Arc::try_unwrap(c.s).ok().unwrap();
            s.screen = Some(page.clone()); s.input = Some(page);
            let cx = Ctx { s: Arc::new(s), ..c };
            let turn = |name: &str, args| Turn { calls: vec![Call { id: name.into(), name: name.into(), args }], ..Default::default() };
            let model = Arc::new(dome_agent::Scripted(Mutex::new(vec![turn("steps", json!({"window": "page", "steps": [{"id": 1, "text": "Ana"}], "done": p.split('+').collect::<Vec<_>>()})), turn("say", json!({"text": "asked again", "about": "not_done"}))])));
            Agent::new(model, registry(), "").run(&cx, &mut vec![], "Fill in Ana".into()).await.unwrap().text
        } };
        assert_eq!(end("ana").await, "", "no second round");
        assert_eq!(end("Saved").await, "asked again", "without the proof she gets the screen back");
        assert_eq!(end("ana+Copied").await, "asked again", "each thing asked needs its own");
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
