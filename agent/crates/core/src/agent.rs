use crate::{Act, Call, Ctx, DynTool, End, Event, Fault, Halt, Model, Msg, Out, Result, Spec, State, Tier, Turn, Usage};
use futures::future::join_all;
use std::sync::Arc;

const QUIET: &[&str] = &["memory", "mouse", "keyboard", "type", "wait"];
pub const BROKEN: &str = "_broken";
pub const DENIED: &str = "cancelled by user";
pub const REFUSED: &str = "Not done: I did not get a yes.";

pub struct Agent { pub model: Arc<dyn Model>, pub tools: Vec<Arc<dyn DynTool>>, pub specs: Vec<Spec>, pub sys: String, pub max_steps: usize, pub max_tokens: u64 }

#[derive(Clone, Debug, PartialEq)]
pub struct Done { pub text: String, pub end: End, pub usage: Usage }

const TRIES: usize = 2;
const SAME: &str = "not tried again, this exact call already failed, change it: ";

fn failed(cx: &Ctx, name: &str, args: &serde_json::Value) -> Option<(usize, String)> {
    let log = cx.log.lock().unwrap();
    let same: Vec<&Act> = log.acts.iter().rev().take_while(|a| !a.ok && !a.denied).filter(|a| a.tool == name && a.args == *args).collect();
    same.last().map(|a| (same.len(), a.out.clone()))
}

fn note(hist: &mut Vec<Msg>, text: &str) { hist.push(Msg::Assistant(Turn { text: text.into(), ..Default::default() })) }

impl Agent {
    pub fn new(model: Arc<dyn Model>, tools: Vec<Arc<dyn DynTool>>, sys: impl Into<String>) -> Self {
        let specs = tools.iter().map(|t| t.spec()).collect();
        Agent { model, tools, specs, sys: sys.into(), max_steps: 8, max_tokens: 0 }
    }

    pub async fn run(&self, cx: &Ctx, hist: &mut Vec<Msg>, user: String) -> Result<Done> { self.run_on(&self.model, cx, hist, user).await }

    pub async fn run_on(&self, model: &Arc<dyn Model>, cx: &Ctx, hist: &mut Vec<Msg>, user: String) -> Result<Done> {
        hist.push(Msg::User(user));
        let (mut target, mut usage) = (None, Usage::default());
        let fixed = self.sys.len() + self.specs.iter().map(|s| s.name.len() + s.desc.len() + s.schema.to_string().len()).sum::<usize>();
        let mut room = (model.context() as usize * 3).saturating_sub(fixed).max(4000);
        let stop = |hist: &mut Vec<Msg>, text: String, usage| {
            note(hist, &text);
            cx.emit(Event::Reply { text: text.clone(), done: true, at: None });
            cx.emit(Event::State { s: State::Idle });
            Ok(Done { text, end: End::Partial, usage })
        };
        for _ in 0..self.max_steps {
            if self.max_tokens > 0 && usage.total() >= self.max_tokens { return stop(hist, "I stopped at the token limit for one request, so this is not finished. Say continue to go on.".into(), usage) }
            if long(hist) >= RECENT + BATCH { compact(hist, RECENT) }
            if hist.iter().map(size).sum::<usize>() > room { compact(hist, 0) }
            fit(hist, room);
            cx.emit(Event::State { s: State::Thinking });
            let at = target;
            let clock = std::time::Instant::now();
            let on_text = move |t: &str| cx.emit(Event::Reply { text: t.into(), done: false, at });
            let turn = tokio::select! {
                biased;
                _ = cx.cancelled() => None,
                t = model.turn(&self.sys, hist, &self.specs, &on_text) => Some(t),
            };
            let turn = match turn {
                None => {
                    note(hist, "(cancelled by the user)");
                    cx.emit(Event::State { s: State::Idle });
                    return Ok(Done { text: String::new(), end: End::Cancelled, usage });
                }
                Some(Err(e)) if Fault::of(&e).is_some_and(|f| f.kind == crate::Kind::TooLong) && room > 2000 => {
                    room = room.min(hist.iter().map(size).sum()) / 2;
                    continue;
                }
                Some(Err(e)) => {
                    note(hist, "(no answer)");
                    let mut f = Fault::of(&e).cloned().unwrap_or_else(|| Fault::new(crate::Kind::Outage, e.to_string()));
                    f.usage += usage;
                    return Err(f.into());
                }
                Some(Ok(t)) => t,
            };
            usage += turn.usage;
            crate::trace("model", clock, || serde_json::json!({"in": turn.usage.input, "out": turn.usage.output, "cached": turn.usage.cached, "thought": turn.reasoning.as_deref().map_or(0, str::len), "calls": turn.calls.iter().map(|c| &c.name).collect::<Vec<_>>()}));
            if turn.stop == Halt::Refused {
                let text = if turn.text.is_empty() { "The model declined to answer this.".to_string() } else { turn.text.clone() };
                note(hist, &text);
                cx.emit(Event::Reply { text: text.clone(), done: true, at: target });
                cx.emit(Event::State { s: State::Idle });
                return Ok(Done { text, end: End::Refused, usage });
            }
            if turn.stop == Halt::Cut { return stop(hist, format!("{}\n(The answer was cut off by the model's length limit.)", turn.text).trim_start().into(), usage) }
            if turn.calls.is_empty() {
                hist.push(Msg::Assistant(turn.clone()));
                compact(hist, 0);
                cx.emit(Event::Reply { text: String::new(), done: true, at: target });
                cx.emit(Event::State { s: State::Idle });
                return Ok(Done { text: turn.text, end: End::Completed, usage });
            }
            hist.push(Msg::Assistant(turn.clone()));
            cx.emit(Event::State { s: State::Acting });
            let outs = self.batch(cx, &turn.calls).await;
            let mut denied = false;
            for (c, o) in turn.calls.iter().zip(outs) {
                let o = o.unwrap_or_else(|e| Out::from(format!("error: {e}")));
                denied |= o.text.trim_start_matches("error: ") == DENIED;
                target = o.target.or(target);
                hist.push(Msg::Tool { id: c.id.clone(), name: c.name.clone(), out: o.text });
            }
            if denied { return stop(hist, REFUSED.into(), usage).map(|d| Done { end: End::Refused, ..d }) }
            if let Some(why) = turn.calls.iter().find_map(|c| failed(cx, &c.name, &c.args).filter(|f| f.0 > TRIES + 1)).map(|f| f.1) {
                return stop(hist, format!("I kept trying the same thing and it did not work: {why}"), usage)
            }
        }
        stop(hist, format!("I stopped after {} steps, so this is not finished. Say continue to go on.", self.max_steps), usage)
    }

    fn reads(&self, c: &Call) -> bool { self.tools.iter().find(|t| t.spec().name == c.name).is_some_and(|t| t.reads(&c.args)) }

    async fn batch(&self, cx: &Ctx, calls: &[Call]) -> Vec<Result<Out>> {
        let reads = |c: &Call| self.reads(c);
        let (mut outs, mut broken) = (vec![], false);
        for group in calls.chunk_by(|a, b| reads(a) && reads(b)) {
            if reads(&group[0]) {
                outs.extend(join_all(group.iter().map(|c| self.call(cx, &c.name, c.args.clone()))).await);
            } else if broken {
                outs.push(Err(anyhow::anyhow!("skipped: an earlier action in this step did not go through")));
            } else {
                let r = self.call(cx, &group[0].name, group[0].args.clone()).await;
                broken = !r.as_ref().is_ok_and(|o| o.text != DENIED);
                outs.push(r);
            }
        }
        outs
    }

    pub async fn call(&self, cx: &Ctx, name: &str, args: serde_json::Value) -> Result<Out> {
        let reads = self.tools.iter().find(|t| t.spec().name == name).is_some_and(|t| t.reads(&args));
        let (at, clock, n) = (dome_memory::now_ms(), std::time::Instant::now(), cx.log.lock().unwrap().acts.len());
        let keep = !reads && !cx.private && !QUIET.contains(&name);
        if keep { cx.remember(name, &args, n, at, "running", "", 0).await }
        let r = self.perform(cx, name, args.clone()).await;
        let (out, ok, verified) = match &r { Ok(o) => (o.text.clone(), o.text != DENIED, o.verified), Err(e) => (e.to_string(), false, false) };
        let (denied, ms) = (out == DENIED, clock.elapsed().as_millis() as u64);
        crate::trace("tool", clock, || serde_json::json!({"name": name, "args": args, "ok": ok, "chars": out.len(), "out": out.chars().take(160).collect::<String>()}));
        if keep { cx.remember(name, &args, n, at, if denied { "denied" } else if verified { "verified" } else if ok { "sent" } else { "failed" }, &out, ms).await }
        cx.log.lock().unwrap().acts.push(Act { tool: name.into(), args, out, ok, verified, denied, reads, at, ms });
        r
    }

    async fn perform(&self, cx: &Ctx, name: &str, args: serde_json::Value) -> Result<Out> {
        if cx.stopped() { anyhow::bail!("stopped") }
        if let Some((n, why)) = failed(cx, name, &args) && n >= TRIES { anyhow::bail!("{}{}", if why.starts_with(SAME) { "" } else { SAME }, why) }
        let t = self.tools.iter().find(|t| t.spec().name == name).ok_or_else(|| anyhow::anyhow!("no tool {name}"))?;
        anyhow::ensure!(args.get(BROKEN).is_none(), "the arguments were not a JSON object");
        let (tier, say, run) = t.prepare(args, cx)?;
        cx.status(say.clone());
        if tier == Tier::Confirm {
            let q = format!("{say}?");
            let yes = tokio::select! { biased; _ = cx.cancelled() => false, y = cx.confirm(&q) => y };
            if !yes { return Ok(DENIED.into()) }
            if cx.stopped() { anyhow::bail!("stopped") }
        }
        tokio::select! { biased; _ = cx.cancelled() => anyhow::bail!("stopped; the action may be incomplete"), r = run => r }
    }
}

const RECENT: usize = 4;
const BATCH: usize = 8;

fn long(hist: &[Msg]) -> usize { hist.iter().filter(|m| matches!(m, Msg::Tool { out, .. } if out.contains('\n'))).count() }

pub fn compact(hist: &mut [Msg], recent: usize) {
    let Some(last) = hist.iter().enumerate().rev().filter(|(_, m)| matches!(m, Msg::Assistant(_))).nth(recent).map(|(i, _)| i) else { return };
    for m in &mut hist[..last] {
        if let Msg::Tool { out, .. } = m {
            let first = out.lines().next().unwrap_or("");
            if out.len() > first.len() || first.len() > 120 {
                *out = format!("{}…", first.chars().take(120).collect::<String>());
            }
        }
    }
}

fn size(m: &Msg) -> usize {
    match m {
        Msg::User(t) => t.len(),
        Msg::Tool { out, .. } => out.len(),
        Msg::Assistant(t) => t.text.len() + t.reasoning.as_ref().map_or(0, String::len) + t.calls.iter().map(|c| c.name.len() + c.args.to_string().len()).sum::<usize>(),
    }
}

pub fn fit(hist: &mut Vec<Msg>, room: usize) {
    while hist.iter().map(size).sum::<usize>() > room {
        let Some(next) = hist.iter().skip(1).position(|m| matches!(m, Msg::User(_))).map(|i| i + 1) else { return };
        hist.drain(..next);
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
    use std::sync::Mutex;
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
        let s = Shared { mem: dome_memory::Store::ram(), events: broadcast::channel(64).0,
            confirm: ans.clone(), screen: None, input: None, state_dir: d.0.clone(), stop: Default::default() };
        (Ctx { s: Arc::new(s), cwd: d.0.clone(), from: Front::Cli, since: 0, task: "t/1".into(), private: false, log: Default::default() }, ans, d)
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
        let d = a.run(&cx, &mut h, "go".into()).await.unwrap();
        assert_eq!((d.text.as_str(), d.end), ("done", End::Completed));
        assert!(matches!(&h[2], Msg::Tool { out, .. } if out == "a…"), "used results are compacted: {:?}", h[2]);
        let mut saw_reply = false;
        while let Ok(e) = rx.try_recv() { if let Event::Reply { text, .. } = e { saw_reply |= text == "done" } }
        assert!(saw_reply);
    }

    #[tokio::test]
    async fn the_same_failing_call_is_not_repeated_until_the_steps_run_out() {
        let (cx, _, _d) = ctx(true);
        let turns: Vec<Turn> = (0..8).map(|i| Turn { calls: vec![call(&i.to_string(), "nothing", serde_json::json!({"a":1}))], ..Default::default() }).collect();
        let a = Agent::new(Arc::new(agent::Scripted(Mutex::new(turns))), registry(), "");
        let mut h = vec![];
        let d = a.run(&cx, &mut h, "go".into()).await.unwrap();
        assert_eq!(d.end, End::Partial);
        assert!(d.text.contains("no tool nothing"), "{}", d.text);
        let outs: Vec<&String> = h.iter().filter_map(|m| if let Msg::Tool { out, .. } = m { Some(out) } else { None }).collect();
        assert_eq!(outs.len(), 4);
        assert!(!outs[1].contains("not tried again") && outs[2].contains("not tried again"), "{outs:?}");
    }

    #[test]
    fn what_was_just_seen_survives_a_few_steps() {
        let mut h = vec![Msg::User("go".into())];
        for i in 0..7 { h.push(Msg::Assistant(Turn::default())); h.push(Msg::Tool { id: i.to_string(), name: "look".into(), out: format!("{i}\nlist") }); }
        let whole = |h: &[Msg]| h.iter().filter(|m| matches!(m, Msg::Tool { out, .. } if out.ends_with("list"))).count();
        compact(&mut h, RECENT);
        assert_eq!(whole(&h), RECENT + 1);
        compact(&mut h, 0);
        assert_eq!(whole(&h), 1);
    }

    #[tokio::test]
    async fn a_request_that_is_too_long_is_cut_and_sent_again() {
        struct Small(Mutex<Vec<usize>>);
        impl Model for Small {
            fn turn<'a>(&'a self, _: &'a str, hist: &'a [Msg], _: &'a [Spec], _: &'a (dyn Fn(&str) + Sync)) -> futures::future::BoxFuture<'a, Result<Turn>> {
                Box::pin(async move {
                    let n = hist.iter().map(size).sum();
                    self.0.lock().unwrap().push(n);
                    if n > 3000 { return Err(Fault::new(crate::Kind::TooLong, "").into()) }
                    Ok(Turn { text: "fine".into(), ..Default::default() })
                })
            }
        }
        let (cx, _, _d) = ctx(false);
        let model = Arc::new(Small(Mutex::new(vec![])));
        let mut hist = vec![Msg::User("old ".repeat(2000)), Msg::Assistant(Turn { text: "ok".into(), ..Default::default() })];
        let done = Agent::new(model.clone(), registry(), "").run(&cx, &mut hist, "new".into()).await.unwrap();
        assert_eq!(done.text, "fine");
        assert!(model.0.lock().unwrap().len() > 1 && matches!(&hist[0], Msg::User(t) if t == "new"));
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
        cx.s.stop.all();
        assert!(a.call(&cx, "echo", serde_json::json!({"text":"x"})).await.is_err(), "stop halts tools");
    }

    #[derive(Deserialize, JsonSchema)]
    struct Slow { ms: u64, mark: String, #[serde(default)] fail: bool, #[serde(default)] read: bool }
    static LOG: Mutex<Vec<String>> = Mutex::new(vec![]);
    impl Tool for Slow {
        const NAME: &'static str = "slow"; const DESC: &'static str = "";
        fn reads(&self) -> bool { self.read }
        async fn run(self, _: Ctx) -> Result<Out> {
            LOG.lock().unwrap().push(format!("+{}", self.mark));
            tokio::time::sleep(std::time::Duration::from_millis(self.ms)).await;
            LOG.lock().unwrap().push(format!("-{}", self.mark));
            anyhow::ensure!(!self.fail, "broke");
            Ok("ok".into())
        }
    }

    #[tokio::test]
    async fn changes_keep_their_order_and_reads_overlap() {
        let (cx, _, _d) = ctx(true);
        let a = Agent::new(Arc::new(Hang), vec![tool::stat::<Slow>()], "");
        let go = |mark: &str, ms: u64, fail: bool, read: bool| call(mark, "slow", serde_json::json!({"ms":ms,"mark":mark,"fail":fail,"read":read}));
        let outs = a.batch(&cx, &[go("click", 30, false, false), go("type", 1, false, false), go("r1", 30, false, true), go("r2", 1, false, true),
            go("bad", 1, true, false), go("after", 1, false, false), go("r3", 1, false, true)]).await;
        assert_eq!(*LOG.lock().unwrap(), ["+click", "-click", "+type", "-type", "+r1", "+r2", "-r2", "-r1", "+bad", "-bad", "+r3", "-r3"]);
        assert_eq!(outs.iter().map(|o| o.is_ok()).collect::<Vec<_>>(), [true, true, true, true, false, false, true]);
    }

    struct Hang;
    impl Model for Hang {
        fn turn<'a>(&'a self, _: &'a str, _: &'a [Msg], _: &'a [Spec], _: &'a (dyn Fn(&str) + Sync)) -> futures::future::BoxFuture<'a, Result<Turn>> {
            Box::pin(std::future::pending())
        }
    }

    #[tokio::test]
    async fn stop_interrupts_the_model_and_keeps_history_valid() {
        let (cx, _, _d) = ctx(true);
        let (a, mut h) = (Agent::new(Arc::new(Hang), registry(), ""), vec![]);
        let s = cx.s.clone();
        let (r, _) = tokio::join!(a.run(&cx, &mut h, "go".into()), async { tokio::task::yield_now().await; s.stop.all() });
        assert_eq!(r.unwrap().end, End::Cancelled);
        assert!(matches!(h.last(), Some(Msg::Assistant(_))));
    }

    #[tokio::test]
    async fn step_limit_is_partial() {
        let (cx, _, _d) = ctx(true);
        let looping = (0..2).map(|_| Turn { calls: vec![call("1", "echo", serde_json::json!({"text":"a"}))], ..Default::default() }).collect();
        let mut a = Agent::new(Arc::new(agent::Scripted(Mutex::new(looping))), registry(), "");
        a.max_steps = 2;
        assert_eq!(a.run(&cx, &mut vec![], "go".into()).await.unwrap().end, End::Partial);
    }

    async fn play(yes: bool, turns: Vec<Turn>, max_tokens: u64) -> (Done, Vec<Msg>) {
        let ((cx, _, _d), mut h) = (ctx(yes), vec![]);
        let mut a = Agent::new(Arc::new(agent::Scripted(Mutex::new(turns))), registry(), "");
        a.max_tokens = max_tokens;
        (a.run(&cx, &mut h, "go".into()).await.unwrap(), h)
    }

    #[tokio::test]
    async fn each_way_to_end_has_its_own_name() {
        let ask = || Turn { calls: vec![call("1", "danger", serde_json::json!({}))], ..Default::default() };
        let say = |t: &str| Turn { text: t.into(), ..Default::default() };
        assert_eq!(play(false, vec![ask(), say("ok, not doing it")], 0).await.0.end, End::Refused);
        assert_eq!(play(true, vec![ask(), say("deleted")], 0).await.0.end, End::Completed);
        assert_eq!(play(true, vec![Turn { stop: Halt::Refused, ..Default::default() }], 0).await.0.end, End::Refused);
        let (d, h) = play(true, vec![Turn { calls: ask().calls, ..Turn { stop: Halt::Cut, ..say("half") } }], 0).await;
        assert!(d.end == End::Partial && d.text.starts_with("half") && h.len() == 2, "a cut answer runs nothing: {h:?}");
        let heavy = Turn { usage: Usage { input: 900, output: 200, ..Default::default() }, ..ask() };
        let (d, _) = play(true, vec![heavy], 1000).await;
        assert!(d.end == End::Partial && d.usage.total() == 1100 && d.text.contains("token limit"));
    }

    struct Down;
    impl Model for Down {
        fn turn<'a>(&'a self, _: &'a str, _: &'a [Msg], _: &'a [Spec], _: &'a (dyn Fn(&str) + Sync)) -> futures::future::BoxFuture<'a, Result<Turn>> {
            Box::pin(async { Err(Fault::new(Kind::Outage, "HTTP 503").into()) })
        }
    }

    #[tokio::test]
    async fn an_outage_leaves_a_history_that_can_go_on() {
        let ((cx, _, _d), mut h) = (ctx(true), vec![]);
        let e = Agent::new(Arc::new(Down), registry(), "").run(&cx, &mut h, "go".into()).await.unwrap_err();
        assert_eq!(Fault::of(&e).unwrap().kind, Kind::Outage);
        assert!(matches!(h.last(), Some(Msg::Assistant(_))));
        let bad = Agent::new(Arc::new(Down), registry(), "").call(&cx, "danger", serde_json::json!({agent::BROKEN: "{"})).await;
        assert!(bad.unwrap_err().to_string().contains("not a JSON object"));
    }

    #[test]
    fn old_turns_leave_first_and_whole() {
        let mut h: Vec<Msg> = (0..4).flat_map(|i| [Msg::User(format!("{i}{}", "x".repeat(99))), Msg::Assistant(Turn { text: "y".repeat(100), ..Default::default() })]).collect();
        agent::fit(&mut h, 450);
        assert!(h.len() == 4 && matches!(&h[0], Msg::User(t) if t.starts_with('2')));
        agent::fit(&mut h, 1);
        assert_eq!(h.len(), 2, "the current turn always stays");
    }

    #[test]
    fn registry_and_compact_schema() {
        let names: Vec<_> = registry().iter().map(|t| t.spec().name).collect();
        assert_eq!(names, ["danger", "echo"]);
        let s = tool::schema::<Echo>();
        assert_eq!(s, serde_json::json!({"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}));
    }
}
