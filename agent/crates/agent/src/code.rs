use crate::{DENIED, FINISH, SAY};
use dome_core::{Call, Ctx, DynTool, Each, Out, Result, Run, Spec, Tier};
use futures::future::BoxFuture;
use psychoscript::{Clock, HostError, HostFunction, HostValue, Limits, Outcome, ProgramOptions, RunOutcome, Runtime, Translate, TranslatePromises, to_bytes};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

pub const NAME: &str = "execute";
const MOST: usize = 12_000;
const CALLS: usize = 300;

pub struct Code { all: Vec<Spec>, desc: String }

fn kind(s: &Value) -> String {
    if let Some(e) = s["enum"].as_array() { return e.iter().filter(|v| !v.is_null()).map(Value::to_string).collect::<Vec<_>>().join("|") }
    match s["type"].as_str() {
        Some("integer") => "number".into(),
        Some("array") => match kind(&s["items"]) { k if k.contains('|') => format!("({k})[]"), k => format!("{k}[]") },
        Some("object") if s["properties"].is_object() => fields(s),
        Some(t) => t.into(),
        None => "any".into(),
    }
}

fn fields(s: &Value) -> String {
    let must = |k: &str| s["required"].as_array().is_some_and(|r| r.iter().any(|x| x == k));
    let all = s["properties"].as_object().into_iter().flatten().map(|(k, v)| {
        let why = v["description"].as_str().map(|d| format!(" /*{}*/", d.trim_end_matches('.'))).unwrap_or_default();
        format!("{k}{}: {}{why}", if must(k) { "" } else { "?" }, kind(v))
    });
    format!("{{{}}}", all.collect::<Vec<_>>().join(", "))
}

pub fn signature(s: &Spec) -> String {
    let takes = if s.schema["properties"].as_object().is_some_and(|p| !p.is_empty()) { fields(&s.schema) } else { String::new() };
    format!("tools.{}({takes}) // {}", s.name, s.desc)
}

fn search(all: &[Spec], words: &str) -> Vec<String> {
    let words: Vec<String> = words.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 1).map(String::from).collect();
    let mut hits: Vec<(usize, String)> = all.iter().map(|s| { let t = signature(s); let low = t.to_lowercase(); (words.iter().filter(|w| low.contains(w.as_str())).count(), t) }).filter(|h| h.0 > 0 || words.is_empty()).collect();
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    if hits.is_empty() { return vec![format!("nothing; there is {}", all.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "))] }
    hits.into_iter().take(4).map(|h| h.1).collect()
}

type Asked = (String, Value, oneshot::Sender<std::result::Result<String, String>>);

fn runtime(all: Vec<Spec>, tx: mpsc::UnboundedSender<Asked>) -> Runtime {
    let find = { let all = all.clone(); HostFunction::new(move |args, _| HostValue::array(search(&all, args.first().and_then(|a| a.as_str()).unwrap_or("")).into_iter().map(HostValue::from))) };
    let tools = all.into_iter().map(|s| {
        let (name, tx) = (s.name, tx.clone());
        (name.clone(), HostValue::from(HostFunction::new_async(move |args, _| {
            let given = match args.first() { None | Some(HostValue::Undefined) => Some(json!({})), Some(a) => a.to_json() };
            let (back, reply) = oneshot::channel();
            let sent = given.is_some_and(|given| tx.send((name.clone(), given, back)).is_ok());
            async move {
                let r = if sent { reply.await.unwrap_or_else(|_| Err("stopped".into())) } else { Err("a tool takes plain values".into()) };
                r.map(HostValue::from).map_err(|e| HostValue::from(HostError::new(e)))
            }
        }).idempotent()))
    }).chain([("search".to_string(), HostValue::from(find.clone()))]).collect::<Vec<_>>();
    Runtime::make().globals(move |_| [("tools", HostValue::object(tools.clone())), ("search", HostValue::from(find.clone()))])
        .translate(Translate { promises: TranslatePromises::Await, ..Default::default() })
        .limits(Limits { slice_ms: Some(10_000), clock: Clock::ThreadCpu, max_heap_bytes: Some(64 << 20), max_output_bytes: Some(MOST), ..Default::default() })
}

fn told(o: Outcome) -> std::result::Result<Option<String>, String> {
    let said = o.log_lines().join("\n");
    let v = o.json().map_err(|d| if said.is_empty() { d.message_lossy() } else { format!("{}\nIt had logged: {said}", d.message_lossy()) })?;
    let v = match v { Value::Null => None, Value::String(s) => Some(s), v => Some(v.to_string()) };
    Ok(match (said.is_empty(), v) { (true, v) => v, (_, None) => Some(said), (_, Some(v)) => Some(format!("{said}\n{v}")) })
}

impl Code {
    pub fn new(specs: Vec<Spec>, rare: &[(&str, &str)]) -> Self {
        let (more, shown): (Vec<&Spec>, Vec<&Spec>) = specs.iter().partition(|s| rare.iter().any(|r| r.0 == s.name));
        let hints: Vec<String> = rare.iter().filter(|r| more.iter().any(|s| s.name == r.0)).map(|r| format!("{} ({})", r.0, r.1)).collect();
        let desc = format!("Run JavaScript that does the job in as few rounds as possible: call tools, use what they return, decide, go on, and end with tools.done() or tools.say() in the same script. await every call: it gives its result as text and throws when it did not work. return hands text back to you: do that only when you have to read it yourself before you can go on. There is nothing else: no files, network or timers.\n{}\nsearch(words) shows how to call the others: {}.",
            shown.iter().map(|s| signature(s)).collect::<Vec<_>>().join("\n"), hints.join(", "));
        Code { all: specs, desc }
    }
}

fn plain(code: &str) -> String {
    let c = code.trim();
    c.strip_prefix("```").and_then(|c| c.split_once('\n')).map_or(c, |c| c.1.trim_end().trim_end_matches("```")).to_string()
}

impl DynTool for Code {
    fn spec(&self) -> Spec {
        Spec { name: NAME.into(), desc: self.desc.clone(), schema: json!({"type":"object","properties":{"code":{"type":"string"}},"required":["code"]}) }
    }
    fn prepare(&self, _: Value, _: &Ctx) -> Result<(Tier, String, Run)> { anyhow::bail!("nothing was done: code is missing") }
    fn each<'a>(&'a self, args: &Value, cx: &'a Ctx, call: &'a Each<'a>) -> Option<BoxFuture<'a, Result<Out>>> {
        let (code, args) = (plain(args["code"].as_str().filter(|c| !c.trim().is_empty())?), args.clone());
        Some(Box::pin(async move {
            let (tx, mut rx) = mpsc::unbounded_channel::<Asked>();
            let from = cx.log.lock().unwrap().acts.len();
            let runtime = runtime(self.all.clone(), tx);
            let program = match args["state"].as_object() {
                Some(_) => runtime.resume_bytes(&serde_json::to_vec(&args["state"])?).map_err(|e| anyhow::anyhow!("the script could not go on after the restart: {e}"))?,
                None => runtime.program(&code, &ProgramOptions::new()),
            };
            let stop = program.suspender();
            let run = program.run_resumable_async();
            tokio::pin!(run);
            let (mut last, mut ended, mut leaving, mut asked) = (Out::default(), None, false, 0);
            loop {
                tokio::select! {
                    biased;
                    _ = cx.cancelled() => anyhow::bail!("stopped; the action may be incomplete"),
                    _ = cx.s.park.asked(), if !leaving && ended.is_none() => { leaving = true; let stop = stop.clone(); tokio::task::spawn_blocking(move || stop.suspend(None)); }
                    r = &mut run, if ended.is_none() => match r? {
                        RunOutcome::Done(o) => ended = Some(told(o)),
                        RunOutcome::Suspended(s) => { *cx.s.park.state.lock().unwrap() = Some(serde_json::from_slice(&to_bytes(&s.state))?); anyhow::bail!("paused for a restart") }
                    },
                    Some((name, args, back)) = rx.recv(), if !leaving || ended.is_some() => {
                        asked += 1;
                        anyhow::ensure!(asked <= CALLS, "the script made more than {CALLS} calls and was ended");
                        let r = call(Call { id: String::new(), name: name.clone(), args }).await;
                        let _ = back.send(match r {
                            Ok(o) if o.text == DENIED || name == SAY || name == FINISH => return Ok(o),
                            Ok(o) => { last = Out { target: o.target.or(last.target), ..o }; Ok(last.text.clone()) }
                            Err(e) => {
                                let e = e.to_string();
                                let takes = if e.starts_with("bad args") { self.all.iter().find(|s| s.name == name).map(signature) } else { None };
                                let e = takes.map_or(e.clone(), |t| format!("{e}. {t}"));
                                if ended.as_ref().is_some_and(|r| r.is_ok()) { ended = Some(Err(e.clone())) }
                                Err(e)
                            }
                        });
                    }
                    else => break,
                }
                if ended.is_some() && rx.is_empty() { break }
            }
            let ended = ended.unwrap_or_else(|| Err("the script did not end".into()));
            match ended {
                Ok(Some(text)) => Ok(Out { text: if text.len() > MOST { format!("{}\n(cut)", text.chars().take(MOST).collect::<String>()) } else { text }, ..last }),
                Ok(None) if last.text.is_empty() => Ok("the script ended and returned nothing".into()),
                Ok(None) => Ok(last),
                Err(e) => {
                    let did: Vec<String> = cx.log.lock().unwrap().acts[from..].iter().filter(|a| a.ok && !a.reads).map(|a| format!("{} {}", a.tool, a.args).chars().take(160).collect()).collect();
                    anyhow::bail!("{e}\nAlready done by this script, do not repeat it: {}{}", if did.is_empty() { "nothing".into() } else { did.join("; ") }, if last.text.is_empty() { String::new() } else { format!("\nThe last answer it got: {}", last.text.chars().take(MOST / 2).collect::<String>()) })
                }
            }
        }))
    }
}
