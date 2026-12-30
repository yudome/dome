use agentd::{Daemon, Parts, config::{Budget, Session}};
use dome_core::*;
use dome_llm::Models;
use futures::future::BoxFuture;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::{Arc, Mutex}, time::Duration};

struct Fake { name: &'static str, local: bool, hang: bool, seen: Mutex<Vec<String>> }
impl Model for Fake {
    fn id(&self) -> String { self.name.into() }
    fn local(&self) -> bool { self.local }
    fn turn<'a>(&'a self, _: &'a str, h: &'a [Msg], _: &'a [Spec], on: &'a (dyn Fn(&str) + Sync)) -> BoxFuture<'a, Result<Turn>> {
        self.seen.lock().unwrap().push(format!("{h:?}"));
        Box::pin(async move {
            on("par");
            if self.hang { tokio::time::sleep(Duration::from_secs(60)).await }
            Ok(Turn { text: format!("from {}", self.name), usage: Usage { calls: 1, input: 60, output: 40, ..Default::default() }, ..Default::default() })
        })
    }
}
fn fake(name: &'static str, local: bool, hang: bool) -> Arc<Fake> { Arc::new(Fake { name, local, hang, seen: Default::default() }) }

struct Tool(&'static str, Mutex<Vec<Value>>, Option<&'static str>);
impl DynTool for Tool {
    fn spec(&self) -> Spec { Spec { name: self.0.into(), desc: "t".into(), schema: json!({"type":"object"}) } }
    fn prepare(&self, args: Value, _: &Ctx) -> Result<(Tier, String, Run)> {
        self.1.lock().unwrap().push(args);
        let r = match self.2 { Some(e) => Err(anyhow::anyhow!(e)), None => Ok(Out::from("Firefox opened window 0x1")) };
        Ok((Tier::Auto, "t".into(), Box::pin(async move { r })))
    }
}

fn daemon(name: &str, model: Arc<dyn Model>, tools: Vec<Arc<dyn DynTool>>, budget: Budget) -> (Arc<Daemon>, tempfile::TempDir) {
    let d = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    static STATE: std::sync::LazyLock<tempfile::TempDir> = std::sync::LazyLock::new(|| {
        let d = tempfile::tempdir().unwrap();
        unsafe { std::env::set_var("XDG_STATE_HOME", d.path()); }
        d
    });
    let _ = STATE.path();
    let mem = dome_memory::Store::ram();
    (Daemon::new(Session::default(), Parts { budget, model, tools, mem, screen: None, input: None, screens: vec![Rect { x: 0, y: 0, w: 100, h: 100 }] }), d)
}
fn ask(t: &str, local: bool) -> Ask { Ask { text: t.into(), from: Front::Shell, cwd: None, local, answers: true } }
fn models(far: Arc<Fake>, near: Arc<Fake>) -> Arc<Models> { Arc::new(Models::of(BTreeMap::from([("default".into(), far as Arc<dyn Model>), ("home".into(), near as Arc<dyn Model>)]), false).unwrap()) }

#[tokio::test]
async fn private_turns_and_what_they_said_stay_local() {
    let (far, near) = (fake("far", false, false), fake("near", true, false));
    let (d, _t) = daemon("private", models(far.clone(), near.clone()), vec![], Budget::default());
    assert_eq!(d.ask(ask("hello", false)).await.unwrap(), "from far");
    assert_eq!(d.ask(ask("my secret plan", true)).await.unwrap(), "from near");
    assert!(near.seen.lock().unwrap()[0].contains("hello"), "the local model still knows the conversation");
    d.ask(ask("and now", false)).await.unwrap();
    let sent = far.seen.lock().unwrap().join(" ");
    assert!(!sent.contains("secret") && sent.contains("and now"), "{sent}");
    d.agent.model.choose("home").unwrap();
    assert_eq!(d.ask(ask("switched", false)).await.unwrap(), "from near");
    assert!(near.seen.lock().unwrap()[1].contains("from far"), "a switch keeps the conversation");
}

#[tokio::test]
async fn a_private_turn_without_a_local_model_fails_and_sends_nothing() {
    let far = fake("far", false, false);
    let m = Arc::new(Models::of(BTreeMap::from([("default".into(), far.clone() as Arc<dyn Model>)]), false).unwrap());
    let (d, _t) = daemon("nolocal", m, vec![], Budget::default());
    assert!(d.ask(ask("secret", true)).await.unwrap_err().to_string().contains("stay on this computer"));
    assert!(far.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_plain_command_runs_without_a_model_and_an_unknown_app_goes_to_it() {
    let far = fake("far", false, false);
    let open = Arc::new(Tool("open", Mutex::new(vec![]), None));
    let (d, _t) = daemon("direct", far.clone(), vec![open.clone()], Budget::default());
    let mut rx = d.s.events.subscribe();
    assert_eq!(d.ask(ask("open firefox", false)).await.unwrap(), "Firefox opened window 0x1");
    assert_eq!(*open.1.lock().unwrap(), [json!({"app":"firefox","exact":true})]);
    assert!(far.seen.lock().unwrap().is_empty());
    while let Ok(e) = rx.try_recv() { assert!(!matches!(e, Event::Usage { .. }), "no usage without a model") }
    d.ask(ask("thanks", false)).await.unwrap();
    assert!(far.seen.lock().unwrap()[0].contains("opened window"), "the model knows what was done");
    let (d, _t) = daemon("unknown", far, vec![Arc::new(Tool("open", Default::default(), Some("NoApp")))], Budget::default());
    assert_eq!(d.ask(ask("open the pod bay", false)).await.unwrap(), "from far");
}

#[tokio::test]
async fn stop_ends_a_streaming_answer_at_once() {
    let (d, _t) = daemon("stop", fake("far", false, true), vec![], Budget::default());
    let mut rx = d.s.events.subscribe();
    let run = { let d = d.clone(); tokio::spawn(async move { d.ask(ask("hi there", false)).await }) };
    while !matches!(rx.recv().await.unwrap(), Event::Reply { .. }) {}
    let t = std::time::Instant::now();
    d.stop();
    run.await.unwrap().unwrap();
    assert!(t.elapsed() < Duration::from_millis(300));
    loop { if let Event::End { end, .. } = rx.recv().await.unwrap() { assert_eq!(end, End::Cancelled); break } }
}

#[tokio::test]
async fn the_day_budget_stops_remote_models_only() {
    let (far, near) = (fake("far", false, false), fake("near", true, false));
    let (d, _t) = daemon("budget", models(far.clone(), near), vec![], Budget { request_tokens: 0, day_tokens: 1 });
    d.ask(ask("one", true)).await.unwrap();
    assert!(d.ask(ask("two", false)).await.unwrap().contains("budget"));
    assert!(far.seen.lock().unwrap().is_empty());
    assert_eq!(d.ask(ask("three", true)).await.unwrap(), "from near");
}

#[test]
fn the_example_config_still_loads() {
    let c: agentd::config::Config = toml::from_str(include_str!("../../../config/agent.toml")).unwrap();
    assert!(c.session.shell && !c.session.only_local);
    Models::new(c.model, c.models, false).unwrap();
}

#[tokio::test]
async fn stop_ends_thinking_and_tools_at_once() {
    struct Slow;
    impl DynTool for Slow {
        fn spec(&self) -> Spec { Spec { name: "slow".into(), desc: "t".into(), schema: json!({"type":"object"}) } }
        fn prepare(&self, _: Value, _: &Ctx) -> Result<(Tier, String, Run)> {
            Ok((Tier::Auto, "t".into(), Box::pin(async { tokio::time::sleep(Duration::from_secs(60)).await; Ok(Out::from("late")) })))
        }
    }
    struct Caller;
    impl Model for Caller {
        fn turn<'a>(&'a self, _: &'a str, _: &'a [Msg], _: &'a [Spec], _: &'a (dyn Fn(&str) + Sync)) -> BoxFuture<'a, Result<Turn>> {
            Box::pin(async { Ok(Turn { calls: vec![Call { id: "1".into(), name: "slow".into(), args: json!({}) }], ..Default::default() }) })
        }
    }
    for (name, model, tools) in [("think", fake("far", false, true) as Arc<dyn Model>, vec![]), ("tool", Arc::new(Caller) as _, vec![Arc::new(Slow) as Arc<dyn DynTool>])] {
        let (d, _t) = daemon(name, model, tools, Budget::default());
        let going = { let d = d.clone(); tokio::spawn(async move { d.ask(ask("go", false)).await }) };
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!going.is_finished());
        let at = std::time::Instant::now();
        d.stop();
        let _ = tokio::time::timeout(Duration::from_secs(5), going).await.expect("stopped").unwrap();
        println!("{name}: stopped in {:?}", at.elapsed());
        assert!(at.elapsed() < Duration::from_millis(250), "{name}");
    }
}

#[tokio::test]
async fn a_spoken_correction_while_busy_reaches_the_next_step_without_restarting() {
    struct AskLater { calls: std::sync::atomic::AtomicUsize, gate: tokio::sync::Notify, seen: Mutex<Vec<String>> }
    impl Model for AskLater {
        fn turn<'a>(&'a self, _: &'a str, h: &'a [Msg], _: &'a [Spec], _: &'a (dyn Fn(&str) + Sync)) -> BoxFuture<'a, Result<Turn>> {
            self.seen.lock().unwrap().push(format!("{h:?}"));
            Box::pin(async move {
                let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n == 0 {
                    self.gate.notified().await;
                    return Ok(Turn::default())
                }
                let heard = h.iter().rev().find_map(|m| match m { Msg::User(t) if t.contains("no, the blue one") => Some(()), _ => None }).is_some();
                Ok(Turn { text: if heard { "changed to blue".into() } else { "stayed".into() }, ..Default::default() })
            })
        }
    }
    let model = Arc::new(AskLater { calls: Default::default(), gate: Default::default(), seen: Default::default() });
    let (d, _t) = daemon("steer", model.clone(), vec![], Budget::default());
    let first = { let d = d.clone(); tokio::spawn(async move { d.ask(Ask { text: "paint the blue one".into(), from: Front::Voice, cwd: None, local: false, answers: true }).await }) };
    for _ in 0..200 { if model.calls.load(std::sync::atomic::Ordering::SeqCst) == 1 { break } tokio::time::sleep(Duration::from_millis(10)).await; }
    assert_eq!(model.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let steer = tokio::time::timeout(Duration::from_secs(1), d.ask(Ask { text: "no, the blue one".into(), from: Front::Voice, cwd: None, local: false, answers: true })).await.expect("the correction is taken at once");
    assert_eq!(steer.unwrap(), "");
    model.gate.notify_one();
    assert_eq!(first.await.unwrap().unwrap(), "changed to blue");
    assert!(model.seen.lock().unwrap().len() >= 2 && model.seen.lock().unwrap()[1].contains("no, the blue one"));
}
