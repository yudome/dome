mod chat;
mod face;
mod link;
mod look;
mod view;

use chat::{Chat, Mood};
use face::Face;
use link::{First, Line, News, Pc};
use rune::{App, AppSpec, Key, KeyEvent, TextEdit, Titlebar, Tx, Waker};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::mpsc::{Receiver, Sender, channel}};

const CHEER: f64 = 2.6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab { Model, Jobs, Computer }

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Job { pub id: u64, pub title: String, pub note: String }

#[derive(Clone, Debug, PartialEq)]
pub enum Step { Address, Code(String), Joining(String), Ready }

pub struct Lupa {
    pub chat: Chat, pub face: Face, pub text: TextEdit, pub step: Step, pub pc: Option<Pc>, pub seeking: bool, pub jobs: Vec<Job>, pub sheet: Option<Tab>, pub sure: Option<u64>, pub why: String,
    line: Option<Line>, news: Receiver<News>, tell: Sender<News>, wake: Option<Waker>, calls: u64, cheered: Option<f64>, live: bool, icon: Option<bool>, file: PathBuf,
}

impl Default for Lupa {
    fn default() -> Self {
        let (tell, news) = channel();
        Lupa {
            chat: Chat::default(), face: Face::default(), text: TextEdit::new(""), step: Step::Address, pc: None, seeking: false, jobs: vec![], sheet: None, sure: None, why: String::new(),
            line: None, news, tell, wake: None, calls: 0, cheered: None, live: true, icon: None, file: link::file(),
        }
    }
}

fn computer() -> String { std::process::Command::new("uname").arg("-n").output().ok().and_then(|o| String::from_utf8(o.stdout).ok()).map(|s| s.trim().trim_end_matches(".local").to_string()).filter(|s| !s.is_empty()).unwrap_or("Computer".into()) }

impl Lupa {
    fn begin(&mut self, first: First) {
        if let Some(wake) = &self.wake { self.line = Some(link::start(first, self.tell.clone(), wake.clone())) }
    }

    fn say(&self, v: Value) { if let Some(l) = &self.line { let _ = l.send(Some(v)); } }

    fn call(&mut self, name: &str, args: Value) {
        self.calls += 1;
        self.say(json!({"call": {"n": self.calls, "name": name, "args": args}}));
    }

    pub fn list_jobs(&mut self) { self.call("shelf", json!({"tab": "jobs"})) }

    pub fn drop_job(&mut self, id: u64) {
        if self.sure.replace(id) != Some(id) { return }
        self.sure = None;
        self.call("jobDrop", json!({"id": id}));
        self.list_jobs();
    }

    fn go(&mut self) { if let Some(text) = self.chat.next() { self.say(json!({"ask": {"text": text, "from": "shell"}})) } }

    pub fn send(&mut self) {
        let text = self.text.text.trim().to_string();
        if text.is_empty() { return }
        match &self.step {
            Step::Address => match link::place(&text) { Ok(_) => { self.step = Step::Code(text); self.why.clear() } Err(e) => { self.why = e.to_string(); return } },
            Step::Code(address) => { let address = address.clone(); self.why.clear(); self.step = Step::Joining(address.clone()); self.begin(First::Pair { address, code: text, name: computer() }) }
            Step::Joining(_) => return,
            Step::Ready if self.chat.lost => return,
            Step::Ready if self.chat.question.as_ref().is_some_and(|q| q.fill) => self.answer(Some(text)),
            Step::Ready => { self.sheet = None; self.chat.queue.push_back(text); self.go() }
        }
        self.text = TextEdit::new("");
    }

    pub fn answer(&mut self, said: Option<String>) { if let Some(v) = self.chat.answer(said) { self.say(v) } }

    pub fn stop(&mut self) { self.chat.stop(); self.say(json!({"stop": true})) }

    pub fn renew(&mut self) { self.chat.clear(); self.sheet = None; self.say(json!({"new": true})) }

    pub fn choose(&mut self, model: &str) { self.sheet = None; self.say(json!({"model": model})) }

    pub fn retry(&mut self) { self.seeking = true; if let Some(l) = &self.line { let _ = l.send(None); } }

    pub fn toggle(&mut self, tab: Tab) { self.sure = None; self.sheet = if self.sheet == Some(tab) { None } else { Some(tab) } }

    pub fn leave(&mut self) {
        self.line = None;
        let _ = std::fs::remove_file(&self.file);
        *self = Lupa { wake: self.wake.take(), file: std::mem::take(&mut self.file), ..Default::default() };
    }

    fn hear(&mut self, n: News) {
        match n {
            News::Up(pc) => {
                if let Err(e) = link::save(&self.file, &pc) { self.chat.error = format!("This computer will have to be paired again next time: {e}") }
                (self.pc, self.step, self.seeking) = (Some(pc), Step::Ready, false);
                self.why.clear();
                self.list_jobs();
            }
            News::Heard(v) => {
                if let Some(e) = v.get("agent") {
                    let Ok(e) = serde_json::from_value::<dome_core::Event>(e.clone()) else { return };
                    let ended = matches!(e, dome_core::Event::End { .. });
                    self.chat.apply(e);
                    if ended { self.list_jobs() }
                    self.go();
                } else if let Some(rows) = v["answer"]["ok"].get("rows") {
                    self.jobs = serde_json::from_value(rows.clone()).unwrap_or_default();
                    if self.jobs.is_empty() && self.sheet == Some(Tab::Jobs) { self.sheet = None }
                } else if let Some(e) = v["answer"]["error"].as_str() { self.chat.error = e.into() }
            }
            News::Down => { self.seeking = false; if let Some(text) = self.chat.drop_line() && self.text.text.is_empty() { self.text = TextEdit::new(text) } }
            News::Unpaired(why) => {
                if self.step == Step::Ready { self.leave(); self.why = "This computer was removed. Pair it again to go on.".into(); return }
                if let Step::Joining(address) = &self.step {
                    self.why = match why.as_str() { "wrong code" => "That code is not right.".into(), "no code is open" => "That code is no longer valid. Make a new one.".into(), _ => format!("Can't reach your PC: {why}") };
                    self.step = Step::Code(address.clone());
                }
            }
        }
    }

    fn poll(&mut self, time: f64, _: &mut Tx) -> bool {
        let mut changed = false;
        if self.live { while let Ok(n) = self.news.try_recv() { self.hear(n); changed = true } }
        if !self.chat.cheer { self.cheered = None }
        else if time - *self.cheered.get_or_insert(time) > CHEER && self.live { (self.chat.cheer, self.cheered) = (false, None); changed = true }
        let mood = self.mood();
        self.face.tick(time, mood, false);
        changed
    }

    pub fn mood(&self) -> Mood { if self.seeking || matches!(self.step, Step::Joining(_)) { Mood::Thinking } else { self.chat.mood() } }
}

fn keys(s: &mut Lupa, k: &KeyEvent, _: &mut Tx) -> bool {
    if k.key != Key::Escape { return false }
    if s.sheet.take().is_some() { return true }
    if s.chat.question.is_some() { s.answer(None); return true }
    false
}

mod demo {
    use super::*;

    fn hear(s: &mut Lupa, v: Value) { s.chat.apply(serde_json::from_value(v).unwrap()) }

    pub fn home(s: &mut Lupa) {
        s.live = false;
        s.step = Step::Ready;
        s.pc = Some(Pc { address: String::new(), key: String::new(), name: "Home PC".into() });
        hear(s, json!({"ev": "models", "now": "DeepSeek", "local": false, "loaded": false, "list": ["DeepSeek", "GPT-6 Luna", "Qwen 4B"], "plan": "in"}));
        hear(s, json!({"ev": "session", "session": "s1", "turns": []}));
        s.face.settle(Mood::Idle);
    }

    pub fn talk(s: &mut Lupa) {
        home(s);
        let turn = |id: u64, text: &str, reply: &str| json!({"id": id, "from": "shell", "text": text, "reply": reply, "end": "completed"});
        hear(s, json!({"ev": "session", "session": "s1", "turns": [
            turn(1, "What's the biggest folder in my Downloads?", "installers, 3.2 GB. It has 14 files, most of them from spring."),
            turn(2, "Rename the scans to their dates", ""), turn(3, "When was my last backup?", "Sunday at 21:10, to the external disk.")]}));
    }

    fn ask(s: &mut Lupa, text: &str) { talk(s); hear(s, json!({"ev": "ask", "id": 4, "from": "shell", "text": text})) }

    pub fn work(s: &mut Lupa) {
        ask(s, "Sort my screenshots by month");
        hear(s, json!({"ev": "state", "s": "acting"}));
        hear(s, json!({"ev": "status", "text": "Moving 214 screenshots"}));
        s.face.settle(Mood::Working);
    }

    pub fn question(s: &mut Lupa) {
        ask(s, "Clear old installers");
        s.jobs = vec![Job { id: 1, title: "Sort my Downloads".into(), note: "Every weekday at 9:00".into() }, Job { id: 2, title: "Back up my notes".into(), note: "Every Sunday at 21:00".into() }];
        hear(s, json!({"ev": "confirm", "id": 1, "from": "shell", "q": "Delete 14 files for good? They take 3.2 GB."}));
        s.face.settle(Mood::Blocked);
    }

    pub fn jobs(s: &mut Lupa) { question(s); s.sheet = Some(Tab::Jobs) }
    pub fn models(s: &mut Lupa) { home(s); s.sheet = Some(Tab::Model) }
    pub fn well(s: &mut Lupa) { ask(s, "Sort my screenshots by month"); hear(s, json!({"ev": "end", "id": 4, "end": "completed", "text": ""})); s.face.settle(Mood::Done) }
    pub fn lost(s: &mut Lupa) { talk(s); s.chat.drop_line(); s.face.settle(Mood::Error) }
    pub fn code(s: &mut Lupa) { s.live = false; s.step = Step::Code("pc.example.com".into()) }
    pub fn icon(s: &mut Lupa) { s.live = false; s.icon = Some(false) }
    pub fn plate(s: &mut Lupa) { s.live = false; s.icon = Some(true) }
}

fn main() {
    let spec = AppSpec::<Lupa> {
        min_size: Some((420.0, 480.0)),
        fonts: &[],
        families: (view::FONT, "ui-monospace"),
        scenes: &[("new", demo::home), ("chat", demo::talk), ("working", demo::work), ("question", demo::question), ("jobs", demo::jobs), ("models", demo::models), ("well", demo::well), ("lost", demo::lost), ("address", |s| s.live = false), ("code", demo::code), ("icon", demo::icon), ("icon-mac", demo::plate)],
        setup: Some(|s, wake| s.wake = Some(wake)),
        poll: Some(Lupa::poll),
        ..AppSpec::new("Lupa", (960.0, 720.0), Lupa::default, view::view)
    };
    let app = App::new(spec).app_id("lupa").titlebar(Titlebar::new(44.0)).on_key_capture(keys).prewarm_shaders([face::spec()]).transparent(std::env::args().any(|a| a.starts_with("icon")));
    let handle = app.handle();
    app.on_ready(move |_| handle.update(|s: &mut Lupa, _| if let Some(pc) = link::load(&s.file) && s.live && s.line.is_none() {
        (s.step, s.seeking, s.pc) = (Step::Ready, true, Some(pc.clone()));
        s.begin(First::Known(pc));
    })).run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};
    use std::{sync::Arc, time::{Duration, Instant}};

    fn until(rt: &mut Runtime<Lupa>, what: &str, ok: impl Fn(&Lupa) -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !ok(&rt.state) {
            assert!(Instant::now() < end, "never: {what}");
            while let Ok(n) = rt.state.news.try_recv() { rt.state.hear(n) }
            std::thread::sleep(Duration::from_millis(5));
        }
        rt.invalidate();
        for _ in 0..90 { rt.frame(1.0 / 60.0); }
    }

    fn tap(rt: &mut Runtime<Lupa>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..90 { rt.frame(1.0 / 60.0); }
    }

    fn write(rt: &mut Runtime<Lupa>, text: &str) { rt.state.text = TextEdit::new(text); rt.invalidate(); rt.frame(1.0 / 60.0); tap(rt, "send") }

    #[test]
    fn pairs_asks_and_answers_with_the_real_server() {
        let dir = tempfile::tempdir().unwrap();
        let (_rt, port, keys) = link::tests::server(dir.path());
        let state = Lupa { wake: Some(Arc::new(|| {})), file: dir.path().join("pc.json"), ..Default::default() };
        let mut rt = Runtime::new(state, view::view, (960.0, 720.0), Env { system_dark: true, scale: 1.0 });
        rt.frame(0.0);
        write(&mut rt, "not an address");
        assert!(rt.state.step == Step::Address && !rt.state.why.is_empty());
        write(&mut rt, &format!("127.0.0.1:{port}"));
        write(&mut rt, "wrong");
        until(&mut rt, "a wrong code is told", |s| !s.why.is_empty() && matches!(s.step, Step::Code(_)));
        write(&mut rt, &keys.code().unwrap());
        until(&mut rt, "paired", |s| s.step == Step::Ready && !s.chat.lost);
        assert!(rt.state.file.exists());
        write(&mut rt, "delete it");
        until(&mut rt, "the question", |s| s.chat.question.is_some());
        tap(&mut rt, "no");
        until(&mut rt, "the end", |s| s.chat.question.is_none() && !s.chat.busy());
        assert_eq!(rt.state.chat.answered.len(), 1);
        tap(&mut rt, "Computer");
        tap(&mut rt, "leave");
        assert!(rt.state.step == Step::Address && !rt.state.file.exists());
    }
}
