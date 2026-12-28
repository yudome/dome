use agentd::{Daemon, Parts, config::Session};
use dome_core::*;
use dome_memory::{Find, Store};
use futures::future::BoxFuture;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

struct Fake(Mutex<Vec<Turn>>, Mutex<Vec<String>>);
impl Model for Fake {
    fn turn<'a>(&'a self, _: &'a str, h: &'a [Msg], _: &'a [Spec], _: &'a (dyn Fn(&str) + Sync)) -> BoxFuture<'a, Result<Turn>> {
        self.1.lock().unwrap().push(format!("{h:?}"));
        let t = self.0.lock().unwrap().remove(0);
        Box::pin(async move { Ok(t) })
    }
}

struct Files { did: Mutex<Vec<Value>>, fail: Mutex<bool>, sure: bool }
impl DynTool for Files {
    fn spec(&self) -> Spec { Spec { name: "files".into(), desc: "f".into(), schema: json!({"type":"object"}) } }
    fn prepare(&self, args: Value, _: &Ctx) -> Result<(Tier, String, Run)> {
        let r = if *self.fail.lock().unwrap() { Err(anyhow::anyhow!("NotFound")) } else { self.did.lock().unwrap().push(args); Ok(Out { text: "move: 2 done".into(), verified: self.sure, ..Default::default() }) };
        Ok((Tier::Auto, "f".into(), Box::pin(async move { r })))
    }
}

struct World { d: Arc<Daemon>, model: Arc<Fake>, files: Arc<Files>, mem: Store, asked: Arc<Mutex<Vec<String>>>, yes: Arc<Mutex<bool>> }
fn world(mem: Store, turns: Vec<Turn>, sure: bool) -> World {
    static DIR: std::sync::LazyLock<tempfile::TempDir> = std::sync::LazyLock::new(|| { let d = tempfile::tempdir().unwrap(); unsafe { std::env::set_var("XDG_STATE_HOME", d.path()) } d });
    let _ = DIR.path();
    let model = Arc::new(Fake(Mutex::new(turns), Default::default()));
    let files = Arc::new(Files { did: Default::default(), fail: Mutex::new(false), sure });
    let d = Daemon::new(Session::default(), Parts { budget: Default::default(), model: model.clone(), tools: vec![files.clone()], mem: mem.clone(), screen: None, input: None, screens: vec![Rect { x: 0, y: 0, w: 9, h: 9 }] });
    let (asked, yes) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(true)));
    let (mut rx, a, y, c) = (d.s.events.subscribe(), asked.clone(), yes.clone(), d.confirm.clone());
    tokio::spawn(async move { while let Ok(e) = rx.recv().await { if let Event::Confirm { id, q, .. } = e { a.lock().unwrap().push(q); tokio::task::yield_now().await; tokio::time::sleep(std::time::Duration::from_millis(5)).await; c.answer(id, *y.lock().unwrap()) } } });
    World { d, model, files, mem, asked, yes }
}
impl World {
    async fn ask(&self, t: &str) -> String { self.d.ask(Ask { text: t.into(), from: Front::Shell, cwd: Some("/h".into()), local: false, answers: true }).await.unwrap() }
    fn calls(&self) -> usize { self.model.1.lock().unwrap().len() }
}
fn mv(to: &str) -> Turn { Turn { calls: vec![Call { id: "1".into(), name: "files".into(), args: json!({"do":"move","paths":["$DOWNLOAD/*.pdf"],"to":to}) }], ..Default::default() } }
fn say(t: &str) -> Turn { Turn { text: t.into(), ..Default::default() } }

#[tokio::test]
async fn saved_then_supervised_then_automatic_without_a_model() {
    let mem = Store::ram();
    let w = world(mem.clone(), vec![mv("$DOCUMENTS/papers"), say("Moved.")], true);
    w.ask("tidy the pdfs").await;
    assert_eq!((w.calls(), w.asked.lock().unwrap().len()), (2, 0));
    assert_eq!(w.ask("tidy the pdfs").await, "");
    assert_eq!((w.calls(), w.asked.lock().unwrap().len()), (2, 1), "the second time asks, without a model");
    assert!(w.asked.lock().unwrap()[0].contains("$DOCUMENTS/papers"));
    let w = world(mem.clone(), vec![], true);
    w.d.resume(None).await;
    w.ask("Please tidy the PDFs!").await;
    w.ask("do that again").await;
    assert_eq!((w.calls(), w.asked.lock().unwrap().len(), w.files.did.lock().unwrap().len()), (0, 0, 2), "after a restart it just runs");
    assert!(mem.list(Find { kinds: &["usage"], limit: 9, ..Default::default() }).await.unwrap().is_empty() || w.calls() == 0);
}

#[tokio::test]
async fn an_unproven_result_is_never_learned() {
    let w = world(Store::ram(), vec![mv("/a"), say("Moved.")], false);
    w.ask("tidy the pdfs").await;
    assert!(w.mem.list(Find { kinds: &["experience"], limit: 9, ..Default::default() }).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_failure_falls_back_to_the_model_and_a_correction_starts_over() {
    let w = world(Store::ram(), vec![mv("/a"), say("Moved."), say("The folder is gone."), mv("/b"), say("Moved to b.")], true);
    w.ask("tidy the pdfs").await;
    w.ask("tidy the pdfs").await;
    *w.files.fail.lock().unwrap() = true;
    assert_eq!(w.ask("tidy the pdfs").await, "The folder is gone.");
    assert!(w.model.1.lock().unwrap()[2].contains("What worked before failed"));
    *w.files.fail.lock().unwrap() = false;
    w.ask("tidy the pdfs").await;
    w.ask("no, into b").await;
    *w.yes.lock().unwrap() = false;
    w.model.0.lock().unwrap().push(say("What instead?"));
    assert_eq!(w.ask("tidy the pdfs").await, "What instead?", "after a correction it asks again and takes no for an answer");
}

#[tokio::test]
async fn an_interrupted_turn_comes_back_as_unfinished_and_nothing_runs() {
    let mem = Store::ram();
    let now = dome_memory::now_ms() as u64;
    mem.add(dome_memory::Record { kind: "message".into(), session: now, source: format!("turn:s{now}/4"), text: "tidy up".into(), body: json!({"from":"voice","end":""}), ..Default::default() }).await.unwrap();
    for (n, turn, tool, path, state, out) in [(0, 4, "execute", "/x", "running", ""), (0, 4, "files", "/a", "verified", ""), (1, 4, "files", "/b", "failed", "NotFound"), (2, 4, "files", "/c", "failed", "the outcome is unknown (StillRunning)"), (3, 4, "files", "/d", "running", ""), (0, 3, "files", "/e", "verified", "")] {
        mem.add(dome_memory::Record { kind: "action".into(), app: "lupa".into(), session: now, at: now as i64 + n, source: format!("act:s{now}/{turn}/{n}/{tool}"), title: format!("{tool} move"), text: json!({"do":"move","paths":[path],"to":"/z"}).to_string(),
            body: json!({"state": state, "out": out, "task": format!("s{now}/{turn}")}), ..Default::default() }).await.unwrap();
    }
    let w = world(mem.clone(), vec![say("ok")], true);
    w.d.resume(None).await;
    let Some(Event::Session { session, turns }) = w.d.subscribe().0.into_iter().next() else { panic!() };
    assert_eq!(turns[0].reply, "This stopped before it finished. Done: move /a to /z. Not sure, look before doing it again: move /c to /z; move /d to /z. Say continue to go on.");
    assert_eq!((session, turns.len(), turns[0].id, turns[0].end), (format!("s{now}"), 1, 4, Some(End::Failed)));
    assert!(w.files.did.lock().unwrap().is_empty() && w.calls() == 0);
    w.ask("continue").await;
    assert!(w.model.1.lock().unwrap()[0].contains("tidy up"));
    assert!(!w.model.1.lock().unwrap()[0].contains("Nothing was left unfinished"));
}

#[tokio::test]
async fn continue_after_finished_work_starts_nothing() {
    let w = world(Store::ram(), vec![say("ok"), say("Shall I go on?"), say("ok")], true);
    for t in ["continue", "tidy the desk", "continue"] { w.ask(t).await; }
    let told: Vec<usize> = w.model.1.lock().unwrap().iter().map(|p| p.matches("Nothing was left unfinished").count()).collect();
    assert_eq!((told[0], *told.last().unwrap()), (1, 1));
}

#[tokio::test]
async fn her_notes_are_told_apart_from_what_the_user_prefers() {
    let w = world(Store::ram(), vec![say("ok")], true);
    w.mem.note("lesson", "kitty paste", "", "ctrl+shift+v", false).await.unwrap();
    w.mem.note("preference", "kitty font", "", "big letters", false).await.unwrap();
    w.ask("paste in kitty with a font").await;
    let p = w.model.1.lock().unwrap()[0].clone();
    let at = |t: &str| p.find(t).unwrap_or_else(|| panic!("{t}: {p}"));
    assert!(at("did not write it") < at("What the user prefers") && at("What the user prefers") < at("big letters") && at("big letters") < at("Your own notes") && at("Your own notes") < at("lesson kitty paste"), "{p}");
}

#[tokio::test]
async fn private_turns_and_secrets_are_not_kept() {
    let w = world(Store::ram(), vec![say("ok")], true);
    let _ = w.d.ask(Ask { text: "my private matter".into(), from: Front::Shell, cwd: None, local: true, answers: true }).await;
    w.ask("the password is hunter2!").await;
    let all = format!("{:?}", w.mem.list(Find { limit: 99, ..Default::default() }).await.unwrap());
    assert!(!all.contains("private matter") && !all.contains("hunter2") && all.contains("[hidden]"), "{all}");
    w.ask("Remember that I like dark themes at night").await;
    assert_eq!(w.calls(), 1, "a stated preference needs no model");
    let w = world(w.mem.clone(), vec![say("ok")], true);
    w.ask("pick one of the themes").await;
    assert!(w.model.1.lock().unwrap()[0].contains("dark themes"));
}

struct Gate { ran: Arc<Mutex<usize>> }
impl DynTool for Gate {
    fn spec(&self) -> Spec { Spec { name: "files".into(), desc: "f".into(), schema: json!({"type":"object"}) } }
    fn prepare(&self, _: Value, _: &Ctx) -> Result<(Tier, String, Run)> {
        let ran = self.ran.clone();
        Ok((Tier::Confirm, "move the files".into(), Box::pin(async move { *ran.lock().unwrap() += 1; Ok(Out::sure("moved")) })))
    }
}
fn with(mem: Store, tools: Vec<Arc<dyn DynTool>>, turns: Vec<Turn>, yes: bool) -> (Arc<Daemon>, Arc<Fake>) {
    let model = Arc::new(Fake(Mutex::new(turns), Default::default()));
    let d = Daemon::new(Session::default(), Parts { budget: Default::default(), model: model.clone(), tools, mem, screen: None, input: None, screens: vec![Rect { x: 0, y: 0, w: 9, h: 9 }] });
    let (mut rx, c) = (d.s.events.subscribe(), d.confirm.clone());
    tokio::spawn(async move { while let Ok(e) = rx.recv().await { if let Event::Confirm { id, .. } = e { tokio::time::sleep(std::time::Duration::from_millis(5)).await; c.answer(id, yes) } } });
    (d, model)
}
async fn trusted() -> Store {
    let mem = Store::ram();
    let w = world(mem.clone(), vec![mv("/a"), say("Moved.")], true);
    w.ask("tidy the pdfs").await;
    w.ask("tidy the pdfs").await;
    mem
}
fn ask() -> Ask { Ask { text: "tidy the pdfs".into(), from: Front::Shell, cwd: Some("/h".into()), local: false, answers: true } }

#[tokio::test]
async fn trust_never_skips_a_permission_that_is_needed_now() {
    let ran = Arc::new(Mutex::new(0));
    let (d, model) = with(trusted().await, vec![Arc::new(Gate { ran: ran.clone() })], vec![], false);
    assert_eq!(d.ask(ask()).await.unwrap(), dome_agent::REFUSED);
    assert_eq!((*ran.lock().unwrap(), model.1.lock().unwrap().len()), (0, 0));
}

#[tokio::test]
async fn a_tool_that_is_gone_leaves_the_request_to_the_model() {
    let (d, model) = with(trusted().await, vec![], vec![say("I cannot move files now.")], true);
    assert_eq!(d.ask(ask()).await.unwrap(), "I cannot move files now.");
    assert_eq!(model.1.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn failing_twice_retires_the_steps_but_not_what_the_user_said() {
    let mem = trusted().await;
    let w = world(mem.clone(), vec![say("a"), say("b"), say("c")], true);
    w.ask("remember that I prefer dark themes").await;
    *w.files.fail.lock().unwrap() = true;
    w.ask("tidy the pdfs").await;
    w.ask("tidy the pdfs").await;
    *w.files.fail.lock().unwrap() = false;
    w.ask("tidy the pdfs").await;
    assert!(w.files.did.lock().unwrap().is_empty(), "retired steps do not run");
    assert_eq!(w.calls(), 3);
    let kept = mem.list(Find { kinds: &["preference"], limit: 9, ..Default::default() }).await.unwrap();
    assert!(kept.len() == 1 && !dome_memory::retired(&kept[0]));
}

#[tokio::test]
async fn the_same_request_in_spanish_asks_once_and_then_runs_without_a_model() {
    let mem = Store::ram();
    let first = "move all the pdfs from downloads to bills";
    let w = world(mem.clone(), vec![mv("$DOCUMENTS/bills"), say("Moved."), say("Which ones?"), say("Left alone.")], true);
    w.ask(first).await;
    w.ask(first).await;
    let asked = || w.asked.lock().unwrap().len();
    assert_eq!((w.calls(), asked()), (2, 1));
    assert_eq!(w.ask("mueve todos los pdf de descargas a bills excepto enero").await, "Which ones?");
    assert_eq!(w.ask("no muevas los pdf de descargas a bills").await, "Left alone.");
    assert_eq!((asked(), w.files.did.lock().unwrap().len()), (1, 2), "an exception or a no never replays");
    for _ in 0..2 { w.ask("Mueve todos los PDF de descargas a bills").await; }
    assert_eq!((w.calls(), asked(), w.files.did.lock().unwrap().len()), (4, 2, 4));
    assert_eq!(w.files.did.lock().unwrap()[3]["to"], "$DOCUMENTS/bills");
}

#[tokio::test]
async fn two_equally_good_habits_are_asked_about_and_neither_runs() {
    let mem = Store::ram();
    let steps = |to: &str| vec![dome_memory::learn::Step { tool: "files".into(), args: json!({"do":"move","paths":["$DOWNLOAD/*.pdf"],"to":to}) }];
    for t in 1..3 {
        mem.learn("move the pdfs from downloads to bills", &steps("/a"), "/h", t).await.unwrap();
        mem.learn("move the pdfs from the downloads folder to bills", &steps("/b"), "/h", t).await.unwrap();
    }
    let w = world(mem, vec![say("Which of what?")], true);
    let told = w.ask("mueve los pdf de descargas a bills").await;
    assert!(told.starts_with("Which one do you mean?") && told.contains("/a") && told.contains("/b"), "{told}");
    assert_eq!((w.calls(), w.files.did.lock().unwrap().len()), (0, 0));
    let second = if told.find("/a") < told.find("/b") { "/b" } else { "/a" };
    w.ask("the second").await;
    assert_eq!(w.calls(), 0, "a pick from her own list needs no model");
    assert_eq!(w.files.did.lock().unwrap().iter().map(|a| a["to"].as_str().unwrap().to_string()).collect::<Vec<_>>(), [second]);
    w.ask("the second").await;
    assert_eq!((w.calls(), w.files.did.lock().unwrap().len()), (1, 1), "an old list is not picked from");
    assert!(w.model.1.lock().unwrap()[0].contains("You asked nothing before this"));
}

#[tokio::test]
async fn a_bare_answer_is_tied_to_the_question_and_never_learned() {
    let w = world(Store::ram(), vec![say("There are a.pdf and b.pdf. Which one?"), mv("/a"), say("Moved.")], true);
    w.ask("move the pdf to a").await;
    w.ask("the first").await;
    assert!(w.model.1.lock().unwrap()[1].contains("This answers your last question"));
    assert!(w.mem.list(Find { kinds: &["experience"], limit: 9, ..Default::default() }).await.unwrap().is_empty());
}
