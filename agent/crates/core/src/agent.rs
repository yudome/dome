use crate::{Ctx, DynTool, Event, Model, Msg, Out, Result, Spec, State, Tier, Turn};
use futures::future::join_all;
use std::sync::Arc;

const TALK: &str = "talk";
const DECIDE: &str = "\nAnswer only with tool calls. Speak with talk, one short sentence. Put talk in the same turn as an action only if you don't need to read its result.";

pub struct Agent { pub model: Arc<dyn Model>, pub tools: Vec<Arc<dyn DynTool>>, pub specs: Vec<Spec>, pub sys: String, pub max_steps: usize }

impl Agent {
    pub fn new(model: Arc<dyn Model>, tools: Vec<Arc<dyn DynTool>>, sys: impl Into<String>) -> Self {
        let mut specs: Vec<Spec> = tools.iter().map(|t| t.spec()).collect();
        let mut sys = sys.into();
        if model.decides() {
            specs.push(Spec { name: TALK.into(), desc: "Say something to the user; ends your turn.".into(),
                schema: serde_json::json!({"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}) });
            sys.push_str(DECIDE);
        }
        Agent { model, tools, specs, sys, max_steps: 8 }
    }

    pub async fn run(&self, cx: &Ctx, hist: &mut Vec<Msg>, user: String) -> Result<String> {
        hist.push(Msg::User(user));
        let mut target = None;
        for _ in 0..self.max_steps {
            compact(hist);
            cx.emit(Event::State { s: State::Thinking });
            let at = target;
            let on_text = move |t: &str| cx.emit(Event::Reply { text: t.into(), done: false, at });
            let turn = self.model.turn(&self.sys, hist, &self.specs, &on_text).await?;
            hist.push(Msg::Assistant(turn.clone()));
            if turn.calls.is_empty() {
                compact(hist);
                cx.emit(Event::Reply { text: String::new(), done: true, at: target });
                cx.emit(Event::State { s: State::Idle });
                return Ok(turn.text);
            }
            cx.emit(Event::State { s: State::Acting });
            let talking = |n: &str| self.model.decides() && n == TALK;
            let outs = join_all(turn.calls.iter().filter(|c| !talking(&c.name)).map(|c| self.call(cx, &c.name, c.args.clone()))).await;
            let mut outs = outs.into_iter();
            let (mut shots, mut said, mut retry) = (vec![], vec![], false);
            for c in &turn.calls {
                if talking(&c.name) {
                    said.extend(c.args["text"].as_str().map(String::from));
                    hist.push(Msg::Tool { id: c.id.clone(), name: c.name.clone(), out: "ok".into() });
                    continue;
                }
                let o = outs.next().unwrap().unwrap_or_else(|e| Out::from(format!("error: {e}")));
                retry |= o.image.is_some() || o.text.starts_with("error") || o.text == "cancelled by user";
                target = o.target.or(target);
                shots.extend(o.image);
                hist.push(Msg::Tool { id: c.id.clone(), name: c.name.clone(), out: o.text });
            }
            hist.extend(shots.into_iter().map(Msg::Shot));
            if !said.is_empty() && !retry {
                let text = said.join(" ");
                compact(hist);
                cx.emit(Event::Reply { text: text.clone(), done: false, at: target });
                cx.emit(Event::Reply { text: String::new(), done: true, at: target });
                cx.emit(Event::State { s: State::Idle });
                return Ok(text);
            }
        }
        cx.emit(Event::State { s: State::Idle });
        Ok("I stopped after the step limit.".into())
    }

    pub async fn call(&self, cx: &Ctx, name: &str, args: serde_json::Value) -> Result<Out> {
        if cx.stopped() { anyhow::bail!("stopped") }
        let t = self.tools.iter().find(|t| t.spec().name == name).ok_or_else(|| anyhow::anyhow!("no tool {name}"))?;
        let (tier, say, run) = t.prepare(args, cx)?;
        cx.status(say.clone());
        if tier == Tier::Confirm && !cx.confirm(&format!("{say}?")).await { return Ok("cancelled by user".into()) }
        run.await
    }
}

pub fn compact(hist: &mut Vec<Msg>) {
    let Some(last) = hist.iter().rposition(|m| matches!(m, Msg::Assistant(_))) else { return };
    let mut i = 0;
    hist.retain(|m| { i += 1; !(i - 1 < last && matches!(m, Msg::Shot(_))) });
    let last = hist.iter().rposition(|m| matches!(m, Msg::Assistant(_))).unwrap();
    for m in &mut hist[..last] {
        if let Msg::Tool { out, .. } = m {
            let first = out.lines().next().unwrap_or("");
            if out.len() > first.len() || first.len() > 120 {
                *out = format!("{}…", first.chars().take(120).collect::<String>());
            }
        }
    }
}

pub struct Scripted(pub std::sync::Mutex<Vec<Turn>>);

impl Model for Scripted {
    fn turn<'a>(&'a self, _: &'a str, _: &'a [Msg], _: &'a [Spec], on_text: &'a (dyn Fn(&str) + Sync))
        -> futures::future::BoxFuture<'a, Result<Turn>> {
        Box::pin(async move {
            let t = self.0.lock().unwrap().remove(0);
            if !t.text.is_empty() { on_text(&t.text) }
            Ok(t)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;
    use schemars::JsonSchema;
    use serde::Deserialize;
    use std::sync::{Mutex, atomic::AtomicBool};
    use tokio::sync::broadcast;

    #[derive(Deserialize, JsonSchema)]
    struct Echo { text: String }
    impl Tool for Echo {
        const NAME: &'static str = "echo";
        const DESC: &'static str = "echo text";
        async fn run(self, _: Ctx) -> Result<Out> { Ok(format!("{}\nsecond line", self.text).into()) }
    }

    #[derive(Deserialize, JsonSchema)]
    struct Danger {}
    impl Tool for Danger {
        const NAME: &'static str = "danger";
        const DESC: &'static str = "risky";
        fn tier(&self, _: &Ctx) -> Tier { Tier::Confirm }
        fn say(&self) -> String { "Delete 3 files".into() }
        async fn run(self, _: Ctx) -> Result<Out> { Ok("deleted".into()) }
    }
    crate::register!(Echo, Danger);

    struct Answer(bool, Mutex<Vec<String>>);
    impl Confirm for Answer {
        fn ask<'a>(&'a self, _: Front, q: &'a str) -> futures::future::BoxFuture<'a, bool> {
            self.1.lock().unwrap().push(q.into());
            Box::pin(async move { self.0 })
        }
    }

    fn ctx(yes: bool) -> (Ctx, Arc<Answer>, tempfile_dir::Dir) {
        let d = tempfile_dir::Dir::new();
        let ans = Arc::new(Answer(yes, Mutex::new(vec![])));
        let s = Shared { mem: Arc::new(dome_memory::Store::open(&d.0).unwrap()), events: broadcast::channel(64).0,
            confirm: ans.clone(), screen: None, input: None, state_dir: d.0.clone(), stop: AtomicBool::new(false) };
        (Ctx { s: Arc::new(s), cwd: d.0.clone(), from: Front::Cli }, ans, d)
    }

    mod tempfile_dir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir { pub fn new() -> Self {
            let p = std::env::temp_dir().join(format!("dome-core-{}-{:?}", std::process::id(), std::thread::current().id()));
            std::fs::create_dir_all(&p).unwrap(); Dir(p) } }
        impl Drop for Dir { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
    }

    fn call(id: &str, name: &str, args: serde_json::Value) -> Call { Call { id: id.into(), name: name.into(), args } }

    #[tokio::test]
    async fn loop_runs_parallel_calls_then_answers() {
        let (cx, _, _d) = ctx(true);
        let mut rx = cx.s.events.subscribe();
        let model = Arc::new(agent::Scripted(Mutex::new(vec![
            Turn { calls: vec![call("1", "echo", serde_json::json!({"text":"a"})), call("2", "echo", serde_json::json!({"text":"b"}))], ..Default::default() },
            Turn { text: "done".into(), ..Default::default() },
        ])));
        let a = Agent::new(model, registry(), "sys");
        let mut h = vec![];
        assert_eq!(a.run(&cx, &mut h, "go".into()).await.unwrap(), "done");
        assert!(matches!(&h[2], Msg::Tool { out, .. } if out == "a…"), "used results are compacted: {:?}", h[2]);
        let mut saw_reply = false;
        while let Ok(e) = rx.try_recv() { if let Event::Reply { text, .. } = e { saw_reply |= text == "done" } }
        assert!(saw_reply);
    }

    #[tokio::test]
    async fn confirm_tier_asks_and_respects_no() {
        let (cx, ans, _d) = ctx(false);
        let a = Agent::new(Arc::new(agent::Scripted(Mutex::new(vec![]))), registry(), "");
        let o = a.call(&cx, "danger", serde_json::json!({})).await.unwrap();
        assert_eq!(o.text, "cancelled by user");
        assert_eq!(ans.1.lock().unwrap()[0], "Delete 3 files?");
        let o = a.call(&cx, "echo", serde_json::json!({"text":"x"})).await.unwrap();
        assert!(o.text.starts_with('x'), "auto tier never asks");
        assert!(a.call(&cx, "echo", serde_json::json!({})).await.unwrap_err().to_string().contains("bad args"));
        cx.s.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(a.call(&cx, "echo", serde_json::json!({"text":"x"})).await.is_err(), "stop halts tools");
    }

    struct Decider(agent::Scripted);
    impl Model for Decider {
        fn decides(&self) -> bool { true }
        fn turn<'a>(&'a self, s: &'a str, h: &'a [Msg], t: &'a [Spec], f: &'a (dyn Fn(&str) + Sync))
            -> futures::future::BoxFuture<'a, Result<Turn>> { self.0.turn(s, h, t, f) }
    }

    #[tokio::test]
    async fn decide_mode_talks_through_a_tool() {
        let (cx, _, _d) = ctx(true);
        let talk = |id| call(id, "talk", serde_json::json!({"text":"done"}));
        let turns = vec![
            Turn { calls: vec![call("1", "nope", serde_json::json!({})), talk("2")], ..Default::default() },
            Turn { calls: vec![call("3", "echo", serde_json::json!({"text":"a"})), talk("4")], ..Default::default() },
        ];
        let a = Agent::new(Arc::new(Decider(agent::Scripted(Mutex::new(turns)))), registry(), "sys");
        assert!(a.specs.iter().any(|s| s.name == "talk"));
        let mut h = vec![];
        assert_eq!(a.run(&cx, &mut h, "go".into()).await.unwrap(), "done");
        assert_eq!(h.iter().filter(|m| matches!(m, Msg::Tool { .. })).count(), 4, "a failed action gets another turn");
    }

    #[test]
    fn registry_and_compact_schema() {
        let names: Vec<_> = registry().iter().map(|t| t.spec().name).collect();
        assert_eq!(names, ["danger", "echo"]);
        let s = tool::schema::<Echo>();
        assert_eq!(s, serde_json::json!({"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}));
    }

    #[test]
    fn compact_drops_seen_screenshots() {
        let img = Img { mime: "image/png".into(), b64: "x".into() };
        let mut h = vec![Msg::User("u".into()), Msg::Shot(img.clone()), Msg::Assistant(Turn::default()), Msg::Shot(img.clone())];
        compact(&mut h);
        assert_eq!(h.len(), 3);
        assert_eq!(h[2], Msg::Shot(img));
    }
}
