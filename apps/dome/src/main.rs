mod chat;
mod clip;
#[cfg(target_os = "macos")]
mod decode;
mod files;
mod hands;
mod term;
mod home;
mod link;
mod look;
mod mic;
#[cfg(any(target_os = "linux", test))]
mod one;
mod pages;
mod screen;
#[cfg(not(target_os = "macos"))]
mod see;
mod sound;
mod view;

use chat::Chat;
use kit::{Face, FaceMotion, Mood};
use link::{First, Line, News, Pc};
use dome_core::front::{COMMANDS, Usage};
use dome_remote::rights::{Right, Rights};
use rune::{App, AppSpec, Key, KeyEvent, SecretInput, TextEdit, Titlebar, Tx, Waker};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::mpsc::{Receiver, Sender, channel}};

const CHEER: f64 = 2.6;
const UNSENT: usize = 20;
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
pub enum Step { Link, Joining, Ready }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Note { pub at: u64, pub who: String, pub what: String }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Device { pub id: String, pub name: String, pub seen: u64, pub preset: String, pub may: Rights }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Pass { pub link: String }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Remote { pub on: bool, pub state: String, pub trouble: String, pub relay: String, pub devices: Vec<Device>, pub sessions: Vec<Device>, pub link: Option<Pass> }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Problem { pub at: u64, pub text: String }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page { Home, Screen, Terminal, Files, Lupa, Settings }

impl Page {
    pub const ALL: [(Page, &'static str, Option<Right>); 6] = [(Page::Home, "Home", Some(Right::Resources)), (Page::Screen, "Screen", Some(Right::Screen)), (Page::Terminal, "Terminal", Some(Right::Terminal)), (Page::Files, "Files", Some(Right::ReadFiles)), (Page::Lupa, "Lupa", Some(Right::Lupa)), (Page::Settings, "Settings", None)];
}

pub struct Dome { pub pcs: Vec<Lupa>, pub at: usize, pub page: Page, pub looked: f64, pub time: f64 }

impl std::ops::Deref for Dome { type Target = Lupa; fn deref(&self) -> &Lupa { &self.pcs[self.at] } }
impl std::ops::DerefMut for Dome { fn deref_mut(&mut self) -> &mut Lupa { &mut self.pcs[self.at] } }
impl Default for Dome { fn default() -> Self { Dome { pcs: vec![Lupa::default()], at: 0, page: Page::Home, looked: 0.0, time: 0.0 } } }

impl Dome {
    pub fn pages(&self) -> Vec<(Page, &'static str)> {
        if self.step != Step::Ready { return vec![] }
        Page::ALL.into_iter().filter(|p| p.2.is_none_or(|r| self.rights.has(r)) && !(self.own && matches!(p.0, Page::Screen | Page::Files | Page::Terminal))).map(|p| (p.0, p.1)).collect()
    }

    pub fn page(&self) -> Page { let all = self.pages(); all.iter().find(|p| p.0 == self.page).or(all.first()).map_or(Page::Lupa, |p| p.0) }

    pub fn hurry(&mut self) { self.looked = 0.0 }

    fn in_view(&mut self, awake: bool) { for (i, p) in self.pcs.iter_mut().enumerate() { p.awake = awake && i == self.at } }

    pub fn choose_pc(&mut self, i: usize) {
        let awake = self.awake;
        self.at = i.min(self.pcs.len() - 1);
        let mut n = 0;
        let at = self.at;
        let before = self.pcs[..at].iter().filter(|p| p.step == Step::Link).count();
        self.pcs.retain(|p| { n += 1; n - 1 == at || p.step != Step::Link });
        self.at = at - before;
        self.in_view(awake);
        self.focus = Some("text");
    }

    pub fn add_pc(&mut self) {
        let new = Lupa { wake: self.wake.clone(), dir: self.dir.clone(), live: self.live, ..Default::default() };
        self.pcs.push(new);
        self.spread();
        self.choose_pc(self.pcs.len() - 1);
    }

    pub fn take(&mut self, link: &str) {
        match self.pcs.iter().position(|p| p.step == Step::Link) { Some(i) => self.choose_pc(i), None => self.add_pc() }
        (self.text, self.focus) = (TextEdit::new(link), None);
        self.why = "Something opened this link. Press Pair only if you made it yourself, on a PC you trust.".into();
    }

    fn wake_up(&mut self) {
        rune_notify::permission(|_| {});
        link::warm();
        let new = || Lupa { wake: self.wake.clone(), dir: self.dir.clone(), ..Default::default() };
        let mut all: Vec<Lupa> = vec![];
        if link::here() { let mut l = new(); (l.step, l.seeking) = (Step::Ready, true); l.begin(First::Here); all.push(l) }
        for pc in link::load(&self.dir) { let mut l = new(); (l.step, l.seeking, l.pc) = (Step::Ready, true, Some(pc.clone())); l.begin(First::Known(pc)); all.push(l) }
        if !all.is_empty() { all.extend(self.pcs.drain(..).filter(|p| p.step != Step::Link)); self.at = all.iter().position(|p| p.step == Step::Joining).unwrap_or(0); self.pcs = all }
        self.recall();
        self.in_view(true);
    }

    fn spread(&mut self) {
        let (command, mute, mode) = (self.screen.hands.command, self.screen.mute, self.screen.mode);
        for p in &mut self.pcs { (p.screen.hands.command, p.screen.mute, p.screen.mode) = (command, mute, mode) }
    }

    fn recall(&mut self) {
        let kept: Value = std::fs::read(self.dir.join("app.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        self.screen.hands.command = serde_json::from_value(kept["command"].clone()).unwrap_or_default();
        self.screen.mute = kept["mute"] == true;
        self.screen.mode = kept["mode"].as_u64().map(|m| m as usize).filter(|m| *m < screen::MODES.len());
        self.spread();
    }

    pub fn keep_choices(&mut self) {
        self.spread();
        if self.live { let _ = dome_remote::keys::keep(&self.dir.join("app.json"), json!({"command": self.screen.hands.command, "mute": self.screen.mute, "mode": self.screen.mode}).to_string().as_bytes()); }
    }

    pub fn choose_mode(&mut self, i: usize) {
        self.screen.mode = Some(i);
        self.keep_choices();
        if self.screen.on || self.page() == Page::Screen { self.show_screen() }
    }

    pub fn choose_command(&mut self, i: usize) {
        self.let_go();
        self.screen.hands.command = if i == 0 { hands::Command::Ctrl } else { hands::Command::Super };
        self.keep_choices();
    }

    pub fn choose_sound(&mut self, on: bool) {
        self.screen.mute = !on;
        self.screen.sound_trouble.clear();
        self.keep_choices();
    }

    pub fn choose_clip(&mut self, on: bool) {
        self.screen.clip = on;
        self.screen.sound_trouble.clear();
    }

    fn send_alerts(&mut self, mut send: impl FnMut(String, &(String, String)) -> bool) {
        let time = self.time;
        for (n, p) in self.pcs.iter_mut().enumerate() {
            let mut i = 0;
            p.alerts.retain(|a| { i += 1; !send(format!("dome-{time}-{n}-{i}"), a) });
            p.alerts.drain(..p.alerts.len().saturating_sub(UNSENT));
        }
    }

    fn poll(&mut self, time: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        for (i, p) in self.pcs.iter_mut().enumerate() { if i != self.at { changed |= p.drain() } }
        changed |= self.pcs[self.at].poll(time, tx);
        let twin = (0..self.pcs.len()).find(|i| self.pcs[*i].id().is_some_and(|id| self.pcs[i + 1..].iter().any(|p| p.id() == Some(id))));
        if let Some(i) = twin { self.pcs.remove(i); if self.at > i { self.at -= 1 } changed = true }
        self.time = time;
        let live = self.live;
        self.send_alerts(|id, (name, text)| !live || rune_notify::post(&rune_notify::Notification::new(id, name).body(text)));
        let page = self.page();
        if self.live && page == Page::Files && self.step == Step::Ready && !self.own && self.files.fresh() { self.look_files() }
        let at = self.at;
        for (i, pc) in self.pcs.iter_mut().enumerate() {
            let want = i == at && page == Page::Screen && pc.live && pc.step == Step::Ready && !pc.own && !pc.down && !pc.seeking && !pc.slow;
            let shell = i == at && page == Page::Terminal && pc.live && pc.step == Step::Ready && !pc.own && !pc.down && !pc.seeking;
            if shell && !pc.term.on { pc.show_term() } else if !shell && pc.live { pc.hide_term() }
            if want && !pc.screen.on { pc.show_screen() } else if !want { pc.hide_screen() }
            pc.want_sound(want);
            pc.want_clip(i == at && pc.live && pc.step == Step::Ready && !pc.own && !pc.down && !pc.seeking);
            pc.take_clip(tx);
            if let Some(text) = pc.term.copied.take() { tx.copy(text) }
            if want { changed |= pc.look_screen(time); tx.wake_after(std::time::Duration::from_secs(1)) }
        }
        if self.live && self.step == Step::Ready && !self.down && !self.seeking && (page == Page::Home || page == Page::Settings && self.own) {
            if self.looked == 0.0 || time - self.looked >= 0.98 { self.looked = time.max(0.001); if page == Page::Home { self.look_home(time) } else { self.look_remote() } }
            tx.wake_after(std::time::Duration::from_secs(1));
        }
        changed
    }
}

pub struct Lupa {
    pub chat: Chat, pub face: FaceMotion, pub text: TextEdit, pub step: Step, pub pc: Option<Pc>, pub seeking: bool, pub down: bool, pub jobs: Vec<Row>, pub shelf: Shelf, pub hearing: Hearing, mic: Option<mic::Mic>, pub sliding: Option<bool>, pub adding: Option<(String, String)>, pub secret: SecretInput, draft: Option<String>, focus: Option<&'static str>, warmed: Option<f64>, pub pick: usize, pub sheet: Option<Tab>, pub sure: Option<u64>, pub sure_key: Option<String>, pub why: String, pub slow: bool, pub rights: Rights, pub own: bool, pub remote: Remote, pub power: Option<&'static str>, pub alerts: Vec<(String, String)>, told_alerts: std::collections::HashSet<String>, pub files: files::Files, pub home: home::Home, pub screen: screen::Screen, pub term: term::Term, pub log: Option<Vec<Note>>, log_want: u64, pub relay: Option<TextEdit>, remote_want: u64, pub sure_pc: Option<String>, pub opened: Option<String>,
    line: Option<Line>, news: Receiver<News>, tell: Sender<News>, wake: Option<Waker>, calls: u64, jobs_want: u64, problems_want: u64, pub problems: Vec<Problem>, act: Option<u64>, back: Option<usize>, open: Option<&'static str>, quit: bool, awake: bool, cheered: Option<f64>, live: bool, icon: Option<bool>, dir: PathBuf,
}

impl Default for Lupa {
    fn default() -> Self {
        let (tell, news) = channel();
        Lupa {
            chat: Chat::default(), face: FaceMotion::default(), text: TextEdit::new(""), step: Step::Link, pc: None, seeking: false, down: false, jobs: vec![], shelf: Shelf::default(), hearing: Hearing::Off, mic: None, sliding: None, adding: None, secret: SecretInput::empty(), draft: None, focus: None, warmed: None, pick: 0, sheet: None, sure: None, sure_key: None, why: String::new(), slow: false, rights: Rights::none(), own: false, log: None, log_want: 0, relay: None, remote: Remote::default(), power: None, alerts: vec![], told_alerts: Default::default(), files: Default::default(), home: home::Home::default(), term: Default::default(), screen: Default::default(), remote_want: 0, sure_pc: None, opened: None,
            line: None, news, tell, wake: None, calls: 0, jobs_want: 0, problems_want: 0, problems: vec![], act: None, back: None, open: None, quit: false, awake: true, cheered: None, live: true, icon: None, dir: link::dir(),
        }
    }
}

fn searches(t: Tab) -> bool { matches!(t, Tab::Memory | Tab::History | Tab::Model | Tab::Logins | Tab::Chats) }

fn computer() -> String { std::process::Command::new("uname").arg("-n").output().ok().and_then(|o| String::from_utf8(o.stdout).ok()).map(|s| s.trim().trim_end_matches(".local").to_string()).filter(|s| !s.is_empty()).unwrap_or("Computer".into()) }

impl Lupa {
    fn begin(&mut self, first: First) {
        if let Some(wake) = &self.wake { self.line = Some(link::start(first, self.screen.eye.clone(), self.tell.clone(), wake.clone())) }
    }

    fn say(&self, v: Value) { if let Some(l) = &self.line { let _ = l.send(Some(v)); } }

    fn call(&mut self, name: &str, args: Value) -> u64 {
        self.calls += 1;
        self.say(json!({"call": {"n": self.calls, "name": name, "args": args}}));
        self.calls
    }

    fn id(&self) -> Option<iroh::EndpointId> { self.pc.as_ref()?.at.as_ref().map(|a| a.id) }

    fn drain(&mut self) -> bool { let mut any = false; while self.live && let Ok(n) = self.news.try_recv() { self.hear(n); any = true } any }

    fn look_remote(&mut self) { self.problems_want = self.call("remote.alerts", json!({})); self.remote_want = self.call("remote.status", json!({})) }

    pub fn change(&mut self, name: &str, args: Value) { self.sure_pc = None; self.act(name, args); self.look_remote() }

    pub fn keep_relay(&mut self) { if let Some(t) = self.relay.take() { self.change("remote.set", json!({"relay": t.text.trim()})) } }

    pub fn show_log(&mut self) { self.log_want = if self.log.take().is_some() { 0 } else { self.call("remote.log", json!({})) } }

    pub fn list_jobs(&mut self) { self.call("shelf", json!({"tab": "jobs"})); self.jobs_want = self.calls }

    pub fn act(&mut self, name: &str, args: Value) { self.sure = None; self.chat.error.clear(); self.call(name, args); self.act = Some(self.calls) }

    pub fn surely(&mut self, id: u64, name: &str) { if self.sure.replace(id) == Some(id) { self.act(name, json!({"id": id})) } }

    pub fn talk(&mut self) {
        match self.hearing {
            Hearing::Off => {
                let Some(line) = self.line.clone().filter(|_| self.step == Step::Ready && !self.down) else { return };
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
            Some(Tab::Memory) => { self.call("shelf", json!({"tab": "memory", "query": self.shelf.query})); }
            Some(Tab::History) => { self.call("shelf", json!({"tab": "history", "query": self.shelf.query})); }
            Some(Tab::Model | Tab::Logins | Tab::Chats) => { self.pick = 0; return }
            Some(Tab::Usage) => { self.call("usage", json!({"days": self.shelf.days})); }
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

    pub fn paste(&mut self) {
        let Some(link) = link::pasted(&self.text.text) else { self.why = "That is not a Dome link. It starts with dome://".into(); return };
        self.why.clear();
        (self.step, self.text) = (Step::Joining, TextEdit::new(""));
        self.begin(First::Pair { link, name: computer() });
    }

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
            Step::Link => return self.paste(),
            Step::Joining => return,
            Step::Ready if self.down => return,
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
        if let Some(pc) = &self.pc { link::forget(&self.dir, pc) }
        *self = Lupa { wake: self.wake.take(), dir: std::mem::take(&mut self.dir), ..Default::default() };
    }

    fn hear(&mut self, n: News) {
        match n {
            News::Up(pc) => {
                if pc.at.is_some() && let Err(e) = link::save(&self.dir, &pc) { self.chat.error = format!("This computer will have to be paired again next time: {e}") }
                self.own = pc.at.is_none();
                (self.pc, self.step, self.seeking, self.down) = (Some(pc), Step::Ready, false, false);
                self.why.clear();
                self.go_on();
            }
            News::Heard(v) => {
                if let Some(e) = v.get("agent") {
                    let Ok(e) = serde_json::from_value::<dome_core::Event>(e.clone()) else { return };
                    let ended = matches!(e, dome_core::Event::End { .. });
                    match &e {
                        dome_core::Event::Confirm { id, q, .. } => self.alert(&format!("ask {id}"), 0, &format!("Lupa asks: {q}")),
                        dome_core::Event::End { end, .. } if !self.awake => match end {
                            dome_core::End::Completed | dome_core::End::Partial => self.notify("Lupa is done."),
                            dome_core::End::Cancelled => {}
                            _ => self.notify("Lupa could not finish."),
                        },
                        _ => {}
                    }
                    if matches!(e, dome_core::Event::Models { .. }) { self.sliding = None }
                    self.chat.apply(e);
                    if ended { self.list_jobs() }
                    self.go();
                } else if let Some(r) = v.get("rights") {
                    let had = self.rights.has(Right::Lupa);
                    self.rights = serde_json::from_value(r["may"].clone()).unwrap_or(Rights::none());
                    if self.rights.has(Right::Lupa) { self.list_jobs() } else if had { self.quiet(); self.close(); self.chat.clear() }
                } else if let Some(a) = v.get("alert") { self.alert(a["id"].as_str().unwrap_or(""), a["at"].as_i64().unwrap_or(0), a["text"].as_str().unwrap_or(""))
                } else if let Some(c) = v.get("copied") { self.told_copy(c)
                } else if let Some(i) = v.get("input") { self.told_input(i)
                } else if let Some(m) = v.get("screen") { self.told_screen(m)
                } else if let Some(p) = v.get("pointer") { self.screen.pointer = serde_json::from_value(p.clone()).unwrap_or_default()
                } else if v["hidden"] == false { if self.screen.hidden { self.uncovered() }
                } else if let Some(m) = v.get("sound") { self.told_sound(m)
                } else if let Some(m) = v.get("clip") { self.told_clip(m)
                } else if let Some(t) = v.get("term") { self.told_term(t)
                } else if let Some(m) = v.get("mic") { self.heard(m)
                } else if let Some(a) = v.get("answer") { self.told(a) }
            }
            News::Drag(c) => self.copy_file(c),
            News::Path(direct) => self.slow = !direct,
            News::Down => { (self.slow, self.down) = (false, true); self.lose_term(); self.screen.on = false; if std::mem::take(&mut self.screen.hidden) { self.screen.output.clear() } self.screen.speaker = None; self.screen.clip_on = false; self.screen.hands.let_go(); self.screen.hands.on = false; self.quiet(); self.seeking = false; if let Some(text) = self.chat.drop_line() && self.text.text.is_empty() { self.text = TextEdit::new(text) } }
            News::Unpaired(why) => {
                if self.step == Step::Ready { self.leave(); self.why = "This computer was removed. Pair it again to go on.".into(); return }
                self.why = match why.as_str() { "wrong code" | "no code is open" => "That link is no longer valid. Make a new one.".into(), _ => format!("Can't reach your PC: {why}") };
                self.step = Step::Link;
            }
        }
    }

    fn alert(&mut self, id: &str, at: i64, text: &str) {
        if !text.is_empty() && self.told_alerts.insert(format!("{id} {at}")) { self.notify(text) }
    }

    fn notify(&mut self, text: &str) {
        if self.own { return }
        let name = self.pc.as_ref().map_or("Dome", |p| &p.name).to_string();
        self.alerts.push((name, text.to_string()));
    }

    fn told(&mut self, a: &Value) {
        let (n, why) = (a["n"].as_u64().unwrap_or(0), a["error"].as_str());
        if self.told_cover(n, a) || self.told_home(n, a) || self.told_files(n, a) { return }
        if n == self.problems_want { if let Ok(p) = serde_json::from_value(a["ok"].clone()) { self.problems = p } return }
        if n == self.log_want { self.log = Some(serde_json::from_value(a["ok"].clone()).unwrap_or_default()); return }
        if n == self.remote_want { if let Ok(r) = serde_json::from_value(a["ok"].clone()) { self.remote = r }
        } else if n == self.jobs_want {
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
            if let Some(why) = why { self.chat.error = if why.contains("PowerRefused") { "That computer only does this while someone is logged in there.".into() } else { why.into() } }
            self.list_jobs();
            self.look();
        }
    }

    fn poll(&mut self, time: f64, tx: &mut Tx) -> bool {
        let mut changed = self.search();
        if let Some(url) = self.open.take() && tx.open_url(url).is_err() { self.chat.error = format!("Open {url} in your browser.") }
        if let Some(key) = self.focus.take() { tx.focus_when_shown(key, false) }
        if std::mem::take(&mut self.quit) { tx.close_window() }
        changed |= self.drain();
        if self.live && self.step == Step::Ready && self.rights.has(Right::Lupa) && !self.down && !self.seeking && self.awake && self.warmed.is_none_or(|t| time - t > WARM) { self.warmed = Some(time); self.say(json!({"mic": "warm"})) }
        if !self.chat.cheer { self.cheered = None }
        else if time - *self.cheered.get_or_insert(time) > CHEER && self.live { (self.chat.cheer, self.cheered) = (false, None); changed = true }
        let mood = self.mood();
        self.face.feel(mood);
        self.face.hear(self.mic.as_ref().map_or(0.0, mic::Mic::level));
        self.face.tick(time);
        changed
    }

    pub fn mood(&self) -> Mood { if self.seeking || matches!(self.step, Step::Joining) { Mood::Thinking } else if self.hearing != Hearing::Off { Mood::Listening } else { self.chat.mood() } }
}

fn keys(s: &mut Dome, k: &KeyEvent, tx: &mut Tx) -> bool {
    if let Some(i) = ('1'..='9').position(|c| k.is_command(c)).filter(|i| *i < s.pcs.len()) { s.choose_pc(i); return true }
    s.page() == Page::Lupa && chat_keys(s, k, tx)
}

fn chat_keys(s: &mut Lupa, k: &KeyEvent, tx: &mut Tx) -> bool {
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
        (s.step, s.rights) = (Step::Ready, Rights::all());
        s.pc = Some(Pc { at: None, name: "Home PC".into() });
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
    pub fn lost(s: &mut Lupa) { talk(s); s.down = true; s.chat.drop_line(); s.face.settle(Mood::Error) }
    pub fn slow(s: &mut Lupa) { talk(s); s.slow = true }
    pub fn load(s: &mut Dome) {
        settings(s);
        s.page = Page::Home;
        let wave = |i: usize, a: f64, b: f64| a + b * ((i as f64 / 7.0).sin() + (i as f64 / 3.0).cos());
        let history: Vec<Value> = (0..60).map(|i| json!({"cpu": wave(i, 40.0, 14.0), "memory": wave(i, 61.0, 1.0), "gpu": wave(i, 30.0, 12.0), "disk": 4e6, "down": wave(i, 3e6, 1e6), "up": 2e5})).collect();
        let app = |pid: u64, name: &str, cpu: f64, memory: f64, count: u32| json!({"pid": pid, "started": 1, "name": name, "cpu": cpu, "memory": memory as u64, "gpu": 0, "disk": 0, "count": count});
        s.home.open = 10;
        s.home.load = serde_json::from_value(json!({
            "top": "47% of the processor is in use, most of it by firefox.", "now": {"cpu": 47.2, "memory": 61.0, "gpu": 32.0, "disk": 4.2e6, "down": 3.1e6, "up": 2.2e5}, "celsius": 58.0, "used": 10_200_000_000u64, "total": 16_700_000_000u64,
            "card": {"name": "NVIDIA GeForce RTX 3070", "pct": 32.0, "used": 2_100_000_000u64, "total": 8_589_934_592u64, "celsius": 51.0, "watts": 84.0},
            "disks": [{"path": "/", "used": 807_419_465_728u64, "total": 1_016_497_274_880u64}, {"path": "/mnt/photos", "used": 1_900_000_000_000u64, "total": 2_000_000_000_000u64}],
            "history": history, "count": 212, "apps": [app(10, "firefox", 31.4, 2.4e9, 14), app(20, "cargo", 9.8, 8.1e8, 3), app(30, "Hyprland", 2.1, 2.2e8, 1), app(40, "dome-shell", 0.6, 1.4e8, 1)],
            "inside": [app(11, "Isolated Web Co", 24.0, 9.1e8, 1), app(10, "firefox", 7.4, 6.2e8, 1)]})).ok();
        s.home.ending = Some((20, 1, home::Ending::Sure));
        (s.own, s.power) = (false, Some("sleep"));
    }
    pub fn screen(s: &mut Dome) {
        settings(s);
        (s.page, s.own) = (Page::Screen, false);
        (s.screen.hands.on, s.screen.size) = (true, [1920, 1080]);
    }
    pub fn terminal(s: &mut Dome) {
        settings(s);
        (s.page, s.own, s.term.on, s.term.size) = (Page::Terminal, false, true, [100, 30]);
        s.told_term(&json!({"tabs": [1, 2], "open": 1}));
        s.told_term(&json!({"id": 1, "frame": {"n": 1, "all": true, "rows": 30, "cursor": [2, 4, true], "title": "~/Projects", "lines": [[0, [[0, 11, "~/Projects ", 0x8abeb7, -1, 1], [11, 8, "git diff", -1, -1, 0]]], [1, [[0, 14, "- old_line = 1", 0xcc6666, -1, 0]]], [2, [[0, 14, "+ new_line = 2", 0xb5bd68, -1, 0], [16, 2, "你", -1, -1, 0], [18, 1, "|", -1, -1, 0]]], [3, [[0, 11, " main.rs 1 ", -1, -1, 16], [12, 9, "unchanged", -1, -1, 4]]], [4, [[0, 1, "$", -1, -1, 0]]]]}}));
    }
    pub fn files(s: &mut Dome) {
        settings(s);
        (s.page, s.own) = (Page::Files, false);
        s.files.demo();
    }
    pub fn settings(s: &mut Dome) {
        home(s);
        (s.page, s.own) = (Page::Settings, true);
        s.pc = Some(Pc { at: None, name: "Home PC".into() });
        s.remote = Remote { on: true, state: "on".into(), ..serde_json::from_value(json!({"on": true, "state": "on", "sessions": [{"id": "a1", "name": "Work laptop"}], "devices": [{"id": "a1", "name": "Work laptop", "preset": "full", "may": Rights::all()}, {"id": "b2", "name": "Old Mac", "preset": "view", "may": Rights::default()}]})).unwrap() };
        let past = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
        s.remote.devices[1].seen = past - 9000;
        s.log = Some([("Work laptop", "connected", 120), ("Work laptop", "ended firefox", 400), ("Old Mac", "left", 9000), ("Old Mac", "got the rights view", 90000)].map(|(who, what, t)| Note { at: past - t, who: who.into(), what: what.into() }).into_iter().rev().collect());
        s.problems = vec![Problem { at: (past - 400) * 1000, text: "The disk / is 96% full.".into() }];
        s.relay = Some(TextEdit::default());
        s.add_pc();
        s.pcs[1].step = Step::Ready;
        s.pcs[1].pc = Some(Pc { at: None, name: "Office".into() });
        s.pcs[1].down = true;
        s.at = 0;
    }
    pub fn link(s: &mut Dome) {
        settings(s);
        s.remote.link = Some(Pass { link: "dome://made-up/ABCDEFGH".into() });
    }
    pub fn device(s: &mut Dome) { settings(s); s.opened = Some("b2".into()) }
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
    let spec = AppSpec::<Dome> {
        min_size: Some((420.0, 480.0)),
        fonts: &[],
        families: (view::FONT, "ui-monospace"),
        scenes: &[("new", |s| { s.page = Page::Lupa; demo::home(s) }), ("chat", |s| { s.page = Page::Lupa; demo::talk(s) }), ("working", |s| { s.page = Page::Lupa; demo::work(s) }), ("question", |s| { s.page = Page::Lupa; demo::question(s) }), ("jobs", |s| { s.page = Page::Lupa; demo::jobs(s) }), ("models", |s| { s.page = Page::Lupa; demo::models(s) }), ("local", |s| { s.page = Page::Lupa; demo::local(s) }), ("joined", |s| { s.page = Page::Lupa; demo::joined(s) }), ("failed", |s| { s.page = Page::Lupa; demo::failed(s) }), ("logins", |s| { s.page = Page::Lupa; demo::logins(s) }), ("key", |s| { s.page = Page::Lupa; demo::key(s) }), ("chats", |s| { s.page = Page::Lupa; demo::chats(s) }), ("commands", |s| { s.page = Page::Lupa; demo::commands(s) }), ("memory", |s| { s.page = Page::Lupa; demo::memory(s) }), ("usage", |s| { s.page = Page::Lupa; demo::usage(s) }), ("listening", |s| { s.page = Page::Lupa; demo::listening(s) }), ("well", |s| { s.page = Page::Lupa; demo::well(s) }), ("lost", |s| { s.page = Page::Lupa; demo::lost(s) }), ("link", |s| s.live = false), ("slow", |s| { s.page = Page::Lupa; demo::slow(s) }), ("icon", |s| demo::icon(s)), ("icon-mac", |s| demo::plate(s)), ("load", demo::load), ("files", demo::files), ("terminal", demo::terminal), ("screen", demo::screen), ("settings", demo::settings), ("pairing", demo::link), ("device", demo::device)],
        setup: Some(|s, wake| s.wake = Some(wake)),
        poll: Some(Dome::poll),
        ..AppSpec::new("Dome", (1120.0, 760.0), Dome::default, view::view)
    };
    let app = App::new(spec).app_id("dome").titlebar(Titlebar::new(44.0)).on_open_url(|s: &mut Dome, url, _| s.take(url)).on_key_capture(keys).on_ime(term::composed).on_focus(|s: &mut Dome, on, tx| { s.in_view(on); if on { s.look_clip(tx) } if on && tx.focused().is_none() { tx.focus_when_shown("text", false) } }).prewarm_shaders([Face::shader()]).transparent(std::env::args().any(|a| a.starts_with("icon")));
    let handle = app.handle();
    #[cfg(target_os = "linux")]
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let (at, link) = (std::path::Path::new(&dir).join("dome-app.sock"), std::env::args().nth(1).unwrap_or_default());
        if link.is_empty() || link.starts_with("dome://") {
            if one::pass_on(&at, &link, &std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default()) { return }
            let own = handle.clone();
            one::listen(&at, move |link, token| { if !link.is_empty() { own.update(move |s: &mut Dome, _| s.take(&link)) } own.activate(token) });
        }
    }
    app.on_ready(move |_| handle.update(|s: &mut Dome, _| if s.live { s.wake_up() })).run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};
    use std::{sync::Arc, time::{Duration, Instant}};

    #[test]
    fn a_link_fills_the_empty_computer_before_it_adds_one() {
        let mut s = Dome::default();
        s.add_pc();
        s.pcs[0].step = Step::Ready;
        s.take("dome://nothing");
        assert_eq!((s.pcs.len(), s.at), (2, 1));
        s.pcs[1].step = Step::Ready;
        s.take("dome://nothing");
        assert_eq!((s.pcs.len(), s.at), (3, 2));
    }

    fn until(rt: &mut Runtime<Dome>, what: &str, ok: impl Fn(&Lupa) -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !ok(&rt.state) {
            assert!(Instant::now() < end, "never: {what}");
            while let Ok(n) = rt.state.news.try_recv() { rt.state.hear(n) }
            std::thread::sleep(Duration::from_millis(5));
        }
        rt.invalidate();
        for _ in 0..90 { rt.frame(1.0 / 60.0); }
    }

    fn tap(rt: &mut Runtime<Dome>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..90 { rt.frame(1.0 / 60.0); }
    }

    fn write(rt: &mut Runtime<Dome>, text: &str) { rt.state.text = TextEdit::new(text); rt.invalidate(); rt.frame(1.0 / 60.0); tap(rt, "send") }

    #[test]
    fn the_chat_scrolls_under_the_face_and_the_status_bar() {
        for over in ["face", "status"] {
            let mut rt = Runtime::new(Dome::default(), view::view, (700.0, 500.0), Env { system_dark: true, scale: 1.0 });
            rt.state.page = Page::Lupa;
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
        let server = link::tests::server(dir.path());
        let state = Dome { pcs: vec![Lupa { wake: Some(Arc::new(|| {})), dir: dir.path().into(), ..Default::default() }], page: Page::Lupa, ..Default::default() };
        let mut rt = Runtime::new(state, view::view, (960.0, 720.0), Env { system_dark: true, scale: 1.0 });
        rt.frame(0.0);
        write(&mut rt, "not a link");
        assert!(rt.state.step == Step::Link && !rt.state.why.is_empty());
        rt.state.begin(First::Known(server.paired()));
        until(&mut rt, "paired", |s| s.step == Step::Ready && s.rights.has(Right::Lupa) && !s.down);
        assert!(link::load(dir.path()).len() == 1);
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
        assert!(rt.state.step == Step::Link && link::load(dir.path()).is_empty());
    }

    #[test]
    fn a_computer_without_lupa_is_shown_as_back() {
        let own = tempfile::tempdir().unwrap();
        let mut s = Lupa { dir: own.path().into(), ..Default::default() };
        let pc = Pc { at: None, name: "Home".into() };
        s.hear(News::Up(pc.clone()));
        s.hear(News::Down);
        assert!(s.down);
        s.hear(News::Up(pc));
        assert!(!s.down);
    }

    #[test]
    fn an_alert_is_told_once_and_a_new_one_again() {
        let mut s = Lupa::default();
        for at in [5, 5, 9] { s.hear(News::Heard(json!({"alert": {"id": "disk /", "at": at, "text": "The disk / is 96% full."}}))) }
        assert_eq!(s.alerts.len(), 2);
    }

    #[test]
    fn an_alert_the_system_did_not_take_is_tried_again() {
        let mut d = Dome::default();
        for i in 0..UNSENT + 5 { d.notify(&i.to_string()) }
        d.send_alerts(|_, _| false);
        assert_eq!((d.alerts.len(), d.alerts[0].1.as_str()), (UNSENT, "5"));
        let mut sent = vec![];
        d.send_alerts(|id, _| { sent.push(id); true });
        assert!(d.alerts.is_empty() && sent.len() == UNSENT);
        sent.dedup();
        assert_eq!(sent.len(), UNSENT);
    }

    #[test]
    fn this_computer_has_no_pages_that_only_work_from_afar() {
        let mut d = Dome { pcs: vec![Lupa { step: Step::Ready, rights: Rights::all(), own: true, ..Default::default() }], ..Default::default() };
        assert_eq!(d.pages().iter().map(|p| p.0).collect::<Vec<_>>(), [Page::Home, Page::Lupa, Page::Settings]);
        d.own = false;
        assert_eq!(d.pages().len(), 6);
    }

    #[test]
    fn a_finished_job_is_told_only_when_nobody_looks_at_it() {
        let end = |n: u64, how: &str| News::Heard(json!({"agent": {"ev": "end", "id": n, "end": how, "text": "private"}}));
        let mut d = Dome { pcs: (0..2).map(|_| Lupa { step: Step::Ready, rights: Rights::all(), awake: true, ..Default::default() }).collect(), ..Default::default() };
        d.choose_pc(1);
        d.choose_pc(0);
        for p in &mut d.pcs { p.hear(end(1, "completed")) }
        assert_eq!(d.pcs.iter().map(|p| p.alerts.len()).collect::<Vec<_>>(), [0, 1], "the computer in view stays quiet");
        d.awake = false;
        for how in ["completed", "failed", "cancelled"] { d.hear(end(1, how)) }
        assert_eq!(d.alerts.iter().map(|a| a.1.as_str()).collect::<Vec<_>>(), ["Lupa is done.", "Lupa could not finish."]);
    }

    #[test]
    fn choices_hold_for_every_computer_and_after_a_restart_but_not_the_clipboard() {
        let own = tempfile::tempdir().unwrap();
        let place = || Dome { pcs: (0..2).map(|_| Lupa { dir: own.path().into(), step: Step::Ready, rights: Rights::all(), live: true, ..Default::default() }).collect(), page: Page::Settings, ..Default::default() };
        let mut rt = Runtime::new(place(), view::view, (1100.0, 900.0), Env { system_dark: true, scale: 1.0 });
        rt.frame(1.0 / 60.0);
        tap(&mut rt, "sound-on");
        tap(&mut rt, "clipboard-on");
        rt.state.choose_mode(2);
        for p in &rt.state.pcs { assert!(p.screen.mute && p.screen.mode == Some(2)) }
        assert_eq!(rt.state.pcs.iter().map(|p| p.screen.clip).collect::<Vec<_>>(), [true, false]);
        let mut again = place();
        again.recall();
        for p in &again.pcs { assert!(p.screen.mute && p.screen.mode == Some(2) && !p.screen.clip) }
        std::fs::write(own.path().join("app.json"), r#"{"mode": 99}"#).unwrap();
        again.recall();
        assert_eq!(again.screen.mode, None, "a mode that is not there");
    }

    #[test]
    fn two_computers_stay_connected_and_show_only_what_they_allow() {
        let (one, two, own) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, b) = (link::tests::server(one.path()), link::tests::server(two.path()));
        let state = Dome { pcs: vec![Lupa { wake: Some(Arc::new(|| {})), dir: own.path().into(), ..Default::default() }], page: Page::Lupa, ..Default::default() };
        let mut rt = Runtime::new(state, view::view, (1100.0, 720.0), Env { system_dark: true, scale: 1.0 });
        rt.state.begin(First::Known(a.paired()));
        until(&mut rt, "the first", |s| s.rights.has(Right::Lupa));
        assert_eq!(rt.state.page(), Page::Lupa);
        tap(&mut rt, "add");
        assert!(rt.state.at == 1 && rt.state.step == Step::Link && rt.state.pages().is_empty());
        rt.state.begin(First::Known(b.paired()));
        until(&mut rt, "the second", |s| s.rights.has(Right::Lupa));
        assert_eq!(link::load(own.path()).len(), 2);
        let guest = b.keys.devices().unwrap().remove(0);
        b.keys.allow(&guest.id, Rights::default()).unwrap();
        until(&mut rt, "fewer rights", |s| !s.rights.has(Right::Lupa));
        assert_eq!(rt.state.pages().iter().map(|p| p.0).collect::<Vec<_>>(), [Page::Home, Page::Screen, Page::Settings], "a page without its right is not shown");
        tap(&mut rt, "pc-0");
        assert_eq!((rt.state.at, rt.state.page()), (0, Page::Lupa));
        write(&mut rt, "delete it");
        until(&mut rt, "the first still answers", |s| s.chat.question.is_some());
        tap(&mut rt, "add");
        tap(&mut rt, "pc-1");
        assert_eq!((rt.state.at, rt.state.pcs.len()), (1, 2), "an unused new computer goes away");
        rt.state.leave();
        assert_eq!(link::load(own.path()).len(), 1);
        rt.state.choose_pc(0);
        rt.state.take(&dome_remote::net::link(&b.dir).unwrap());
        assert_eq!((rt.state.at, rt.state.step.clone()), (1, Step::Link), "a clicked link waits for a yes");
        rt.state.paste();
        assert_eq!((rt.state.at, rt.state.step.clone()), (1, Step::Joining), "a clicked link opens its own place");
    }
}
