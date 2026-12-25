mod chat;
mod link;
mod look;
mod mic;
mod view;

use chat::Chat;
use kit::{Face, FaceMotion, Mood};
use link::{First, Line, News, Pc};
use dome_core::front::{COMMANDS, Usage};
use rune::{App, AppSpec, Key, KeyEvent, SecretInput, TextEdit, Titlebar, Tx, Waker};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::mpsc::{Receiver, Sender, channel}};

const CHEER: f64 = 2.6;
const WARM: f64 = 240.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab { Model, Logins, Chats, Jobs, Computer, Commands, Memory, History, Usage }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Row { pub id: u64, pub title: String, pub text: String, pub note: String, pub pinned: bool, pub editable: bool }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Hearing { #[default] Off, On, Reading }

#[derive(Default)]
pub struct Shelf { pub rows: Vec<Row>, pub ready: bool, pub said: String, pub edit: Option<u64>, pub usage: Usage, pub days: u32, pub query: String, want: u64 }

#[derive(Clone, Debug, PartialEq)]
pub enum Step { Address, Code(String), Joining(String), Ready }

pub struct Lupa {
    pub chat: Chat, pub face: FaceMotion, pub text: TextEdit, pub step: Step, pub pc: Option<Pc>, pub seeking: bool, pub jobs: Vec<Row>, pub shelf: Shelf, pub hearing: Hearing, mic: Option<mic::Mic>, pub sliding: Option<bool>, pub adding: Option<(String, String)>, pub secret: SecretInput, draft: Option<String>, focus: Option<&'static str>, warmed: Option<f64>, pub pick: usize, pub sheet: Option<Tab>, pub sure: Option<u64>, pub sure_key: Option<String>, pub why: String,
    line: Option<Line>, news: Receiver<News>, tell: Sender<News>, wake: Option<Waker>, calls: u64, jobs_want: u64, act: Option<u64>, back: Option<usize>, open: Option<&'static str>, quit: bool, awake: bool, cheered: Option<f64>, live: bool, icon: Option<bool>, file: PathBuf,
}

impl Default for Lupa {
    fn default() -> Self {
        let (tell, news) = channel();
        Lupa {
            chat: Chat::default(), face: FaceMotion::default(), text: TextEdit::new(""), step: Step::Address, pc: None, seeking: false, jobs: vec![], shelf: Shelf::default(), hearing: Hearing::Off, mic: None, sliding: None, adding: None, secret: SecretInput::empty(), draft: None, focus: None, warmed: None, pick: 0, sheet: None, sure: None, sure_key: None, why: String::new(),
            line: None, news, tell, wake: None, calls: 0, jobs_want: 0, act: None, back: None, open: None, quit: false, awake: true, cheered: None, live: true, icon: None, file: link::file(),
        }
    }
}

fn searches(t: Tab) -> bool { matches!(t, Tab::Memory | Tab::History | Tab::Model | Tab::Logins | Tab::Chats) }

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

    fn wake_up(&mut self) {
        if let Some(pc) = link::load(&self.file) {
            (self.step, self.seeking, self.pc) = (Step::Ready, true, Some(pc.clone()));
            self.begin(First::Known(pc));
        } else if let Some(code) = link::here() {
            self.step = Step::Joining(link::HERE.into());
            self.begin(First::Pair { address: link::HERE.into(), code, name: "This PC".into() });
        }
    }

    pub fn list_jobs(&mut self) { self.call("shelf", json!({"tab": "jobs"})); self.jobs_want = self.calls }

    pub fn act(&mut self, name: &str, args: Value) { self.sure = None; self.call(name, args); self.act = Some(self.calls) }

    pub fn surely(&mut self, id: u64, name: &str) { if self.sure.replace(id) == Some(id) { self.act(name, json!({"id": id})) } }

    pub fn talk(&mut self) {
        match self.hearing {
            Hearing::Off => {
                let Some(line) = self.line.clone().filter(|_| self.step == Step::Ready && !self.chat.lost) else { return };
                self.close();
                self.chat.error.clear();
                self.say(json!({"mic": "start"}));
                match mic::open(line) {
                    Ok(m) => (self.mic, self.hearing) = (Some(m), Hearing::On),
                    Err(why) => { self.chat.error = why; self.say(json!({"mic": "cancel"})) }
                }
            }
            Hearing::On => { self.mic = None; self.hearing = Hearing::Reading; self.say(json!({"mic": "stop"})) }
            Hearing::Reading => {}
        }
    }

    pub fn hush(&mut self) { self.quiet(); self.text = TextEdit::new(""); self.say(json!({"mic": "cancel"})) }

    fn quiet(&mut self) { (self.mic, self.hearing) = (None, Hearing::Off) }

    fn heard(&mut self, m: &Value) {
        if self.hearing == Hearing::Off { return }
        let text = m["text"].as_str().unwrap_or("").trim();
        match m["state"].as_str() {
            Some("on") => self.text = TextEdit::new(text),
            Some("done") => { self.quiet(); self.text = TextEdit::new(text); if !text.starts_with('/') { self.send() } }
            Some("failed") => { self.quiet(); self.chat.error = text.into() }
            _ => self.quiet(),
        }
    }

    pub fn browsing(&self) -> bool { self.sheet.is_some_and(searches) }

    fn look(&mut self) {
        self.shelf.query = self.text.text.trim().to_string();
        match self.sheet {
            Some(Tab::Memory) => self.call("shelf", json!({"tab": "memory", "query": self.shelf.query})),
            Some(Tab::History) => self.call("shelf", json!({"tab": "history", "query": self.shelf.query})),
            Some(Tab::Model | Tab::Logins | Tab::Chats) => { self.pick = 0; return }
            Some(Tab::Usage) => self.call("usage", json!({"days": self.shelf.days})),
            _ => return,
        }
        self.shelf.want = self.calls;
    }

    fn search(&mut self) -> bool {
        let new = self.browsing() && self.shelf.edit.is_none() && self.text.text.trim() != self.shelf.query;
        if new { self.look() }
        new
    }

    fn browse(&mut self, tab: Tab, query: &str) {
        self.close();
        if searches(tab) { self.draft = Some(std::mem::replace(&mut self.text, TextEdit::new(query)).text.to_string()).filter(|d| !d.starts_with('/')) }
        (self.sheet, self.focus) = (Some(tab), Some("text"));
        self.shelf = Shelf { days: 7, ..Default::default() };
        match tab { Tab::Logins => self.say(json!({"logins": true})), Tab::Chats => { self.chat.chats = None; self.say(json!({"chats": true})) } _ => {} }
        self.look();
    }

    pub fn period(&mut self, days: u32) { self.shelf.days = days; self.look() }

    pub fn correct(&mut self, r: &Row) { self.shelf.edit = Some(r.id); self.text = TextEdit::new(r.text.clone()) }

    pub fn again(&mut self, text: &str) { self.close(); self.text = TextEdit::new(text) }

    pub fn close(&mut self) {
        if self.browsing() { self.text = TextEdit::new(self.draft.take().unwrap_or_default()) }
        (self.sheet, self.sure, self.sure_key, self.adding, self.pick) = (None, None, None, None, 0);
        self.secret.clear();
        self.focus = Some("text");
        self.shelf = Shelf::default();
    }

    pub fn matches(&self) -> Vec<(&'static str, &'static str)> {
        if self.step != Step::Ready || self.browsing() || self.chat.question.as_ref().is_some_and(|q| q.fill) { return vec![] }
        let Some(word) = self.text.text.strip_prefix('/').filter(|w| !w.contains(char::is_whitespace)) else { return vec![] };
        COMMANDS.into_iter().filter(|c| c.0 != "pair" && c.0.starts_with(word)).collect()
    }

    pub fn local(&self) -> bool { self.sliding.unwrap_or(self.chat.model.local) }

    pub fn slide(&mut self, local: bool) {
        if self.chat.plan == Some(dome_core::Plan::Off) || local == self.local() { return }
        self.sliding = Some(local);
        self.say(json!({"model": if local { "local" } else { "cloud" }}))
    }

    pub fn found_models(&self) -> Vec<&dome_core::Offer> {
        let q = self.shelf.query.to_lowercase();
        let mut found: Vec<_> = self.chat.models.iter().filter(|o| o.local == self.local() && format!("{} {} {}", o.name, o.from, o.id).to_lowercase().contains(&q)).collect();
        let mut order: Vec<&str> = vec![];
        for o in &found { if !order.contains(&o.from.as_str()) { order.push(&o.from) } }
        found.sort_by_key(|o| order.iter().position(|f| *f == o.from));
        found
    }

    pub fn found_chats(&self) -> Vec<&dome_core::Talk> {
        let q = self.shelf.query.to_lowercase();
        self.chat.chats.iter().flatten().filter(|t| t.title.to_lowercase().contains(&q)).collect()
    }

    pub fn resume(&mut self, session: &str) {
        self.close();
        self.chat.clear();
        self.say(json!({"resume": session}))
    }

    pub fn add(&mut self, id: &str, name: &str) { (self.adding, self.focus) = (Some((id.into(), name.into())), Some("secret")) }

    pub fn save_key(&mut self) {
        let Some((id, _)) = self.adding.clone().filter(|_| !self.secret.is_empty()) else { return };
        let order = self.secret.expose_secret(|key| json!({"key": {"id": id, "key": key.trim()}}));
        self.say(order);
        self.secret.clear();
        (self.adding, self.focus) = (None, Some("text"));
    }

    pub fn drop_key(&mut self, id: &str) { self.say(json!({"key": {"id": id, "key": null}})) }

    pub fn paste(&mut self) { if let Some(at) = self.pasted() { self.why.clear(); self.step = Step::Joining(at.0.clone()); self.begin(First::Pair { address: at.0, code: at.1, name: computer() }) } }

    fn pasted(&self) -> Option<(String, String)> { link::pasted(&self.text.text) }

    pub fn shown(&self) -> Option<Tab> { if self.matches().is_empty() { self.sheet } else { Some(Tab::Commands) } }

    pub fn command(&mut self, text: &str) -> bool {
        let Some(line) = text.strip_prefix('/') else { return false };
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let Some((name, _)) = COMMANDS.into_iter().find(|c| c.0 == word && c.0 != "pair") else { return false };
        let rest = rest.trim();
        self.close();
        (self.text, self.pick) = (TextEdit::new(""), 0);
        self.chat.error.clear();
        match name {
            "help" => self.text = TextEdit::new("/"),
            "new" => self.renew(),
            "memory" => self.browse(Tab::Memory, rest),
            "history" => self.browse(Tab::History, rest),
            "usage" => self.browse(Tab::Usage, ""),
            "jobs" => { self.shelf.query = rest.to_lowercase(); self.list_jobs(); self.sheet = Some(Tab::Jobs) }
            "model" if !rest.is_empty() => self.choose(rest),
            "model" => self.browse(Tab::Model, ""),
            "resume" => self.browse(Tab::Chats, rest),
            "load" => { let m = if rest.is_empty() { self.chat.model.id.clone() } else { rest.into() }; self.say(json!({"load": m})) }
            "unload" => self.say(json!({"load": null})),
            "login" | "logout" if self.chat.plan == Some(dome_core::Plan::Off) => self.chat.error = "Only local models are used here.".into(),
            "login" => self.browse(Tab::Logins, rest),
            "logout" => self.act("plan", json!({"do": "out"})),
            "stop" => self.stop(),
            "clear" => self.chat.hide(),
            "quit" => self.quit = true,
            _ => return false,
        }
        true
    }

    fn go(&mut self) { if let Some(text) = self.chat.next() { self.say(json!({"ask": {"text": text, "from": "shell", "local": self.local()}})) } }

    pub fn send(&mut self) {
        if self.hearing != Hearing::Off { if self.hearing == Hearing::On { self.talk() } return }
        if self.browsing() && self.shelf.edit.is_none() { return self.choose_row() }
        let text = self.text.text.trim().to_string();
        if text.is_empty() { return }
        match &self.step {
            Step::Address if self.pasted().is_some() => self.paste(),
            Step::Address => match link::place(&text) { Ok(_) => { self.step = Step::Code(text); self.why.clear() } Err(e) => { self.why = e.to_string(); return } },
            Step::Code(address) => { let address = address.clone(); self.why.clear(); self.step = Step::Joining(address.clone()); self.begin(First::Pair { address, code: text, name: computer() }) }
            Step::Joining(_) => return,
            Step::Ready if self.chat.lost => return,
            Step::Ready if self.chat.question.as_ref().is_some_and(|q| q.fill) => self.answer(Some(text)),
            Step::Ready if self.browsing() => {
                let Some(id) = self.shelf.edit.take() else { return };
                self.act("correct", json!({"id": id, "text": text}));
                self.shelf.query.clear();
            }
            Step::Ready => {
                let found = self.matches();
                if !found.is_empty() { self.command(&format!("/{}", found[self.pick.min(found.len() - 1)].0)); return }
                if self.command(&text) { return }
                (self.sheet, self.back) = (None, None);
                self.chat.queue.push_back(text);
                self.go()
            }
        }
        self.text = TextEdit::new("");
    }

    fn choose_row(&mut self) {
        match self.sheet {
            Some(Tab::Model) => if let Some(id) = self.found_models().get(self.pick).map(|o| o.id.clone()) { self.choose(&id) },
            Some(Tab::Chats) => if let Some(s) = self.found_chats().get(self.pick).map(|t| t.session.clone()) { self.resume(&s) },
            _ => {}
        }
    }

    pub fn post(&mut self) { self.send(); self.focus = Some("text") }

    pub fn answer(&mut self, said: Option<String>) { if let Some(v) = self.chat.answer(said) { self.say(v) } }

    pub fn stop(&mut self) { self.chat.stop(); self.say(json!({"stop": true})) }

    pub fn renew(&mut self) { self.close(); self.chat.clear(); self.say(json!({"new": true})) }

    pub fn choose(&mut self, model: &str) { self.close(); self.say(json!({"model": model})) }

    pub fn retry(&mut self) { self.seeking = true; if let Some(l) = &self.line { let _ = l.send(None); } }

    pub fn toggle(&mut self, tab: Tab) { if self.sheet == Some(tab) { self.close() } else { self.browse(tab, "") } }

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
                    if matches!(e, dome_core::Event::Models { .. }) { self.sliding = None }
                    self.chat.apply(e);
                    if ended { self.list_jobs() }
                    self.go();
                } else if let Some(m) = v.get("mic") { self.heard(m)
                } else if let Some(a) = v.get("answer") { self.told(a) }
            }
            News::Down => { self.quiet(); self.seeking = false; if let Some(text) = self.chat.drop_line() && self.text.text.is_empty() { self.text = TextEdit::new(text) } }
            News::Unpaired(why) => {
                if self.step == Step::Ready { self.leave(); self.why = "This computer was removed. Pair it again to go on.".into(); return }
                if let Step::Joining(address) = &self.step {
                    self.why = match why.as_str() { "wrong code" => "That code is not right.".into(), "no code is open" => "That code is no longer valid. Make a new one.".into(), _ => format!("Can't reach your PC: {why}") };
                    self.step = if address == link::HERE { Step::Address } else { Step::Code(address.clone()) };
                }
            }
        }
    }

    fn told(&mut self, a: &Value) {
        let (n, why) = (a["n"].as_u64().unwrap_or(0), a["error"].as_str());
        if n == self.jobs_want {
            if let Some(why) = why { self.chat.error = why.into(); return }
            self.jobs = serde_json::from_value(a["ok"]["rows"].clone()).unwrap_or_default();
            if self.jobs.is_empty() && self.sheet == Some(Tab::Jobs) && self.shelf.query.is_empty() { self.sheet = None }
        } else if n == self.shelf.want && self.sheet.is_some() {
            self.shelf.ready = true;
            self.shelf.said = why.unwrap_or("").into();
            if why.is_some() { return }
            if self.sheet == Some(Tab::Usage) { self.shelf.usage = serde_json::from_value(a["ok"].clone()).unwrap_or_default() }
            else { self.shelf.rows = serde_json::from_value(a["ok"]["rows"].clone()).unwrap_or_default() }
        } else if self.act == Some(n) {
            self.act = None;
            if let Some(why) = why { self.chat.error = why.into() }
            self.list_jobs();
            self.look();
        }
    }

    fn poll(&mut self, time: f64, tx: &mut Tx) -> bool {
        let mut changed = self.search();
        if let Some(url) = self.open.take() && tx.open_url(url).is_err() { self.chat.error = format!("Open {url} in your browser.") }
        if let Some(key) = self.focus.take() { tx.focus_when_shown(key, false) }
        if std::mem::take(&mut self.quit) { tx.close_window() }
        if self.live { while let Ok(n) = self.news.try_recv() { self.hear(n); changed = true } }
        if self.live && self.step == Step::Ready && !self.chat.lost && !self.seeking && self.awake && self.warmed.is_none_or(|t| time - t > WARM) { self.warmed = Some(time); self.say(json!({"mic": "warm"})) }
        if !self.chat.cheer { self.cheered = None }
        else if time - *self.cheered.get_or_insert(time) > CHEER && self.live { (self.chat.cheer, self.cheered) = (false, None); changed = true }
        let mood = self.mood();
        self.face.feel(mood);
        self.face.hear(self.mic.as_ref().map_or(0.0, mic::Mic::level));
        self.face.tick(time);
        changed
    }

    pub fn mood(&self) -> Mood { if self.seeking || matches!(self.step, Step::Joining(_)) { Mood::Thinking } else if self.hearing != Hearing::Off { Mood::Listening } else { self.chat.mood() } }
}

fn keys(s: &mut Lupa, k: &KeyEvent, tx: &mut Tx) -> bool {
    let found = s.matches().len();
    if k.is_command('p') && s.step == Step::Ready { s.slide(!s.local()); return true }
    if k.is_command('o') && s.step == Step::Ready { s.toggle(Tab::Model); return true }
    if k.key == Key::Escape { s.focus = Some("text") }
    match k.key {
        Key::Escape if s.hearing != Hearing::Off => s.hush(),
        Key::Escape if found > 0 => s.text = TextEdit::new(""),
        Key::Escape if s.adding.take().is_some() => s.secret.clear(),
        Key::Escape if s.shelf.edit.take().is_some() => s.text = TextEdit::new(s.shelf.query.clone()),
        Key::Escape if s.sheet.is_some() => s.close(),
        Key::Escape if s.chat.question.is_some() => s.answer(None),
        Key::Escape if s.chat.busy() => s.stop(),
        Key::Up | Key::Down if found > 0 => {
            s.pick = (s.pick.min(found - 1) + if k.key == Key::Up { found - 1 } else { 1 }) % found;
            tx.scroll_into_view(format!("command-{}", s.matches()[s.pick].0));
        }
        Key::Up | Key::Down if matches!(s.sheet, Some(Tab::Model | Tab::Chats)) => {
            let n = if s.sheet == Some(Tab::Model) { s.found_models().len() } else { s.found_chats().len() }.min(view::MOST);
            if n == 0 { return true }
            s.pick = (s.pick.min(n - 1) + if k.key == Key::Up { n - 1 } else { 1 }) % n;
            tx.scroll_into_view(format!("pick-{}", s.pick));
        }
        Key::Tab if found > 0 => { s.text = TextEdit::new(format!("/{} ", s.matches()[s.pick.min(found - 1)].0)); s.pick = 0 }
        Key::Up | Key::Down if s.step == Step::Ready && s.sheet.is_none() && s.chat.question.is_none() && (s.text.text.is_empty() || s.back.is_some()) => match s.chat.older(s.back, k.key == Key::Up) {
            Some((i, text)) => (s.back, s.text) = (Some(i), TextEdit::new(text)),
            None if s.back.take().is_some() => s.text = TextEdit::new(""),
            None => return false,
        },
        _ => { if !matches!(k.key, Key::Up | Key::Down) { s.back = None } return false }
    }
    true
}

mod demo {
    use super::*;

    fn hear(s: &mut Lupa, v: Value) { s.chat.apply(serde_json::from_value(v).unwrap()) }

    fn row(id: u64, title: &str, text: &str, note: &str, pinned: bool) -> Row { Row { id, title: title.into(), text: text.into(), note: note.into(), pinned, editable: true } }

    pub fn home(s: &mut Lupa) {
        s.live = false;
        s.step = Step::Ready;
        s.pc = Some(Pc { address: String::new(), key: String::new(), name: "Home PC".into() });
        let offer = |id: &str, name: &str, by: &str, from: &str, local: bool| json!({"id": id, "name": name, "by": by, "from": from, "local": local});
        let first = offer("opencode-go/a", "DeepSeek V4.1 Flash", "opencode-go", "OpenCode Go", false);
        hear(s, json!({"ev": "models", "now": first, "loaded": true, "plan": "in"}));
        hear(s, json!({"ev": "offers", "list": [first, offer("opencode-go/b", "Kimi K3", "opencode-go", "OpenCode Go", false), offer("chatgpt/c", "GPT-6 Luna", "chatgpt", "ChatGPT", false), offer("chatgpt/d", "GPT-6 Sol", "chatgpt", "ChatGPT", false), offer("mistral/e", "Mistral Large", "mistral", "Mistral", false), offer("local/q", "Qwen 4B", "local", "This PC", true), offer("local/i", "Inkling Mini", "local", "This PC", true)]}));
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
        s.jobs = vec![row(1, "Sort my Downloads", "", "Every weekday at 9:00", false), row(2, "Back up my notes", "", "Every Sunday at 21:00", false)];
        hear(s, json!({"ev": "confirm", "id": 1, "from": "shell", "q": "Delete 14 files for good? They take 3.2 GB."}));
        s.face.settle(Mood::Blocked);
    }

    pub fn jobs(s: &mut Lupa) { question(s); s.sheet = Some(Tab::Jobs) }
    pub fn models(s: &mut Lupa) { home(s); s.sheet = Some(Tab::Model) }
    pub fn local(s: &mut Lupa) { models(s); s.sliding = Some(true) }
    pub fn logins(s: &mut Lupa) {
        talk(s);
        s.sheet = Some(Tab::Logins);
        let l = |id: &str, name: &str, mine: bool, set: bool| json!({"id": id, "name": name, "mine": mine, "set": set});
        hear(s, json!({"ev": "logins", "list": [l("anthropic", "Anthropic", false, false), l("deepseek", "DeepSeek", false, false), l("google", "Google", false, false), l("mistral", "Mistral", true, true), l("openai", "OpenAI", false, false), l("opencode-go", "OpenCode Go", false, true), l("zai", "Z.AI", false, false)]}));
    }
    pub fn key(s: &mut Lupa) { logins(s); s.add("anthropic", "Anthropic"); s.secret = SecretInput::new("not-a-real-key") }
    pub fn chats(s: &mut Lupa) {
        home(s);
        s.sheet = Some(Tab::Chats);
        hear(s, json!({"ev": "chats", "list": [{"session": "s3", "title": "Sort my screenshots by month", "at": 0, "turns": 6}, {"session": "s2", "title": "When was my last backup?", "at": 0, "turns": 1}]}));
    }
    pub fn well(s: &mut Lupa) { ask(s, "Sort my screenshots by month"); hear(s, json!({"ev": "end", "id": 4, "end": "completed", "text": ""})); s.face.settle(Mood::Done) }
    pub fn lost(s: &mut Lupa) { talk(s); s.chat.drop_line(); s.face.settle(Mood::Error) }
    pub fn code(s: &mut Lupa) { s.live = false; s.step = Step::Code("pc.example.com".into()) }
    pub fn commands(s: &mut Lupa) { home(s); s.text = TextEdit::new("/") }
    pub fn memory(s: &mut Lupa) {
        talk(s);
        s.sheet = Some(Tab::Memory);
        s.shelf.ready = true;
        s.shelf.rows = vec![row(1, "Screenshots go by month", "Keep screenshots in one folder per month, newest first.", "Learned from you, used 6 times", true), row(2, "Installers", "Delete installers older than three months, but ask first.", "Learned from you, used 2 times", false)];
    }
    pub fn usage(s: &mut Lupa) {
        talk(s);
        s.sheet = Some(Tab::Usage);
        (s.shelf.ready, s.shelf.days) = (true, 7);
        let bars: Vec<Value> = [("Dec 18", 210_000), ("Dec 19", 380_000), ("Dec 20", 90_000), ("Dec 21", 0), ("Dec 22", 460_000), ("Dec 23", 512_000), ("Dec 24", 284_000)].map(|(day, n)| json!({"label": day, "tokens": n})).into();
        s.shelf.usage = serde_json::from_value(json!({
            "total": {"calls": 214, "retries": 3, "input": 1_840_000, "cached": 1_310_000, "output": 96_000, "requests": 61, "finished": 57, "cost": 0.84},
            "bars": bars,
            "models": [{"name": "compatible/a", "input": 1_500_000, "output": 80_000, "cached": 1_100_000, "requests": 48, "finished": 45, "cost": 0.84}, {"name": "llama/qwen-4b", "input": 340_000, "output": 16_000, "cached": 210_000, "requests": 13, "finished": 12}],
        })).unwrap();
    }
    pub fn joined(s: &mut Lupa) {
        ask(s, "And the one before that?");
        for t in ["Friday at 21:04, also to the external disk.", "Both went well.", "I can check that the files open, if you want."] { hear(s, json!({"ev": "reply", "text": t, "done": true})) }
        hear(s, json!({"ev": "end", "id": 4, "end": "completed", "text": ""}));
        s.face.settle(Mood::Idle);
    }
    pub fn failed(s: &mut Lupa) {
        ask(s, "hi how do u feel?");
        hear(s, json!({"ev": "end", "id": 4, "end": "failed", "text": "The model provider is limiting requests: Free usage limit reached. See https://example.com/console/settings/averylongaddresswithoutanybreaks/privacy#training-on-request-data (HTTP 429)"}));
        s.face.settle(Mood::Error);
    }
    pub fn listening(s: &mut Lupa) { talk(s); s.hearing = Hearing::On; s.text = TextEdit::new("Move the scans to my documents and"); s.face.settle(Mood::Listening) }
    pub fn icon(s: &mut Lupa) { s.live = false; s.icon = Some(false) }
    pub fn plate(s: &mut Lupa) { s.live = false; s.icon = Some(true) }
}

fn main() {
    let spec = AppSpec::<Lupa> {
        min_size: Some((420.0, 480.0)),
        fonts: &[],
        families: (view::FONT, "ui-monospace"),
        scenes: &[("new", demo::home), ("chat", demo::talk), ("working", demo::work), ("question", demo::question), ("jobs", demo::jobs), ("models", demo::models), ("local", demo::local), ("joined", demo::joined), ("failed", demo::failed), ("logins", demo::logins), ("key", demo::key), ("chats", demo::chats), ("commands", demo::commands), ("memory", demo::memory), ("usage", demo::usage), ("listening", demo::listening), ("well", demo::well), ("lost", demo::lost), ("address", |s| s.live = false), ("code", demo::code), ("icon", demo::icon), ("icon-mac", demo::plate)],
        setup: Some(|s, wake| s.wake = Some(wake)),
        poll: Some(Lupa::poll),
        ..AppSpec::new("Lupa", (960.0, 720.0), Lupa::default, view::view)
    };
    let app = App::new(spec).app_id("lupa").titlebar(Titlebar::new(44.0)).on_key_capture(keys).on_focus(|s: &mut Lupa, on, tx| { s.awake = on; if on && tx.focused().is_none() { tx.focus_when_shown("text", false) } }).prewarm_shaders([Face::shader()]).transparent(std::env::args().any(|a| a.starts_with("icon")));
    let handle = app.handle();
    app.on_ready(move |_| handle.update(|s: &mut Lupa, _| if s.live && s.line.is_none() { s.wake_up() })).run();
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
    fn the_chat_scrolls_under_the_face_and_the_status_bar() {
        for over in ["face", "status"] {
            let mut rt = Runtime::new(Lupa::default(), view::view, (700.0, 500.0), Env { system_dark: true, scale: 1.0 });
            demo::talk(&mut rt.state);
            demo::joined(&mut rt.state);
            for _ in 0..90 { rt.invalidate(); rt.frame(1.0 / 60.0); }
            let (low, bar) = (rt.find("her-3-2").unwrap().1, rt.find("status").unwrap().1);
            assert!(low < bar - 40.0, "the last message is above the box");
            let (x, y) = rt.find(over).unwrap();
            rt.wheel(x, y, 120.0);
            for _ in 0..90 { rt.frame(1.0 / 60.0); }
            assert!(rt.find("her-3-2").is_none_or(|p| p.1 > low + 50.0), "{over}");
        }
    }

    #[test]
    fn sound_goes_out_in_small_parts() {
        let mut held = vec![];
        assert!(mic::pack(&mut held, &[0.5; 1000]).is_none());
        let v = mic::pack(&mut held, &[2.0; 600]).unwrap();
        assert!(v["mic"]["pcm"].as_str().unwrap().len() == 4268 && held.is_empty());
        assert!(mic::level(&[]) == 0.0 && (mic::level(&[0.1, -0.1]) - 0.4).abs() < 0.001 && mic::level(&[0.9; 8]) == 1.0);
    }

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
        for (name, _) in COMMANDS {
            assert_eq!(rt.state.command(&format!("/{name}")), name != "pair", "/{name}");
            until(&mut rt, name, |s| s.shelf.want == 0 || s.shelf.ready);
        }
        (rt.state.sliding, rt.state.shelf.query) = (None, String::new());
        rt.state.chat.models = ["a A", "b B", "c A"].map(|m| { let (id, from) = m.split_once(' ').unwrap(); serde_json::from_value(json!({"id": id, "name": id, "by": from, "from": from, "local": false})).unwrap() }).into();
        assert_eq!(rt.state.found_models().iter().map(|o| o.id.as_str()).collect::<String>(), "acb");
        (rt.state.sheet, rt.state.text) = (Some(Tab::Model), TextEdit::new("b b"));
        assert!(rt.state.search() && !rt.state.search() && rt.state.found_models().len() == 1);
        rt.state.close();
        rt.state.add("openai", "OpenAI");
        rt.state.secret = SecretInput::new("test-key-1");
        rt.state.save_key();
        assert!(rt.state.secret.is_empty() && rt.state.adding.is_none());
        assert!(!rt.state.command("/etc is what?") && rt.state.quit );
        rt.state.command("/memory dogs");
        rt.invalidate();
        until(&mut rt, "memory", |s| s.shelf.ready);
        assert_eq!(rt.state.shelf.said, "");
        assert_eq!((rt.state.shelf.rows[0].title.as_str(), rt.state.text.text.as_str()), ("dogs", "dogs"));
        tap(&mut rt, "forget-7");
        assert!(rt.state.sure == Some(7) && rt.state.act.is_none(), "once is not enough");
        tap(&mut rt, "forget-7");
        until(&mut rt, "forgotten", |s| s.act.is_none() && s.sure.is_none());
        rt.state.close();
        rt.state.hearing = Hearing::On;
        rt.state.heard(&json!({"state": "on", "text": "say"}));
        assert_eq!(rt.state.text.text, "say");
        rt.state.heard(&json!({"state": "done", "text": "Say it."}));
        assert!(rt.state.hearing == Hearing::Off && rt.state.text.text.is_empty());
        until(&mut rt, "the spoken request", |s| s.chat.question.is_some() && s.chat.turns.last().is_some_and(|t| t.text == "Say it."));
        tap(&mut rt, "no");
        until(&mut rt, "its end", |s| !s.chat.busy() && s.chat.question.is_none());
        tap(&mut rt, "Computer");
        tap(&mut rt, "leave");
        assert!(rt.state.step == Step::Address && !rt.state.file.exists());
    }
}
