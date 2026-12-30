use crate::{code::{self, Code}, more::{More, real}, Act, Call, Ctx, DynTool, End, Event, Fault, Halt, Model, Msg, Out, Result, Spec, State, Tier, Turn, Usage};
use futures::future::join_all;
use std::sync::Arc;

const QUIET: &[&str] = &["memory", "mouse", "keyboard", "type", "wait"];
pub const BROKEN: &str = "_broken";
const UNASKED: &str = "not done: a restart cut the question off before it was answered. If it is still needed, do it again.";
pub const DENIED: &str = "cancelled by user";
pub const REFUSED: &str = "Not done: I did not get a yes.";

pub struct Agent { pub model: Arc<dyn Model>, pub tools: Vec<Arc<dyn DynTool>>, pub specs: Vec<Spec>, pub code: Option<Vec<Spec>>, pub sys: String, pub max_steps: usize, pub max_tokens: u64, pub quick: Option<Quick> }

pub struct Quick { pub sys: &'static str, pub lead: &'static str, pub scene: fn(&Ctx) -> Option<String>, pub pick: fn(&Ctx, &str, &str, f64) -> Option<Next>, pub text: &'static str, pub typing: fn(&Ctx) -> bool, pub write: fn(&Ctx, &str, &str, f64) -> Option<Call> }

pub enum Next { Do(Call), Write, End }

const DONE: &str = "Done.";
pub const SAY: &str = "say";
pub const FINISH: &str = "done";

fn acted(cx: &Ctx, from: usize) -> bool { let log = cx.log.lock().unwrap(); let new = &log.acts[from.min(log.acts.len())..]; new.iter().any(|a| !a.reads) && new.last().is_some_and(|a| a.ok) }

pub fn shown(text: &str) -> &str { if text.trim().trim_end_matches(['.', '!']).eq_ignore_ascii_case("done") { "" } else { text } }

const UNHEARD: &str = "The user did not see that: only say reaches them. If it answers them or tells what was not done, send it with say. Otherwise write only \"Done.\"";

fn owes(cx: &Ctx, from: usize) -> bool {
    let log = cx.log.lock().unwrap();
    let new = &log.acts[from.min(log.acts.len())..];
    let refused = new.iter().rev().take_while(|a| a.tool == FINISH && !a.ok).count();
    refused > 1 || refused == 1 && new.iter().all(|a| a.reads)
}

fn unheard(hist: &[Msg]) -> bool { matches!(hist.last(), Some(Msg::User(t)) if t == UNHEARD) }

const QUICK: usize = 300;
const FAR: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Done { pub text: String, pub end: End, pub usage: Usage }

const TRIES: usize = 2;
const SAME: &str = "not tried again, this exact call already failed, change it: ";

fn failed(cx: &Ctx, name: &str, args: &serde_json::Value) -> Option<(usize, String)> {
    let log = cx.log.lock().unwrap();
    let same: Vec<&Act> = log.acts.iter().rev().take_while(|a| !a.ok && !a.denied).filter(|a| a.tool == name && a.args == *args).collect();
    same.last().map(|a| (same.len(), a.out.clone()))
}

const NEAR: &[(&str, &str)] = &[("file", "path"), ("paths", "path"), ("action", "do"), ("q", "query"), ("query", "q"), ("contains", "text"), ("text", "body"), ("content", "body"), ("name", "title")];

fn mend(mut args: serde_json::Value, schema: &serde_json::Value, tool: &str, reads: bool) -> serde_json::Value {
    let takes = |k: &str| schema["properties"].get(k).is_some();
    let Some(given) = args.as_object_mut() else { return args };
    for (from, to) in NEAR {
        if takes(from) || !takes(to) || given.contains_key(*to) { continue }
        let Some(v) = given.get(*from) else { continue };
        let v = match v { serde_json::Value::Array(l) if l.len() == 1 => l[0].clone(), v => v.clone() };
        if !v.is_string() { continue }
        given.remove(*from);
        given.insert(to.to_string(), v);
    }
    let named = |v: &serde_json::Value| v.is_boolean() || v.as_str().is_some_and(|v| v == tool || v == "file" || takes(v));
    if reads { given.retain(|k, v| takes(k) || !["do", "action", "check", "preview"].contains(&k.as_str()) || !named(v)) }
    args
}

fn unlike(args: &serde_json::Value, schema: &serde_json::Value) -> Result<()> {
    let (given, takes) = (args.as_object(), schema["properties"].as_object());
    let extra = given.into_iter().flatten().map(|(k, _)| k).find(|k| takes.is_none_or(|t| !t.contains_key(*k)));
    let missing = schema["required"].as_array().into_iter().flatten().filter_map(|k| k.as_str()).find(|k| args.get(k).is_none());
    let odd = given.into_iter().flatten().find(|(k, v)| schema["properties"][k.as_str()]["enum"].as_array().is_some_and(|e| !e.contains(v))).map(|(k, _)| k);
    let why = match (extra, missing, odd) {
        (Some(k), ..) => format!("there is no {k}"),
        (_, Some(k), _) => format!("{k} is missing"),
        (.., Some(k)) => format!("{k} cannot be that"),
        _ => return Ok(()),
    };
    anyhow::bail!("nothing was done: {why}. It takes: {schema}")
}

fn report(args: &serde_json::Value) -> bool {
    args["about"] == "done_report"
}

fn note(hist: &mut Vec<Msg>, text: &str) { hist.push(Msg::Assistant(Turn { text: text.into(), ..Default::default() })) }

fn take_steer(cx: &Ctx, hist: &mut Vec<Msg>) -> bool {
    let said = cx.s.steer.take();
    if said.is_empty() { return false }
    for text in &said {
        cx.log.lock().unwrap().asks.push(text.clone());
        hist.push(Msg::User(format!("The user said while you were working, as a new instruction for this task: {text}\nFollow it and change what you do next.")));
    }
    true
}

impl Agent {
    pub fn new(model: Arc<dyn Model>, tools: Vec<Arc<dyn DynTool>>, sys: impl Into<String>) -> Self {
        let specs = tools.iter().map(|t| t.spec()).collect();
        Agent { model, tools, specs, code: None, sys: sys.into(), max_steps: 8, max_tokens: 0, quick: None }
    }

    async fn quick(&self, model: &Arc<dyn Model>, cx: &Ctx, hist: &[Msg]) -> Option<Turn> {
        let q = self.quick.as_ref()?;
        let scene = (q.scene)(cx)?;
        let plain = |t: &str| t.lines().filter(|l| !l.starts_with("(now: ") && !l.starts_with("(focused app: ")).collect::<Vec<_>>().join("\n");
        let asks: Vec<String> = hist.iter().filter_map(|m| match m { Msg::User(t) => Some(plain(t)), _ => None }).collect();
        let ask = asks.iter().rev().find(|t| t.split_whitespace().count() > 2).or(asks.last())?;
        let did = cx.log.lock().unwrap().did.iter().rev().take(12).rev().cloned().collect::<Vec<_>>().join(", ");
        let text = format!("Request: {ask}\nDone so far: {}\nOn screen now:\n{scene}", if did.is_empty() { "nothing" } else { &did });
        let clock = std::time::Instant::now();
        let ask_for = async |lead: &str| -> Option<(String, f64)> { tokio::select! { biased; _ = cx.cancelled() => None, g = model.guess(q.sys, &text, lead) => g.ok()? } };
        if (q.typing)(cx) && let Some((words, sure)) = ask_for(q.text).await {
            let call = (q.write)(cx, ask, &words, sure);
            crate::trace("quick", clock, || serde_json::json!({"label": format!("type {words}"), "sure": sure, "used": call.is_some()}));
            if let Some(c) = call { return Some(Turn { calls: vec![Call { id: format!("quick{}", hist.len()), ..c }], ..Default::default() }) }
        }
        let clock = std::time::Instant::now();
        let (label, sure) = ask_for(q.lead).await?;
        let next = (q.pick)(cx, ask, &label, sure);
        if let Some(Next::End) = next {
            crate::trace("quick", clock, || serde_json::json!({"label": label, "sure": sure, "used": true}));
            return Some(Turn { text: DONE.into(), ..Default::default() })
        }
        let call = match next {
            Some(Next::Do(c)) => Some(c),
            Some(Next::Write) => {
                let (words, sure) = ask_for(q.text).await?;
                (q.write)(cx, ask, &words, sure)
            }
            _ => None,
        };
        let before = hist.iter().rev().find_map(|m| match m { Msg::Assistant(t) => t.calls.last(), _ => None });
        let call = call.filter(|c| before.is_none_or(|b| b.name != c.name || b.args != c.args));
        crate::trace("quick", clock, || serde_json::json!({"label": label, "sure": sure, "used": call.is_some(), "text": text}));
        let c = call?;
        Some(Turn { calls: vec![Call { id: format!("quick{}", hist.len()), ..c }], ..Default::default() })
    }

    pub fn rare(mut self, rare: &[(&str, &str)]) -> Self {
        let (shown, more) = More::split(self.specs, rare);
        self.specs = shown;
        self.tools.push(Arc::new(more));
        self
    }

    pub fn coded(mut self, rare: &[(&str, &str)]) -> Self {
        let code = Code::new(self.tools.iter().map(|t| t.spec()).filter(|s| s.name != crate::more::NAME).collect(), rare);
        self.code = Some(vec![code.spec()]);
        self.tools.push(Arc::new(code));
        self
    }

    pub fn has(&self, name: &str) -> bool { self.tools.iter().any(|t| t.name() == name) }

    pub async fn run(&self, cx: &Ctx, hist: &mut Vec<Msg>, user: String) -> Result<Done> { self.run_on(&self.model, cx, hist, user).await }

    pub async fn run_on(&self, model: &Arc<dyn Model>, cx: &Ctx, hist: &mut Vec<Msg>, user: String) -> Result<Done> { self.run_after(model, cx, hist, user, None).await }

    pub async fn run_after(&self, model: &Arc<dyn Model>, cx: &Ctx, hist: &mut Vec<Msg>, user: String, first: Option<Call>) -> Result<Done> {
        cx.log.lock().unwrap().asks = hist.iter().filter_map(|m| match m { Msg::User(t) => Some(t), _ => None }).chain([&user]).cloned().collect();
        hist.push(Msg::User(user));
        if let Some(c) = first && let Ok(o) = self.call(cx, &c.name, c.args.clone()).await {
            hist.push(Msg::Assistant(Turn { calls: vec![c.clone()], ..Default::default() }));
            hist.push(Msg::Tool { id: c.id, name: c.name, out: o.text });
        }
        let begun = cx.log.lock().unwrap().acts.len();
        self.go_on(model, cx, hist, None, begun).await
    }

    pub async fn go_on(&self, model: &Arc<dyn Model>, cx: &Ctx, hist: &mut Vec<Msg>, mut left: Option<Turn>, begun: usize) -> Result<Done> {
        let (mut target, mut usage) = (None, Usage::default());
        let specs = self.code.as_ref().unwrap_or(&self.specs);
        let fixed = self.sys.len() + specs.iter().map(|s| s.name.len() + s.desc.len() + s.schema.to_string().len()).sum::<usize>();
        let mut room = (model.context() as usize * 3).saturating_sub(fixed).max(4000);
        let stop = |hist: &mut Vec<Msg>, text: String, usage| {
            note(hist, &text);
            cx.emit(Event::Reply { text: text.clone(), done: true, at: None });
            cx.emit(Event::State { s: State::Idle });
            Ok(Done { text, end: End::Partial, usage })
        };
        let says = self.tools.iter().any(|t| t.name() == SAY);
        let (mut steps, mut fast, mut all) = (0, 0, 0);
        let park = &cx.s.park;
        let parked = |left: Option<Turn>, usage| { *park.left.lock().unwrap() = Some(left); Ok(Done { text: String::new(), end: End::Partial, usage }) };
        while steps < self.max_steps && all < self.max_steps * FAR {
            if park.is_on() { return parked(None, usage) }
            if take_steer(cx, hist) { fast = 0 }
            if self.max_tokens > 0 && !model.local() && usage.charged() >= self.max_tokens { return stop(hist, "I stopped at the token limit for one request, so this is not finished. Say continue to go on.".into(), usage) }
            let nudged = unheard(hist);
            if !nudged {
                if long(hist) >= RECENT + BATCH { compact(hist, RECENT) }
                if hist.iter().map(size).sum::<usize>() > room { compact(hist, 0) }
                fit(hist, room);
            }
            let owes = says && owes(cx, begun);
            let only: Vec<Spec> = if owes { self.specs.iter().filter(|s| s.name == SAY).cloned().collect() } else { vec![] };
            let again = left.take();
            let quick = if again.is_some() { again } else if fast < QUICK && !nudged && !owes { self.quick(model, cx, hist).await } else { None };
            if quick.is_some() { fast += 1 } else { steps += 1; all += 1; cx.emit(Event::State { s: State::Thinking }) }
            let thought = quick.is_none();
            let at = target;
            let clock = std::time::Instant::now();
            let on_text = |t: &str| if !says { cx.emit(Event::Reply { text: t.into(), done: false, at }) };
            let turn = if let Some(t) = quick { Some(Ok(t)) } else { tokio::select! {
                biased;
                _ = cx.cancelled() => None,
                _ = park.asked() => { if nudged { hist.truncate(hist.len() - 2) } return parked(None, usage) }
                t = model.turn(&self.sys, hist, if owes { &only } else { specs }, &on_text) => Some(t),
            } };
            if nudged { hist.truncate(hist.len() - 2) }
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
            if thought { crate::trace("model", clock, || serde_json::json!({"in": turn.usage.input, "out": turn.usage.output, "cached": turn.usage.cached, "thought": turn.reasoning.as_deref().map_or(0, str::len), "calls": turn.calls.iter().map(|c| &c.name).collect::<Vec<_>>()})); }
            let (held, most) = (hist.iter().map(size).sum::<usize>(), model.context() as u64);
            let used = turn.usage.input + turn.usage.output;
            if turn.stop == Halt::Cut && used * 10 >= most * 9 && room > 2000 { room = room.min(held) / 2; continue }
            if used * 4 > most * 3 { room = room.min(held * 2 / 3).max(2000) }
            if turn.stop == Halt::Refused {
                let text = if says || turn.text.is_empty() { "The model declined to answer this.".to_string() } else { turn.text.clone() };
                note(hist, &text);
                cx.emit(Event::Reply { text: text.clone(), done: true, at: target });
                cx.emit(Event::State { s: State::Idle });
                return Ok(Done { text, end: End::Refused, usage });
            }
            if turn.stop == Halt::Cut { return stop(hist, format!("{}\n(The answer was cut off by the model's length limit.)", if says { "" } else { &turn.text }).trim_start().into(), usage) }
            if turn.calls.is_empty() {
                let went = acted(cx, begun);
                hist.push(Msg::Assistant(turn.clone()));
                if take_steer(cx, hist) { continue }
                if says && !nudged && !(went && shown(&turn.text).is_empty()) { hist.push(Msg::User(UNHEARD.into())); continue }
                compact(hist, 0);
                if says && !went {
                    let tried = cx.log.lock().unwrap().acts[begun..].iter().any(|a| !a.reads);
                    return stop(hist, if tried { "The last step did not work, so this may not be finished." } else { "I have no answer for that." }.into(), usage)
                }
                let text = if says { "" } else { shown(&turn.text) }.to_string();
                cx.emit(Event::Reply { text: text.clone(), done: true, at: target });
                cx.emit(Event::State { s: State::Idle });
                return Ok(Done { text, end: End::Completed, usage });
            }
            hist.push(Msg::Assistant(turn.clone()));
            cx.emit(Event::State { s: State::Acting });
            let calls: Vec<Call> = turn.calls.iter().map(real).collect();
            let from = cx.log.lock().unwrap().acts.len();
            let outs = self.batch(cx, &calls).await;
            if let Some(state) = park.state.lock().unwrap().take() && turn.calls.len() == 1 {
                hist.pop();
                let mut turn = turn.clone();
                turn.calls[0].args["state"] = state;
                return parked(Some(turn), usage);
            }
            let new: Vec<Act> = cx.log.lock().unwrap().acts[from..].to_vec();
            let mut denied = false;
            if calls.iter().zip(&outs).any(|(c, o)| !self.reads(c) && o.as_ref().is_ok_and(|o| ["The window changed", " opened window "].iter().any(|w| o.text.contains(w)))) { steps = 0 }
            let over = |n: &str| [SAY, FINISH].contains(&n);
            let ends = calls.iter().all(|c| over(&c.name) || [code::NAME, "steps"].contains(&c.name.as_str())) && outs.iter().all(|o| o.is_ok()) && new.last().is_some_and(|a| a.ok && over(&a.tool));
            for (c, o) in turn.calls.iter().zip(outs) {
                let o = o.unwrap_or_else(|e| Out::from(format!("error: {e}")));
                denied |= o.text.trim_start_matches("error: ").lines().next() == Some(DENIED);
                target = o.target.or(target);
                hist.push(Msg::Tool { id: c.id.clone(), name: c.name.clone(), out: o.text });
            }
            if !denied && ends {
                if take_steer(cx, hist) { continue }
                let text = new.iter().filter(|a| a.ok && over(&a.tool) && !report(&a.args)).filter_map(|a| a.args["text"].as_str()).collect::<Vec<_>>().join("\n");
                note(hist, &text);
                cx.emit(Event::Reply { text: text.clone(), done: true, at: target });
                cx.emit(Event::State { s: State::Idle });
                return Ok(Done { text, end: End::Completed, usage });
            }
            if denied { return stop(hist, REFUSED.into(), usage).map(|d| Done { end: End::Refused, ..d }) }
            let last = cx.log.lock().unwrap().acts.last().map(|a| (a.tool.clone(), a.args.clone()));
            if let Some(why) = calls.iter().map(|c| (c.name.clone(), c.args.clone())).chain(last).find_map(|(name, args)| failed(cx, &name, &args).filter(|f| f.0 > TRIES + 1)).map(|f| f.1) {
                return stop(hist, format!("I kept trying the same thing and it did not work: {why}"), usage)
            }
        }
        stop(hist, format!("I stopped after {all} steps, so this is not finished. Say continue to go on."), usage)
    }

    fn reads(&self, c: &Call) -> bool { self.tools.iter().find(|t| t.name() == c.name).is_some_and(|t| t.reads(&c.args)) }

    async fn batch(&self, cx: &Ctx, calls: &[Call]) -> Vec<Result<Out>> {
        let reads = |c: &Call| self.reads(c);
        let (mut outs, mut broken) = (vec![], false);
        for group in calls.chunk_by(|a, b| reads(a) && reads(b)) {
            if reads(&group[0]) {
                outs.extend(join_all(group.iter().map(|c| self.call(cx, &c.name, c.args.clone()))).await);
            } else if broken {
                outs.push(Err(anyhow::anyhow!("skipped: an earlier action in this step did not go through")));
            } else {
                let one = |c: Call| self.nested(cx, c);
                let many = self.tools.iter().find(|t| t.name() == group[0].name).and_then(|t| t.each(&group[0].args, cx, &one));
                let clock = std::time::Instant::now();
                let r = match many { Some(run) => run.await, None => one(group[0].clone()).await };
                if group[0].name == code::NAME { crate::trace("script", clock, || serde_json::json!({"code": group[0].args["code"], "ok": r.is_ok(), "out": r.as_ref().map_or_else(|e| e.to_string(), |o| o.text.clone()).chars().take(1200).collect::<String>()})) }
                broken = !r.as_ref().is_ok_and(|o| o.text != DENIED);
                outs.push(r);
            }
        }
        outs
    }

    fn nested<'a>(&'a self, cx: &'a Ctx, c: Call) -> futures::future::BoxFuture<'a, Result<Out>> {
        Box::pin(async move {
            let one = |c: Call| -> futures::future::BoxFuture<'_, Result<Out>> { Box::pin(async move { self.call(cx, &c.name, c.args).await }) };
            let many = self.tools.iter().find(|t| t.name() == c.name && c.name != code::NAME).and_then(|t| t.each(&c.args, cx, &one));
            match many { Some(run) => run.await, None => one(c.clone()).await }
        })
    }

    pub async fn call(&self, cx: &Ctx, name: &str, args: serde_json::Value) -> Result<Out> {
        let args = match self.tools.iter().find(|t| t.name() == name) { Some(t) => { let reads = t.reads(&args); mend(args, &t.spec().schema, name, reads) } None => args };
        let reads = self.tools.iter().find(|t| t.name() == name).is_some_and(|t| t.reads(&args));
        let (at, clock, n) = (dome_memory::now_ms(), std::time::Instant::now(), cx.log.lock().unwrap().acts.len());
        let keep = !reads && !cx.private && !QUIET.contains(&name);
        if keep { cx.remember(name, &args, n, at, "running", "", 0).await }
        let mut r = self.perform(cx, name, args.clone()).await;
        let no = match &r { Ok(o) => o.text == DENIED, Err(e) => e.to_string() == DENIED };
        if no && cx.s.park.unasked() { r = Err(anyhow::anyhow!(UNASKED)) }
        let (out, ok, verified) = match &r { Ok(o) => (o.text.clone(), o.text != DENIED, o.verified), Err(e) => (e.to_string(), false, false) };
        if let Ok(o) = &r {
            let mut log = cx.log.lock().unwrap();
            if o.doubt { log.doubt = Some(format!("{name}: {}", o.text.lines().next().unwrap_or("").chars().take(300).collect::<String>())) } else if o.verified && ["verify", "wait"].contains(&name) { log.doubt = None }
        }
        let (denied, ms) = (out == DENIED, clock.elapsed().as_millis() as u64);
        crate::trace("tool", clock, || serde_json::json!({"name": name, "args": args, "ok": ok, "chars": out.len(), "out": out.chars().take(1200).collect::<String>()}));
        if keep { cx.remember(name, &args, n, at, if denied { "denied" } else if verified { "verified" } else if ok { "sent" } else { "failed" }, &out, ms).await }
        cx.log.lock().unwrap().acts.push(Act { tool: name.into(), args, out, ok, verified, denied, reads, at, ms });
        r
    }

    async fn perform(&self, cx: &Ctx, name: &str, args: serde_json::Value) -> Result<Out> {
        if cx.stopped() { anyhow::bail!("stopped") }
        if let Some((n, why)) = failed(cx, name, &args) && n >= TRIES { anyhow::bail!("{}{}", if why.starts_with(SAME) { "" } else { SAME }, why) }
        let t = self.tools.iter().find(|t| t.name() == name).ok_or_else(|| anyhow::anyhow!("no tool {name}"))?;
        anyhow::ensure!(args.get(BROKEN).is_none(), "the arguments were not a JSON object");
        if !self.specs.iter().any(|s| s.name == name) { unlike(&args, &t.spec().schema)? }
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
            confirm: ans.clone(), screen: None, input: None, state_dir: d.0.clone(), stop: Default::default(), park: Default::default(), steer: Default::default() };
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
            Turn { text: "both said".into(), ..Default::default() },
        ])));
        let a = Agent::new(model, registry(), "sys");
        let mut h = vec![];
        let d = a.run(&cx, &mut h, "go".into()).await.unwrap();
        assert_eq!((d.text.as_str(), d.end), ("both said", End::Completed));
        assert!(matches!(&h[2], Msg::Tool { out, .. } if out == "a…"), "used results are compacted: {:?}", h[2]);
        let mut saw_reply = false;
        while let Ok(e) = rx.try_recv() { if let Event::Reply { text, .. } = e { saw_reply |= text == "both said" } }
        assert!(saw_reply, "without the say tool, text is the answer");
    }

    #[tokio::test]
    async fn after_acting_only_say_is_heard() {
        async fn run(turns: Vec<Turn>) -> (String, String) {
            let (cx, _, _d) = ctx(true);
            let mut rx = cx.s.events.subscribe();
            let mut tools = registry();
            struct Say;
            impl DynTool for Say {
                fn spec(&self) -> Spec { Spec { name: agent::SAY.into(), desc: String::new(), schema: serde_json::json!({}) } }
                fn reads(&self, _: &serde_json::Value) -> bool { true }
                fn prepare(&self, _: serde_json::Value, _: &Ctx) -> Result<(Tier, String, tool::Run)> { Ok((Tier::Auto, String::new(), Box::pin(async { Ok(Out::from("said")) }))) }
            }
            tools.push(Arc::new(Say));
            let a = Agent::new(Arc::new(agent::Scripted(Mutex::new(turns))), tools, "");
            let d = a.run(&cx, &mut vec![], "go".into()).await.unwrap();
            let mut heard = String::new();
            while let Ok(e) = rx.try_recv() { if let Event::Reply { text, .. } = e { heard += &text } }
            (d.text, heard)
        }
        let act = || Turn { calls: vec![call("1", "echo", serde_json::json!({"text":"a"}))], ..Default::default() };
        let text = |t: &str| Turn { text: t.into(), ..Default::default() };
        let say = Turn { calls: vec![call("2", agent::SAY, serde_json::json!({"text":"One is missing."}))], ..Default::default() };
        let answer = Turn { calls: vec![call("3", agent::SAY, serde_json::json!({"text":"It is 4 pm."}))], ..Default::default() };
        let bad = || Turn { calls: vec![call("4", "absent", serde_json::json!({}))], ..Default::default() };
        let none = (String::new(), String::new());
        let both = |t: &str| (t.to_string(), t.to_string());
        assert_eq!(run(vec![act(), text("Done.")]).await, none, "ends at once");
        assert_eq!(run(vec![act(), text("I did it all!"), text("Done.")]).await, none);
        assert_eq!(run(vec![text("It is 4 pm."), answer]).await, both("It is 4 pm."), "she is told to use the tool");
        assert_eq!(run(vec![text("It is 4 pm."), text("It is 4 pm.")]).await, both("I have no answer for that."), "text is never shown");
        assert_eq!(run(vec![act(), bad(), text("Done."), text("Done.")]).await, both("The last step did not work, so this may not be finished."));
        assert_eq!(run(vec![act(), say]).await, ("One is missing.".into(), "One is missing.".into()));
        let report = Turn { calls: vec![call("5", agent::SAY, serde_json::json!({"text":"Done: I did it.", "about":"done_report"}))], ..Default::default() };
        assert_eq!(run(vec![act(), report]).await, (String::new(), String::new()), "success is silent");
        let bare = |t: &str| Turn { calls: vec![call("6", agent::SAY, serde_json::json!({"text":t}))], ..Default::default() };
        assert_eq!(run(vec![act(), bare("Done, but one could not be moved.")]).await, both("Done, but one could not be moved."), "a miss is never swallowed");
        assert_eq!(run(vec![act(), bare("It costs 4.")]).await, both("It costs 4."));
        let asked = Turn { calls: vec![call("7", agent::SAY, serde_json::json!({"text":"Done, it costs 4.", "about":"asked_for"}))], ..Default::default() };
        assert_eq!(run(vec![act(), asked]).await, both("Done, it costs 4."));
    }

    #[tokio::test]
    async fn an_end_without_an_answer_leaves_only_say() {
        struct Sly(Mutex<Vec<Vec<String>>>);
        impl Model for Sly {
            fn turn<'a>(&'a self, _: &'a str, _: &'a [Msg], specs: &'a [Spec], _: &'a (dyn Fn(&str) + Sync)) -> futures::future::BoxFuture<'a, Result<Turn>> {
                Box::pin(async move {
                    let names: Vec<String> = specs.iter().map(|s| s.name.clone()).collect();
                    let c = if names == [agent::SAY] { call("2", agent::SAY, serde_json::json!({"text":"391"})) } else { call("1", agent::FINISH, serde_json::json!({})) };
                    self.0.lock().unwrap().push(names);
                    Ok(Turn { calls: vec![c], ..Default::default() })
                })
            }
        }
        struct Fake(&'static str, bool);
        impl DynTool for Fake {
            fn spec(&self) -> Spec { Spec { name: self.0.into(), desc: String::new(), schema: serde_json::json!({}) } }
            fn reads(&self, _: &serde_json::Value) -> bool { true }
            fn prepare(&self, _: serde_json::Value, _: &Ctx) -> Result<(Tier, String, tool::Run)> { let ok = self.1; Ok((Tier::Auto, String::new(), Box::pin(async move { if ok { Ok(Out::from("said")) } else { anyhow::bail!("nothing was done yet") } }))) }
        }
        let (cx, _, _d) = ctx(true);
        let mut tools = registry();
        tools.extend([Arc::new(Fake(agent::SAY, true)) as Arc<dyn DynTool>, Arc::new(Fake(agent::FINISH, false))]);
        let model = Arc::new(Sly(Mutex::new(vec![])));
        let d = Agent::new(model.clone(), tools, "").run(&cx, &mut vec![], "What is 17 times 23?".into()).await.unwrap();
        assert_eq!((d.text.as_str(), model.0.lock().unwrap().len()), ("391", 2));
    }

    #[tokio::test]
    async fn a_first_call_is_made_before_the_model_is_asked() {
        let (cx, _, _d) = ctx(true);
        let model: Arc<dyn Model> = Arc::new(agent::Scripted(Mutex::new((0..2).map(|_| Turn { text: "done".into(), ..Default::default() }).collect())));
        let (a, mut h) = (Agent::new(model.clone(), registry(), ""), vec![]);
        a.run_after(&model, &cx, &mut h, "go".into(), Some(call("first", "echo", serde_json::json!({"text":"seen"})))).await.unwrap();
        assert!(matches!(&h[..3], [Msg::User(_), Msg::Assistant(t), Msg::Tool { id, .. }] if t.calls[0].id == *id), "{h:?}");
        a.run_after(&model, &cx, &mut h, "go".into(), Some(call("first", "absent", serde_json::json!({})))).await.ok();
        assert_eq!(h.iter().filter(|m| matches!(m, Msg::Tool { .. })).count(), 1, "one that fails leaves no trace");
    }

    #[test]
    fn a_near_miss_of_an_argument_name_is_mended_and_nothing_else_is() {
        let by = serde_json::json!({"properties": {"path": {"type": "string"}, "text": {"type": "string"}}});
        let to = |a| mend(a, &by, "verify", true);
        assert_eq!(to(serde_json::json!({"file": "a", "contains": "b"})), serde_json::json!({"path": "a", "text": "b"}));
        assert_eq!(to(serde_json::json!({"paths": ["a"]})), serde_json::json!({"path": "a"}));
        for same in [serde_json::json!({"paths": ["a", "b"]}), serde_json::json!({"path": "a", "file": "b"}), serde_json::json!({"action": "x"}), serde_json::json!({"path": "a", "check": "total"})] { assert_eq!(to(same.clone()), same) }
        for (odd, plain) in [(serde_json::json!({"do": "file", "path": "a"}), serde_json::json!({"path": "a"})), (serde_json::json!({"check": "text", "text": "b"}), serde_json::json!({"text": "b"}))] { assert_eq!(to(odd), plain) }
        assert_eq!(mend(serde_json::json!({"do": "text"}), &by, "x", false), serde_json::json!({"do": "text"}), "only a tool that reads may ignore one");
        let wrapped = |args| { let c = more::real(&call("1", "more", args)); (c.name, c.args) };
        for args in [serde_json::json!({"tool":"verify","args":{"path":"a"}}), serde_json::json!({"tool":"verify","args":{"tool":"verify","args":{"path":"a"}}}), serde_json::json!({"tool":"verify","path":"a"}), serde_json::json!({"tool":"verify","args":{"tool":"verify","path":"a"}})] { assert_eq!(wrapped(args), ("verify".into(), serde_json::json!({"path":"a"}))) }
        assert_eq!(wrapped(serde_json::json!({"tool":"undo","args":{}})).0, "undo");
        assert_eq!(wrapped(serde_json::json!({"tool":"verify"})).0, "more");
    }

    #[tokio::test]
    async fn a_rare_tool_is_described_when_asked_and_runs_as_itself() {
        let (cx, _, _d) = ctx(true);
        let more = |args| Turn { calls: vec![call("1", "more", args)], ..Default::default() };
        let turns = vec![more(serde_json::json!({"tool":"echo"})), more(serde_json::json!({"tool":"echo","args":{"text":"hey"}})), Turn { text: "done".into(), ..Default::default() }];
        let a = Agent::new(Arc::new(agent::Scripted(Mutex::new(turns))), registry(), "").rare(&[("echo", "says it back"), ("absent", "x")]);
        let shown: Vec<&str> = a.specs.iter().map(|s| s.name.as_str()).collect();
        assert!(!shown.contains(&"echo") && shown.contains(&"more") && a.has("echo"), "{shown:?}");
        assert!(!a.specs.last().unwrap().desc.contains("absent"));
        a.run(&cx, &mut vec![], "go".into()).await.unwrap();
        let log = cx.log.lock().unwrap();
        assert!(log.acts[0].tool == "more" && log.acts[0].out.contains("text"), "{}", log.acts[0].out);
        assert!(log.acts[1].tool == "echo" && log.acts[1].ok && log.acts[1].args["text"] == "hey");
        drop(log);
        let e = a.call(&cx, "echo", serde_json::json!({"wrong":1})).await.unwrap_err().to_string();
        assert!(e.contains("no wrong") && e.contains("It takes") && e.contains("text"), "{e}");
        let by = serde_json::json!({"properties":{"by":{"enum":["kind"]},"paths":{}},"required":["paths"]});
        let why = |args| unlike(&args, &by).map_err(|e| e.to_string());
        assert!(why(serde_json::json!({"by":"kind"})).unwrap_err().contains("paths is missing"));
        assert!(why(serde_json::json!({"paths":[],"by":"type"})).unwrap_err().contains("by cannot be that"));
        assert!(why(serde_json::json!({"paths":[],"by":"kind"})).is_ok());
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
        struct Small(Mutex<Vec<usize>>, bool);
        impl Model for Small {
            fn turn<'a>(&'a self, _: &'a str, hist: &'a [Msg], _: &'a [Spec], _: &'a (dyn Fn(&str) + Sync)) -> futures::future::BoxFuture<'a, Result<Turn>> {
                Box::pin(async move {
                    let n = hist.iter().map(size).sum();
                    self.0.lock().unwrap().push(n);
                    if n > 3000 && self.1 { return Ok(Turn { stop: Halt::Cut, usage: Usage { input: self.context() as u64, ..Default::default() }, ..Default::default() }) }
                    if n > 3000 { return Err(Fault::new(crate::Kind::TooLong, "").into()) }
                    Ok(Turn { text: "fine".into(), ..Default::default() })
                })
            }
        }
        for full in [false, true] {
            let (cx, _, _d) = ctx(false);
            let model = Arc::new(Small(Mutex::new(vec![]), full));
            let mut hist = vec![Msg::User("old ".repeat(2000)), Msg::Assistant(Turn { text: "ok".into(), ..Default::default() })];
            let done = Agent::new(model.clone(), registry(), "").run(&cx, &mut hist, "new".into()).await.unwrap();
            assert_eq!(done.text, "fine");
            assert!(model.0.lock().unwrap().len() > 1 && matches!(&hist[0], Msg::User(t) if t == "new"));
        }
    }

    #[tokio::test]
    async fn a_script_uses_the_tools_under_the_same_rules() {
        let say = |code: &str| Turn { calls: vec![Call { id: "1".into(), name: code::NAME.into(), args: serde_json::json!({"code": code}) }], ..Default::default() };
        let run = async |yes: bool, codes: &[&str]| {
            let (cx, ans, _d) = ctx(yes);
            let a = Agent::new(Arc::new(Scripted(Mutex::new(codes.iter().map(|c| say(c)).chain([Turn { text: "end".into(), ..Default::default() }]).collect()))), registry(), "").coded(&[("danger", "risky")]);
            let mut hist = vec![];
            let d = a.run(&cx, &mut hist, "go".into()).await.unwrap();
            let outs: Vec<String> = hist.iter().filter_map(|m| match m { Msg::Tool { out, .. } => Some(out.clone()), _ => None }).collect();
            let used: Vec<String> = cx.log.lock().unwrap().acts.iter().map(|a| a.tool.clone()).collect();
            (outs, used, ans.1.lock().unwrap().len(), d)
        };
        let (outs, used, ..) = run(true, &["const t = await tools.echo({text: 'hi'}); const u = await tools.echo({text: t.split('\\n')[0] + '!'}); return [t.length, u.split('\\n')[0]]"]).await;
        assert_eq!((outs[0].as_str(), used.len()), ("[14,\"hi!\"]", 2));
        let (outs, ..) = run(true, &["tools.echo({text: 'last'})"]).await;
        assert!(outs[0].starts_with("last"), "without a return the last answer comes back");
        let (outs, ..) = run(true, &["return search('risky danger')"]).await;
        assert!(outs[0].contains("tools.danger("), "{outs:?}");
        let (outs, used, asked, d) = run(false, &["try { await tools.danger() } catch (e) {} tools.echo({text: 'after'})"]).await;
        assert_eq!((used, asked, d.end, outs[0].as_str()), (vec!["danger".to_string()], 1, End::Refused, DENIED), "a no ends the script");
        let (outs, ..) = run(true, &["await tools.echo({text: 'one'}); await tools.echo({txt: 1})"]).await;
        assert!(outs[0].contains("tools.echo({text: string})"), "{outs:?}");
        let (cx, ..) = ctx(true);
        let a = Agent::new(Arc::new(Scripted(Mutex::new(vec![]))), registry(), "").coded(&[]);
        let code = "console.log('one was fine'); await tools.echo({text: 'one'}); throw new Error('two broke')";
        let e = a.batch(&cx, &[Call { id: "1".into(), name: code::NAME.into(), args: serde_json::json!({"code": code}) }]).await.remove(0).unwrap_err().to_string();
        assert!(e.contains("one was fine") && e.contains("two broke"), "{e}");
        let (outs, used, ..) = run(true, &["while (true) await tools.echo({text: 'x'})"]).await;
        assert!(outs[0].contains("more than 300 calls") && used.len() == 300, "{}", used.len());
        let (outs, ..) = run(true, &["while (true) {}"]).await;
        assert!(outs[0].starts_with("error: "), "{outs:?}");
    }

    #[derive(Deserialize, JsonSchema)]
    struct Restart {}
    impl Tool for Restart {
        const NAME: &'static str = "restart";
        const DESC: &'static str = "restart her";
        async fn run(self, cx: Ctx) -> Result<Out> { cx.s.park.now(); Ok("restarting".into()) }
    }

    #[tokio::test]
    async fn a_script_goes_on_after_a_restart_and_repeats_nothing() {
        let agent = |turns| Agent::new(Arc::new(Scripted(Mutex::new(turns))), vec![stat::<Echo>(), stat::<Restart>()], "").coded(&[]);
        let code = "const seen = []; for (const w of ['a', 'b', 'c']) { seen.push((await tools.echo({text: w})).split('\\n')[0]); if (w == 'b') await tools.restart() } return seen.join('')";
        let a = agent(vec![Turn { calls: vec![Call { id: "1".into(), name: code::NAME.into(), args: serde_json::json!({"code": code}) }], ..Default::default() }]);
        let (cx, ..) = ctx(true);
        let mut hist = vec![];
        a.run(&cx, &mut hist, "go".into()).await.unwrap();
        let left = cx.s.park.left.lock().unwrap().take().expect("paused");
        let kept = serde_json::to_string(&(&hist, &left, &*cx.log.lock().unwrap())).unwrap();

        let (mut hist, left, log): (Vec<Msg>, Option<Turn>, Log) = serde_json::from_str(&kept).unwrap();
        assert!(left.is_some());
        let (cx, ..) = ctx(true);
        *cx.log.lock().unwrap() = log;
        let a = agent(vec![Turn { text: "end".into(), ..Default::default() }]);
        a.go_on(&a.model, &cx, &mut hist, left, 0).await.unwrap();
        assert!(hist.iter().any(|m| matches!(m, Msg::Tool { out, .. } if out == "abc")), "{hist:?}");
        let used: Vec<String> = cx.log.lock().unwrap().acts.iter().map(|a| a.args["text"].as_str().unwrap_or("restart").to_string()).collect();
        assert_eq!(used, ["a", "b", "restart", "c"], "each step ran once");
    }

    struct Silent;
    impl Confirm for Silent { fn ask<'a>(&'a self, _: Front, _: &'a str) -> BoxFuture<'a, bool> { Box::pin(std::future::pending()) } }

    #[tokio::test]
    async fn a_question_cut_off_by_a_restart_is_not_a_no() {
        let one = |id: &str, name: &str, args| Call { id: id.into(), name: name.into(), args };
        for (coded, call) in [(false, one("1", "danger", serde_json::json!({}))), (true, one("1", code::NAME, serde_json::json!({"code": "await tools.danger()"})))] {
            let a = Agent::new(Arc::new(Scripted(Mutex::new(vec![Turn { calls: vec![call], ..Default::default() }]))), registry(), "");
            let a = if coded { a.coded(&[]) } else { a };
            let (mut cx, ..) = ctx(true);
            let s = Arc::get_mut(&mut cx.s).unwrap();
            s.confirm = Arc::new(Silent);
            let (mut hist, park) = (vec![], cx.s.clone());
            tokio::spawn(async move { tokio::time::sleep(std::time::Duration::from_millis(50)).await; park.park.now() });
            tokio::time::timeout(std::time::Duration::from_secs(5), a.run(&cx, &mut hist, "go".into())).await.expect("does not wait for the answer").unwrap();
            let left = cx.s.park.left.lock().unwrap().take().expect("kept for later");
            assert!(left.is_some() || hist.iter().any(|m| matches!(m, Msg::Tool { out, .. } if out.contains(UNASKED))), "{hist:?}");
            assert!(!cx.log.lock().unwrap().acts.iter().any(|a| a.denied));
        }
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
        assert_eq!(Usage { input: 1000, cached: 900, output: 50, ..Default::default() }.charged(), 240, "what was cached costs a tenth");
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
        assert!(registry().iter().all(|t| t.name() == t.spec().name));
        let s = tool::schema::<Echo>();
        assert_eq!(s, serde_json::json!({"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}));
    }

    #[tokio::test]
    async fn a_word_while_working_changes_the_next_step() {
        struct Hush;
        impl DynTool for Hush {
            fn spec(&self) -> Spec { Spec { name: "hush".into(), desc: "t".into(), schema: serde_json::json!({"type":"object"}) } }
            fn reads(&self, _: &serde_json::Value) -> bool { true }
            fn prepare(&self, _: serde_json::Value, cx: &Ctx) -> Result<(Tier, String, tool::Run)> {
                cx.s.steer.say("no, the blue one");
                Ok((Tier::Auto, String::new(), Box::pin(async { Ok(Out::from("heard")) })))
            }
        }
        struct Odd { turns: std::sync::atomic::AtomicUsize, saw: std::sync::Mutex<String> }
        impl Model for Odd {
            fn turn<'a>(&'a self, _: &'a str, h: &'a [Msg], _: &'a [Spec], _: &'a (dyn Fn(&str) + Sync)) -> futures::future::BoxFuture<'a, Result<Turn>> {
                Box::pin(async move {
                    let n = self.turns.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if n == 0 { return Ok(Turn { calls: vec![call("1", "hush", serde_json::json!({}))], ..Default::default() }) }
                    let seen = h.iter().rev().find_map(|m| match m { Msg::User(t) if t.contains("no, the blue one") => Some(t.clone()), _ => None }).unwrap_or_default();
                    *self.saw.lock().unwrap() = seen;
                    Ok(Turn { text: if self.saw.lock().unwrap().is_empty() { "unchanged".into() } else { "changed".into() }, ..Default::default() })
                })
            }
        }
        let (cx, _, _d) = ctx(true);
        let mut tools = registry();
        tools.push(Arc::new(Hush));
        let model = Arc::new(Odd { turns: Default::default(), saw: Default::default() });
        let a = Agent::new(model.clone(), tools, "");
        let d = a.run(&cx, &mut vec![], "paint the blue one".into()).await.unwrap();
        assert_eq!((d.text.as_str(), model.saw.lock().unwrap().as_str()), ("changed", "The user said while you were working, as a new instruction for this task: no, the blue one\nFollow it and change what you do next."));
    }
}
