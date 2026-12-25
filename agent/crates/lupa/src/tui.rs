use crate::{connect, paper::{self, Paper}, usage};
use dome_core::{front::{COMMANDS, PERIODS, Usage, since}, Ask, End, Event, Front, Offer, Plan, State, Talk};
use ratatui::{Frame, Terminal, backend::CrosstermBackend, buffer::Buffer, crossterm::{cursor, event::{self, DisableBracketedPaste, EnableBracketedPaste, KeyCode, KeyEvent, KeyEventKind, KeyModifiers}, execute, style::Print, terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode, size}},
    layout::{Constraint, Layout, Position, Rect}, style::{Color, Style, Stylize}, text::{Line, Span}, widgets::{Block, BorderType, Clear, Padding, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget, Widget}};
use serde::Deserialize;
use serde_json::{Value, json};
use yudae_client::Client;
use std::{io::Write, path::Path, time::{Duration, Instant}};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines}, net::unix::{OwnedReadHalf, OwnedWriteHalf}};

const INK: Color = Color::Magenta;
const LONGEST: usize = 6;
const FRAME: Duration = Duration::from_millis(33);
const STILL: Duration = Duration::from_millis(100);
const KEYS: [(&str, &str); 7] = [
    ("Enter", "send"), ("Alt+Enter, ^J", "new line"), ("Up, Down", "older requests"), ("PgUp, PgDn", "scroll memory, history and usage"), ("Esc", "stop, or no to a question"), ("^O  ^P", "model, private"), ("^C", "leave"),
];

#[derive(Clone, Copy, PartialEq)]
enum Card { Hello, Help }

#[derive(Debug, PartialEq)]
enum Part { Note(String), Said(String) }

#[derive(Default)]
struct Turn { session: String, id: u64, voice: bool, text: String, parts: Vec<Part>, cut: bool, shown: usize, end: Option<End>, card: Option<Card> }

struct Question { id: u64, q: String, choices: Vec<String>, fill: bool, on: Option<usize>, draft: String }

#[derive(Debug, PartialEq)]
enum Act { Send(Value), Plan(&'static str), Pair(Vec<String>), List, Memory(&'static str, Value), Quit }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Row { id: u64, title: String, text: String, note: String, pinned: bool, editable: bool }

#[derive(Clone, Debug, PartialEq)]
struct Menu { chats: bool, on: usize, find: String }

struct Shelf { tab: &'static str, rows: Vec<Row>, on: usize, edit: Option<u64>, sure: bool, asked: u64, ready: bool, said: String, days: u32, usage: Usage, top: usize }

enum Found { Rows(Vec<Row>), Spent(Usage), Paired(String) }

#[derive(Default)]
struct App {
    session: String, turns: Vec<Turn>, state: Option<State>, question: Option<Question>, input: String, at: usize, back: Option<usize>,
    models: Vec<Offer>, model: Offer, chats: Vec<Talk>, wants: bool, menu: Option<Menu>, plan: Option<Plan>, private: bool, tokens: u64, loaded: bool, error: String, shelf: Option<Shelf>, pick: usize, since: Option<Instant>, asks: u64, seen: (usize, usize), done: usize, part: usize, mark: usize, wide: usize, wipe: bool,
}

fn width(text: &str) -> usize { Span::raw(text).width() }

fn clean(text: &str) -> String { text.replace('\t', "    ").replace('\r', "") }

pub fn wrap(text: &str, room: usize) -> Vec<String> {
    let room = room.max(2);
    let mut out = vec![];
    for line in clean(text).split('\n') {
        let mut row = String::new();
        for word in line.split_inclusive(' ') {
            if !row.is_empty() && width(&row) + width(word.trim_end()) > room { out.push(std::mem::take(&mut row)) }
            for c in word.chars() {
                if c != ' ' && !row.is_empty() && width(&row) + width(c.encode_utf8(&mut [0; 4])) > room { out.push(std::mem::take(&mut row)) }
                row.push(c);
            }
        }
        out.push(row);
    }
    for row in &mut out { row.truncate(row.trim_end().len()) }
    out
}

fn rows(text: &str, at: usize, room: usize) -> (Vec<String>, (usize, usize)) {
    let (mut out, mut spot) = (vec![String::new()], (0, 0));
    for (i, c) in text.char_indices().chain([(text.len(), '\0')]) {
        let wide = width(c.encode_utf8(&mut [0; 4]));
        if c != '\n' && width(out.last().unwrap()) + wide.max(1) > room.max(2) { out.push(String::new()) }
        if i == at { spot = (width(out.last().unwrap()), out.len() - 1) }
        match c { '\0' => {} '\n' => out.push(String::new()), c => out.last_mut().unwrap().push(c) }
    }
    (out, spot)
}

fn ending(end: Option<End>) -> Option<(&'static str, Color)> {
    match end? {
        End::Completed => None,
        End::Cancelled => Some(("stopped", Color::DarkGray)),
        End::Refused => Some(("not done", Color::Yellow)),
        End::Partial => Some(("not finished", Color::Yellow)),
        End::TimedOut => Some(("no answer in time", Color::Red)),
        End::Failed => Some(("failed", Color::Red)),
    }
}

impl Turn {
    fn card(card: Card) -> Self { Turn { card: Some(card), end: Some(End::Completed), ..Default::default() } }

    fn left(&self) -> usize { self.parts.iter().map(|p| if let Part::Said(s) = p { s.chars().count() } else { 0 }).sum::<usize>().saturating_sub(self.shown) }

    fn settled(&self) -> bool { self.end.is_some() && self.left() == 0 }

    fn say(&mut self, text: &str) {
        match self.parts.last_mut() { Some(Part::Said(s)) if !self.cut => s.push_str(text), _ => self.parts.push(Part::Said(text.into())) }
        self.cut = false;
    }

    fn finish(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() || self.parts.iter().any(|p| matches!(p, Part::Said(s) if s.trim() == text)) { return }
        match self.parts.last_mut() { Some(Part::Said(s)) if text.starts_with(s.trim()) => *s = text.into(), _ => self.parts.push(Part::Said(text.into())) }
    }

    fn lines(&self, room: usize) -> Vec<Line<'static>> {
        match self.card { Some(Card::Hello) => return hello(room), Some(Card::Help) => return help(), None => {} }
        let mut out = vec![];
        for (i, row) in wrap(&self.text, room.saturating_sub(2)).into_iter().enumerate().filter(|_| !self.text.is_empty()) {
            out.push(Line::from(vec![Span::raw(if i > 0 { "  " } else if self.voice { "♪ " } else { "› " }).fg(INK), Span::raw(row).bold()]));
        }
        let mut budget = self.shown;
        for part in &self.parts {
            match part {
                Part::Note(note) => out.extend(wrap(note, room.saturating_sub(4)).into_iter().enumerate().map(|(i, row)| Line::from(format!("{}{row}", if i == 0 { "  ● " } else { "    " })).dark_gray())),
                Part::Said(text) => {
                    let all = text.chars().count();
                    let shown: String = text.chars().take(budget).collect();
                    if !shown.trim().is_empty() { out.extend(wrap(shown.trim(), room.saturating_sub(2)).into_iter().map(|row| Line::from(format!("  {row}")))) }
                    if all > budget { return out }
                    budget -= all;
                }
            }
        }
        if let Some((word, ink)) = ending(self.end) { out.push(Line::from(format!("  {word}")).fg(ink)) }
        out
    }
}

fn hello(room: usize) -> Vec<Line<'static>> {
    let mut out = vec![Line::from("╭─────╮").fg(INK), Line::from(vec![Span::raw("│ ▮ ▮ │  ").fg(INK), Span::raw("Lupa").bold()])];
    for (i, row) in wrap("Ask for anything on this desktop, or type / for commands", room.saturating_sub(9)).into_iter().enumerate() {
        out.push(Line::from(vec![Span::raw(if i == 0 { "╰─────╯  " } else { "         " }).fg(INK), Span::raw(row).dark_gray()]));
    }
    out
}

fn help() -> Vec<Line<'static>> {
    let row = |name: String, what: &str| Line::from(vec![Span::raw(format!("  {name:<16}")).fg(INK), Span::raw(what.to_string())]);
    COMMANDS.iter().map(|c| row(format!("/{}", c.0), c.1)).chain([Line::default()]).chain(KEYS.iter().map(|k| row(k.0.into(), k.1))).collect()
}

fn solid(line: &Line) -> usize { line.spans.iter().flat_map(|s| s.content.chars()).filter(|c| !c.is_whitespace()).count() }

impl App {
    fn fresh(private: bool) -> Self { App { private, turns: vec![Turn::card(Card::Hello)], ..Default::default() } }

    fn behind(&self) -> bool { self.turns[self.done.min(self.turns.len())..].iter().any(|t| t.left() > 0) }

    fn step(&mut self) { for t in &mut self.turns { let left = t.left(); t.shown += left.div_ceil(8).max(3).min(left) } }

    fn busy(&self) -> bool { self.turns.iter().any(|t| t.end.is_none()) }

    fn open(&mut self) -> Option<&mut Turn> { self.turns.iter_mut().find(|t| t.end.is_none()) }

    fn note(&mut self, text: String) { if let Some(t) = self.open() && !text.is_empty() && text != "say" && !matches!(t.parts.iter().rev().find(|p| matches!(p, Part::Note(_))), Some(Part::Note(n)) if *n == text) { t.parts.push(Part::Note(text)) } }

    fn lost(&mut self, end: End) {
        self.settle();
        self.state = None;
        for t in self.turns.iter_mut().filter(|t| t.end.is_none()) { t.end = Some(end) }
    }

    fn settle(&mut self) {
        if let Some(q) = self.question.take() && q.fill { self.write(q.draft) }
    }

    fn write(&mut self, text: String) { self.at = text.len(); self.input = text }

    fn apply(&mut self, e: Event) {
        match e {
            Event::Session { session, turns } => {
                for t in turns {
                    let (new, seen) = (Turn { session: session.clone(), id: t.id, voice: t.from == Front::Voice, text: t.text, shown: usize::MAX, end: t.end, parts: if t.reply.trim().is_empty() { vec![] } else { vec![Part::Said(t.reply)] }, ..Default::default() }, self.turns.iter().position(|o| o.session == session && o.id == t.id));
                    match seen { None => self.turns.push(new), Some(i) if i > self.done || i == self.done && self.part == 0 => self.turns[i] = new, Some(_) => {} }
                }
                self.session = session;
            }
            Event::Ask { id, from, text } => {
                self.error.clear();
                if !self.busy() { self.since = Some(Instant::now()) }
                self.turns.push(Turn { session: self.session.clone(), id, voice: from == Front::Voice, text, ..Default::default() });
            }
            Event::Reply { text, done, .. } => if let Some(t) = self.open() { if done { t.finish(&text); t.cut = true } else { t.say(&text) } },
            Event::Status { text } | Event::Show { text, .. } => self.note(text),
            Event::Job { text, .. } => self.note(text),
            Event::End { id, end, text } => {
                let session = self.session.clone();
                if let Some(t) = self.turns.iter_mut().find(|t| t.session == session && t.id == id) {
                    if end != End::Cancelled { t.finish(&text) }
                    t.end = Some(end);
                }
            }
            Event::Confirm { id, q, choices, fill, .. } => {
                self.settle();
                self.close();
                self.menu = None;
                let draft = if fill { std::mem::take(&mut self.input) } else { String::new() };
                if fill { self.at = 0 }
                let choices = if fill { vec![] } else if choices.is_empty() { vec!["Yes".into(), "No".into()] } else { choices.into_iter().map(|c| c.label).collect() };
                self.question = Some(Question { id, q, on: None, fill, draft, choices });
            }
            Event::Answered { id, yes, text } => if self.question.as_ref().is_some_and(|q| q.id == id) {
                let q = self.question.as_ref().unwrap().q.clone();
                self.settle();
                self.note(format!("{q} {}", if !yes { "No" } else if text.is_empty() { "Yes" } else { &text }));
            },
            Event::Models { now, loaded, plan } => (self.model, self.loaded, self.plan) = (now, loaded, Some(plan)),
            Event::Offers { list } => self.models = list,
            Event::Logins { .. } => {}
            Event::Chats { list } => {
                self.chats = list;
                if std::mem::take(&mut self.wants) { if self.chats.is_empty() { self.error = "No earlier chats".into() } else { self.menu = Some(Menu { chats: true, on: 0, find: String::new() }) } }
            }
            Event::Open { url } => self.turns.push(Turn { parts: vec![Part::Said(format!("Sign in to ChatGPT in the browser. If it did not open:\n{url}"))], shown: usize::MAX, end: Some(End::Completed), ..Default::default() }),
            Event::Usage { today, .. } => self.tokens = today.total(),
            Event::State { s } => { self.state = Some(s); if s == State::Acting && let Some(t) = self.open() { t.cut = true } }
            Event::Error { text } => self.error = text,
            Event::Window { .. } => {}
        }
    }

    fn close(&mut self) { if self.shelf.take().is_some() { self.write(String::new()) } }

    fn list(&mut self) -> Option<Act> {
        self.asks += 1;
        let asks = self.asks;
        let s = self.shelf.as_mut()?;
        (s.asked, s.sure) = (asks, false);
        Some(Act::List)
    }

    fn browse(&mut self, tab: &'static str, query: &str) -> Option<Act> {
        self.shelf = Some(Shelf { tab, rows: vec![], on: 0, edit: None, sure: false, asked: 0, ready: false, said: String::new(), days: 7, usage: Usage::default(), top: 0 });
        self.write(if tab == "usage" { String::new() } else { query.into() });
        self.list()
    }

    fn fill(&mut self, asked: u64, got: Result<Found, String>) {
        if let Ok(Found::Paired(text)) = got { self.turns.push(Turn { parts: vec![Part::Said(text)], shown: usize::MAX, end: Some(End::Completed), ..Default::default() }); return }
        let Some(s) = self.shelf.as_mut().filter(|s| s.asked == asked) else { return };
        s.ready = true;
        match got { Ok(Found::Spent(u)) => { s.usage = u; s.said.clear() } Ok(Found::Rows(rows)) => { s.on = s.on.min(rows.len().saturating_sub(1)); s.rows = rows; s.said.clear() } Ok(Found::Paired(_)) => {} Err(e) => s.said = e }
    }

    fn matches(&self) -> Vec<(&'static str, &'static str)> {
        if self.shelf.is_some() || self.question.is_some() { return vec![] }
        let Some(word) = self.input.strip_prefix('/').filter(|w| !w.contains(char::is_whitespace)) else { return vec![] };
        COMMANDS.into_iter().filter(|c| c.0.starts_with(word)).collect()
    }

    fn command(&mut self, text: &str) -> Option<Option<Act>> {
        let (word, rest) = text.strip_prefix('/')?.split_once(char::is_whitespace).unwrap_or((&text[1..], ""));
        let (name, rest) = (COMMANDS.iter().find(|c| c.0 == word)?.0, rest.trim());
        self.write(String::new());
        self.pick = 0;
        self.error.clear();
        Some(match name {
            "help" => { self.turns.push(Turn::card(Card::Help)); None }
            "new" => { self.lost(End::Cancelled); self.turns.push(Turn::card(Card::Hello)); Some(Act::Send(json!({"new": true}))) }
            "resume" => { self.wants = true; Some(Act::Send(json!({"chats": true}))) }
            "memory" | "history" | "jobs" | "usage" => self.browse(name, rest),
            "model" if !rest.is_empty() => Some(Act::Send(json!({"model": rest}))),
            "model" => { self.choose(); None }
            "load" => Some(Act::Send(json!({"load": if rest.is_empty() { &self.model.id } else { rest }}))),
            "unload" => Some(Act::Send(json!({"load": null}))),
            "login" | "logout" | "plan" if self.plan == Some(Plan::Off) => { self.error = "Only local models are used here".into(); None }
            "login" => Some(Act::Plan("in")),
            "logout" => Some(Act::Plan("out")),
            "plan" => Some(Act::Plan("usage")),
            "pair" => Some(Act::Pair(rest.split_whitespace().map(String::from).collect())),
            "private" => { self.private = !self.private; None }
            "stop" => Some(Act::Send(json!({"stop": true}))),
            "clear" => { self.turns.retain(|t| t.end.is_none()); (self.done, self.part, self.mark, self.wipe) = (0, 0, 0, true); None }
            _ => Some(Act::Quit),
        })
    }

    fn choose(&mut self) { if !self.models.is_empty() { self.menu = Some(Menu { chats: false, on: self.models.iter().position(|m| m.id == self.model.id).unwrap_or(0), find: String::new() }) } }

    fn menued(&self, m: &Menu) -> Vec<(String, String)> {
        let rows: Vec<(String, String)> = if m.chats { self.chats.iter().map(|t| (t.session.clone(), format!("{}  {}", t.title, since(t.at)))).collect() }
            else { self.models.iter().map(|o| (o.id.clone(), format!("{} {}  {}", if o.id == self.model.id { "●" } else { " " }, o.name, o.from))).collect() };
        rows.into_iter().filter(|r| r.1.to_lowercase().contains(&m.find.to_lowercase())).collect()
    }

    fn shelved(&mut self, k: KeyEvent, ctrl: bool) -> Option<Option<Act>> {
        let s = self.shelf.as_mut()?;
        if s.tab == "usage" {
            let on = PERIODS.iter().position(|p| p.0 == s.days).unwrap_or(0);
            let next = match k.code { KeyCode::Left | KeyCode::BackTab => on + PERIODS.len() - 1, KeyCode::Right | KeyCode::Tab => on + 1, KeyCode::Up => { self.roll(true, 1); return Some(None) } KeyCode::Down => { self.roll(false, 1); return Some(None) } KeyCode::Esc => { self.close(); return Some(None) } _ => return Some(None) };
            (s.days, s.top) = (PERIODS[next % PERIODS.len()].0, 0);
            return Some(self.list());
        }
        let sure = std::mem::take(&mut s.sure);
        let row = s.rows.get(s.on).cloned();
        Some(match k.code {
            KeyCode::Esc if s.edit.take().is_some() => { self.write(String::new()); self.list() }
            KeyCode::Esc => { self.close(); None }
            KeyCode::Enter => {
                if let Some(id) = s.edit.take() {
                    let text = self.input.trim().to_string();
                    self.write(String::new());
                    return Some(if text.is_empty() { self.list() } else { Some(Act::Memory("correct", json!({"id": id, "text": text}))) });
                }
                if s.tab == "history" && let Some(r) = row { self.shelf = None; self.write(r.title) }
                None
            }
            _ if s.edit.is_some() => return None,
            KeyCode::Up => { s.on = s.on.saturating_sub(1); None }
            KeyCode::Down => { s.on = (s.on + 1).min(s.rows.len().saturating_sub(1)); None }
            KeyCode::Char('k') if ctrl && s.tab == "jobs" => None,
            KeyCode::Char('k') if ctrl => row.map(|r| Act::Memory("pin", json!({"id": r.id, "pinned": !r.pinned}))),
            KeyCode::Char('r') if ctrl => { if let Some(r) = row.filter(|r| r.editable) { s.edit = Some(r.id); self.write(r.text) } None }
            KeyCode::Char('x') if ctrl => { if sure { return Some(row.map(|r| Act::Memory("forget", json!({"ids": [r.id]})))) } s.sure = row.is_some(); None }
            KeyCode::Char('o' | 'p' | 'j' | 'k' | 'x') if ctrl => None,
            _ => {
                let before = self.input.clone();
                let _ = self.typing(k, ctrl, None);
                if self.input == before { None } else { if let Some(s) = &mut self.shelf { s.on = 0 } self.list() }
            }
        })
    }

    fn answer(&mut self, said: Option<String>) -> Option<Act> {
        let id = self.question.as_ref()?.id;
        Some(Act::Send(json!({"confirm": {"id": id, "yes": said.is_some(), "text": said.unwrap_or_default()}})))
    }

    fn insert(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
        self.input.insert_str(self.at, &text);
        self.at += text.len();
    }

    fn hop(&self, forward: bool) -> usize {
        if forward { self.input[self.at..].chars().next().map_or(self.at, |c| self.at + c.len_utf8()) } else { self.input[..self.at].char_indices().next_back().map_or(0, |(i, _)| i) }
    }

    fn word(&self) -> usize { self.input[..self.at].trim_end().rfind(char::is_whitespace).map_or(0, |i| i + self.input[i..].chars().next().map_or(1, char::len_utf8)) }

    fn cut(&mut self, from: usize, to: usize) { self.input.replace_range(from..to, ""); self.at = from }

    fn recall(&mut self, older: bool) {
        let said: Vec<&str> = self.turns.iter().map(|t| t.text.as_str()).filter(|t| !t.is_empty()).collect();
        let next = match (self.back, older) { (None, true) => said.len().checked_sub(1), (Some(i), true) => Some(i.saturating_sub(1)), (Some(i), false) if i + 1 < said.len() => Some(i + 1), _ => None };
        if next.is_none() && self.back.is_none() { return }
        let text = next.map_or(String::new(), |i| said[i].to_string());
        self.back = next;
        self.write(text);
    }

    fn roll(&mut self, up: bool, by: usize) {
        let last = self.seen.0.saturating_sub(self.seen.1);
        let go = |now: usize, by: usize, last: usize| if up { now.saturating_sub(by) } else { now.saturating_add(by).min(last) };
        match &mut self.shelf {
            Some(s) if s.tab == "usage" => s.top = go(s.top.min(last), by, last),
            Some(s) if s.edit.is_none() => (s.sure, s.on) = (false, go(s.on, by.div_ceil(3), s.rows.len().saturating_sub(1))),
            _ => {}
        }
    }

    fn key(&mut self, k: KeyEvent, cwd: Option<&Path>) -> Option<Act> {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('c' | 'd') if ctrl => return Some(Act::Quit),
            KeyCode::PageUp | KeyCode::PageDown => { self.roll(k.code == KeyCode::PageUp, self.seen.1.saturating_sub(2).max(1)); return None }
            KeyCode::Home | KeyCode::End if ctrl => { self.roll(k.code == KeyCode::Home, usize::MAX); return None }
            _ => {}
        }
        if let Some(mut m) = self.menu.take() {
            let rows = self.menued(&m);
            let count = rows.len().max(1);
            match k.code {
                KeyCode::Up => m.on = (m.on + count - 1) % count,
                KeyCode::Down => m.on = (m.on + 1) % count,
                KeyCode::Enter => {
                    let (id, _) = rows.get(m.on)?;
                    if !m.chats { return Some(Act::Send(json!({"model": id}))) }
                    self.lost(End::Cancelled);
                    self.turns.clear();
                    (self.done, self.part, self.mark, self.wipe, self.session) = (0, 0, 0, true, String::new());
                    return Some(Act::Send(json!({"resume": id})))
                }
                KeyCode::Esc => return None,
                KeyCode::Char('o') if ctrl => return None,
                KeyCode::Char(c) if !ctrl => { m.find.push(c); m.on = 0 }
                KeyCode::Backspace => { m.find.pop(); m.on = 0 }
                _ => {}
            }
            self.menu = Some(m);
            return None;
        }
        if k.code == KeyCode::Esc && self.question.is_some() { return self.answer(None) }
        if let Some(q) = self.question.as_mut().filter(|q| !q.fill) {
            let count = q.choices.len();
            match k.code {
                KeyCode::Left | KeyCode::Up | KeyCode::BackTab => q.on = Some(q.on.map_or(count - 1, |i| (i + count - 1) % count)),
                KeyCode::Right | KeyCode::Down | KeyCode::Tab => q.on = Some(q.on.map_or(0, |i| (i + 1) % count)),
                KeyCode::Enter => {
                    let label = q.choices[q.on?].clone();
                    let said = match label.as_str() { "Yes" if q.choices[1..] == ["No"] => Some(String::new()), "No" if q.choices[..] == ["Yes", "No"] => None, _ => Some(label) };
                    return self.answer(said);
                }
                _ => {}
            }
            return None;
        }
        if let Some(done) = self.shelved(k, ctrl) { return done }
        let found = self.matches();
        if !found.is_empty() {
            let on = self.pick.min(found.len() - 1);
            match k.code {
                KeyCode::Up => { self.pick = (on + found.len() - 1) % found.len(); return None }
                KeyCode::Down => { self.pick = (on + 1) % found.len(); return None }
                KeyCode::Tab => { self.pick = 0; self.write(format!("/{} ", found[on].0)); return None }
                KeyCode::Enter => return self.command(&format!("/{}", found[on].0)).flatten(),
                _ => {}
            }
        }
        self.pick = 0;
        self.typing(k, ctrl, cwd)
    }

    fn typing(&mut self, k: KeyEvent, ctrl: bool, cwd: Option<&Path>) -> Option<Act> {
        match k.code {
            KeyCode::Char('j') if ctrl => self.insert("\n"),
            KeyCode::Enter if k.modifiers.intersects(KeyModifiers::ALT | KeyModifiers::SHIFT) => self.insert("\n"),
            KeyCode::Enter => {
                let text = self.input.trim().to_string();
                if text.is_empty() { return None }
                if self.question.is_some() { return self.answer(Some(text)) }
                if let Some(done) = self.command(&text) { return done }
                self.write(String::new());
                self.back = None;
                return Some(Act::Send(json!({"ask": Ask { text, from: Front::Cli, cwd: cwd.map(Path::to_path_buf), local: self.private }})));
            }
            KeyCode::Esc if self.busy() => return Some(Act::Send(json!({"stop": true}))),
            KeyCode::Esc => { self.back = None; self.write(String::new()) }
            KeyCode::Char('o') if ctrl => self.choose(),
            KeyCode::Char('p') if ctrl => self.private = !self.private,
            KeyCode::Char('a') if ctrl => self.at = 0,
            KeyCode::Char('e') if ctrl => self.at = self.input.len(),
            KeyCode::Char('u') if ctrl => self.cut(0, self.at),
            KeyCode::Char('w') if ctrl => self.cut(self.word(), self.at),
            KeyCode::Char(c) if !ctrl => self.insert(c.encode_utf8(&mut [0; 4])),
            KeyCode::Backspace => self.cut(self.hop(false), self.at),
            KeyCode::Delete => { let to = self.hop(true); self.cut(self.at, to) }
            KeyCode::Left => self.at = self.hop(false),
            KeyCode::Right => self.at = self.hop(true),
            KeyCode::Home => self.at = 0,
            KeyCode::End => self.at = self.input.len(),
            KeyCode::Up if self.question.is_none() && self.shelf.is_none() => self.recall(true),
            KeyCode::Down if self.question.is_none() && self.shelf.is_none() => self.recall(false),
            _ => {}
        }
        None
    }

    fn face(&self) -> (&'static str, &'static str, Color) {
        if self.question.is_some() { return ("▪ ▮", "Waiting for you", Color::Yellow) }
        if !self.busy() {
            return match self.turns.last().and_then(|t| t.end) {
                Some(End::Failed | End::TimedOut) => ("╱ ╲", "That didn't work", Color::Red),
                _ => ("▮ ▮", "Ready", INK),
            };
        }
        match self.state { Some(State::Looking) => ("▮ ▮", "Looking", INK), Some(State::Acting) => ("▬ ▬", "Working", INK), _ => ("▀ ▀", "Thinking", INK) }
    }

    fn shelving(&self, s: &Shelf, room: usize) -> (Vec<Line<'static>>, (usize, usize)) {
        let (mut out, mut spot) = (vec![], (0, 0));
        for (i, r) in s.rows.iter().enumerate() {
            let from = out.len();
            for (n, row) in wrap(&r.title, room.saturating_sub(2)).into_iter().take(2).enumerate() {
                let line = Line::from(format!("{}{row}", if n > 0 { "  " } else if i == s.on { "› " } else if r.pinned { "● " } else { "  " })).bold();
                out.push(if i == s.on { line.fg(INK) } else { line });
            }
            if r.text != r.title { out.extend(wrap(&r.text, room.saturating_sub(2)).into_iter().filter(|row| !row.is_empty()).take(if i == s.on { 12 } else { 2 }).map(|row| Line::from(format!("  {row}")))) }
            out.extend(wrap(&format!("{}{}", if r.pinned { "kept, " } else { "" }, r.note), room.saturating_sub(2)).into_iter().map(|row| Line::from(format!("  {row}")).dark_gray()));
            if i == s.on { spot = (from, out.len()) }
            out.push(Line::default());
        }
        if s.rows.is_empty() { out.push(Line::from(if !s.said.is_empty() { format!("  {}", clean(&s.said)) } else if s.ready { "  Nothing here yet".into() } else { "  Looking".into() }).dark_gray()) }
        (out, spot)
    }

    fn choices(&self) -> Option<(String, Vec<String>, usize)> {
        if let Some(m) = &self.menu {
            let rows = self.menued(m).into_iter().map(|r| r.1).collect();
            return Some((if !m.find.is_empty() { format!(" {} ", m.find) } else if m.chats { " Earlier chats, type to search ".into() } else { " Model, type to search ".into() }, rows, m.on))
        }
        let found = self.matches();
        (!found.is_empty()).then(|| (" Commands ".to_string(), found.iter().map(|c| format!("/{:<9}{}", c.0, c.1)).collect(), self.pick.min(found.len() - 1)))
    }

    fn popup(&self, buf: &mut Buffer, above: Rect) {
        let Some((title, rows, on)) = self.choices() else { return };
        let area = buf.area;
        let wide = (rows.iter().map(|r| width(r)).max().unwrap_or(0) as u16 + 4).max(12).min(area.width);
        let high = (rows.len() as u16 + 2).min(above.y.max(3)).min(area.height);
        let spot = Rect { x: area.x, y: above.y.saturating_sub(high), width: wide, height: high };
        let from = (on + 1).saturating_sub(high.saturating_sub(2) as usize);
        let list: Vec<Line> = rows.into_iter().enumerate().skip(from).map(|(i, r)| { let row = Line::from(format!(" {r} ")); if i == on { row.reversed() } else { row } }).collect();
        Clear.render(spot, buf);
        Paragraph::new(list).block(Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(INK)).title(title)).render(spot, buf);
    }

    fn asking(&self, room: usize) -> Vec<Line<'static>> {
        let Some(q) = &self.question else { return vec![] };
        let mut out: Vec<Line> = wrap(&q.q, room).into_iter().map(|row| Line::from(row).bold()).collect();
        let mut row: Vec<Span> = vec![];
        for (i, label) in q.choices.iter().enumerate() {
            let label = format!(" {} ", clean(label).replace('\n', " "));
            if !row.is_empty() && row.iter().map(Span::width).sum::<usize>() + width(&label) > room { out.push(Line::from(std::mem::take(&mut row))) }
            row.push(if q.on == Some(i) { Span::raw(label).style(Style::new().fg(Color::Black).bg(INK)) } else { Span::raw(label).reversed() });
            row.push(Span::raw(" "));
        }
        if !row.is_empty() { out.push(Line::from(row)) }
        out
    }

    fn tall(&self, wide: u16) -> u16 {
        let room = wide.saturating_sub(4) as usize;
        let ask = self.asking(room).len() as u16;
        rows(&self.input, self.at, room.saturating_sub(1)).0.len().min(LONGEST) as u16 + 3 + if ask > 0 { ask + 2 } else { 0 }
    }

    fn page(&mut self, wide: u16, high: u16, floor: usize) -> (Vec<paper::Row>, Buffer, Option<Position>) {
        let inner = wide.saturating_sub(2) as usize;
        let dock = self.tall(wide).min(high) as usize;
        let gap = usize::from(high as usize > dock + 1);
        let room = high as usize - dock - gap;
        let turns: Vec<_> = self.turns.iter().enumerate().skip(self.done).map(|(i, t)| {
            let mut lines = if i > 0 { vec![Line::default()] } else { vec![] };
            lines.extend(t.lines(inner));
            (lines, t.settled())
        }).collect();
        if self.wide != inner {
            let mut sum = 0;
            if self.part > 0 { self.part = turns.first().map_or(0, |(lines, _)| lines.iter().take_while(|l| { sum += solid(l); sum <= self.mark }).count()) }
            self.wide = inner;
        }
        let live: usize = turns.iter().map(|t| t.0.len()).sum::<usize>() - self.part;
        let (mut over, mut moving, mut past, mut rest) = (live.saturating_sub(room), true, vec![], vec![]);
        for (lines, settled) in turns {
            let (all, from) = (lines.len(), if moving { self.part.min(lines.len()) } else { 0 });
            let go = if moving { over.min((all - usize::from(!settled)).saturating_sub(from)) } else { 0 };
            let mut lines = lines.into_iter().skip(from);
            for line in lines.by_ref().take(go) { self.mark += solid(&line); past.push(line) }
            rest.extend(lines);
            over -= go;
            if !moving { continue }
            if settled && from + go == all { (self.done, self.part, self.mark) = (self.done + 1, 0, 0) } else { (self.part, moving) = (from + go, false) }
        }
        rest.drain(..rest.len().saturating_sub(room));
        let list = self.choices().map_or(0, |c| c.1.len() + 2).min(room);
        let all = (rest.len().max(list) + gap + dock).max(floor.saturating_sub(past.len())).min(high as usize) as u16;
        let mut buf = Buffer::empty(Rect::new(0, 0, wide, all));
        Paragraph::new(rest).render(Rect::new(1.min(wide), 0, inner as u16, all - dock as u16), &mut buf);
        let spot = self.base(&mut buf, Rect::new(0, all - dock as u16, wide, dock as u16));
        (paper::sheet(past, wide), buf, spot)
    }

    fn leave(&mut self, paper: &mut Paper, wide: u16) -> String {
        let inner = wide.saturating_sub(2) as usize;
        let mut rest = vec![];
        for (i, t) in self.turns.iter_mut().enumerate().skip(self.done) {
            t.shown = usize::MAX;
            if i > 0 { rest.push(Line::default()) }
            rest.extend(t.lines(inner));
        }
        let past = paper::sheet(rest.into_iter().skip(self.part).collect(), wide);
        paper.write(past, vec![paper::Row::default()], Some((0, 0)))
    }

    fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        let below = self.tall(area.width).min(area.height);
        let [talk, base] = Layout::vertical([Constraint::Min(0), Constraint::Length(below)]).areas(area);
        let inner = talk.width.saturating_sub(2) as usize;
        let Some(s) = &self.shelf else { return };
        let (lines, (from, to)) = if s.tab == "usage" && s.ready && s.said.is_empty() { (usage::lines(&s.usage, s.days, inner), (s.top, s.top)) } else { self.shelving(s, inner) };
        let high = talk.height as usize;
        let last = lines.len().saturating_sub(high);
        let top = if s.tab == "usage" { from } else { to.saturating_sub(high).min(from) }.min(last);
        self.seen = (lines.len(), high);
        let shown: Vec<Line> = lines.into_iter().skip(top).take(high).collect();
        f.render_widget(Paragraph::new(shown), Rect { x: talk.x + 1, width: inner as u16, ..talk });
        if last > 0 {
            let mut bar = ScrollbarState::new(last + 1).position(top).viewport_content_length(high);
            Scrollbar::new(ScrollbarOrientation::VerticalRight).begin_symbol(None).end_symbol(None).track_symbol(None).thumb_symbol("▐").thumb_style(Style::new().fg(Color::DarkGray)).render(talk, f.buffer_mut(), &mut bar);
        }
        if let Some(spot) = self.base(f.buffer_mut(), base) { f.set_cursor_position(spot) }
    }

    fn base(&self, buf: &mut Buffer, area: Rect) -> Option<Position> {
        let room = area.width.saturating_sub(4) as usize;
        let ask = self.asking(room);
        let (typed, spot) = rows(&self.input, self.at, room.saturating_sub(1));
        let tall = typed.len().min(LONGEST);
        let [question, field, foot] = Layout::vertical([Constraint::Length(if ask.is_empty() { 0 } else { ask.len() as u16 + 2 }), Constraint::Length(tall as u16 + 2), Constraint::Length(1)]).areas(area);
        let frame = |ink| Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(ink));
        if !ask.is_empty() { Paragraph::new(ask).block(frame(Color::Yellow).padding(Padding::horizontal(1))).render(question, buf) }

        let (face, word, ink) = self.face();
        let secs = self.since.filter(|_| self.busy() && self.question.is_none()).map_or(0, |t| t.elapsed().as_secs());
        let mut title = if secs > 0 { format!(" {face} {word} {secs}s ") } else { format!(" {face} {word} ") };
        if let Some(s) = &self.shelf { title = if s.edit.is_some() { " Correct it ".into() } else { format!(" {} ", match s.tab { "memory" => "Memory", "history" => "History", "jobs" => "Planned", _ => "Usage" }) } }
        let picks = self.question.as_ref().is_some_and(|q| !q.fill);
        let from = (spot.1 + 1).saturating_sub(tall);
        let body: Vec<Line> = if self.input.is_empty() { vec![Line::from(if picks { "Arrows to choose, Enter to answer, Esc for no" } else if self.question.is_some() { "Type the answer" } else if let Some(s) = &self.shelf { if s.tab == "usage" { "Left and Right change the time" } else { "Type to search" } } else { "Ask Lupa" }).dark_gray()] }
            else { typed.into_iter().skip(from).take(tall).map(Line::from).collect() };
        Paragraph::new(body).block(frame(if picks { Color::DarkGray } else { ink }).padding(Padding::horizontal(1)).title(Line::from(title).fg(ink).bold())).render(field, buf);

        let mut left = vec![Span::raw(format!(" {}", self.model.name)).fg(INK)];
        if self.private { left.push(Span::raw("  private").fg(Color::Yellow)) } else if self.model.local { left.push(Span::raw(if self.loaded { "  local, loaded" } else { "  local" }).dark_gray()) }
        match self.plan { Some(Plan::In) => left.push(Span::raw("  ChatGPT plan").dark_gray()), Some(Plan::Waiting) => left.push(Span::raw("  waiting for ChatGPT, /logout to cancel").fg(Color::Yellow)), _ => {} }
        if self.tokens > 0 { left.push(Span::raw(format!("  {} tokens today", self.tokens)).dark_gray()) }
        if let Some(s) = &self.shelf {
            let words = if s.sure { "^X again to forget it for good" } else if s.edit.is_some() { "Enter save  Esc back" } else { match s.tab { "memory" => "^K keep  ^R correct  ^X forget  Esc close", "history" => "Enter ask again  ^K keep  ^X forget  Esc close", "jobs" => "^X remove  Esc close", _ => "Up/Down scroll  Esc close" } };
            left = vec![Span::raw(format!(" {words}")).fg(if s.sure { Color::Red } else { Color::DarkGray })];
            if !s.said.is_empty() && !s.rows.is_empty() { left.push(Span::raw(format!("  {}", s.said)).red()) }
        }
        let foot_line = if self.error.is_empty() { Line::from(left) } else { Line::from(format!(" {}", clean(&self.error).replace('\n', " "))).red() };
        let keys = Line::from(if self.shelf.is_some() { "" } else if self.busy() { "Esc stop  ^C quit " } else { "/ commands  ^C quit " }).dark_gray();
        if foot_line.width() + keys.width() < foot.width as usize { Paragraph::new(keys).right_aligned().render(foot, buf) }
        Paragraph::new(foot_line).render(foot, buf);

        self.popup(buf, field);
        if picks || self.menu.is_some() || self.shelf.as_ref().is_some_and(|s| s.tab == "usage") { return None }
        Some(Position::new((field.x + 2 + spot.0 as u16).min(field.right().saturating_sub(2)), field.y + 1 + (spot.1 - from) as u16))
    }
}

struct Link { lines: Lines<BufReader<OwnedReadHalf>>, out: OwnedWriteHalf }

impl Link {
    async fn open(sock: &Path) -> anyhow::Result<Self> {
        let (r, out) = connect(sock).await?.into_split();
        let mut link = Link { lines: BufReader::new(r).lines(), out };
        link.send(&json!({"sub": true})).await?;
        Ok(link)
    }

    async fn send(&mut self, v: &Value) -> anyhow::Result<()> { Ok(self.out.write_all(format!("{v}\n").as_bytes()).await?) }
}

async fn hear(link: &mut Option<Link>) -> Option<String> {
    match link { Some(l) => l.lines.next_line().await.ok().flatten(), None => std::future::pending().await }
}

async fn deliver(sock: &Path, link: &mut Option<Link>, v: &Value) -> anyhow::Result<()> {
    if let Some(l) = link && l.send(v).await.is_ok() { return Ok(()) }
    *link = None;
    if v.get("stop").is_some() || v.get("confirm").is_some() { return Ok(()) }
    let mut fresh = Link::open(sock).await?;
    fresh.send(v).await?;
    *link = Some(fresh);
    Ok(())
}

async fn list(desk: &Client, tab: &str, query: &str, days: u32) -> Result<Found, String> {
    if tab == "usage" {
        let v = desk.internal("lupa", "usage", &json!({"days": days})).await.map_err(|e| e.to_string())?;
        return serde_json::from_value(v).map(Found::Spent).map_err(|e| e.to_string());
    }
    let v = desk.internal("lupa", "shelf", &json!({"tab": tab, "query": query})).await.map_err(|e| e.to_string())?;
    serde_json::from_value(v["rows"].clone()).map(Found::Rows).map_err(|e| e.to_string())
}

fn show(app: &mut App, paper: &mut Paper, wide: u16, high: u16) -> String {
    let mut out = if std::mem::take(&mut app.wipe) { paper.clear().to_string() } else { String::new() };
    let (past, buf, spot) = app.page(wide, high, paper.floor());
    out.push_str(&paper.write(past, paper::rows(&buf), spot.map(|p| (p.x as usize, p.y as usize))));
    out
}

fn print(text: &str) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.flush()
}

async fn drive(sock: &Path, link: Link, private: bool) -> anyhow::Result<()> {
    let (mut wide, mut high) = size()?;
    let (x, y) = cursor::position().unwrap_or((0, high.saturating_sub(1)));
    if x > 0 { print("\r\n")? }
    let mut paper = Paper::new((y as usize + usize::from(x > 0)).min(high.saturating_sub(1) as usize), high as usize);
    let mut full = None;
    let (tx, mut keys) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || while let Ok(e) = event::read() { if tx.send(e).is_err() { break } });
    let (found, mut lists) = tokio::sync::mpsc::unbounded_channel();
    let desk = Client::new(dome_core::runtime_dir().with_file_name("yudaemond.sock"));
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut frame = tokio::time::interval(FRAME);
    frame.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut moved: Option<tokio::time::Instant> = None;
    let cwd = std::env::current_dir().ok();
    let (mut app, mut link) = (App::fresh(private), Some(link));
    loop {
        if app.shelf.is_some() {
            if full.is_none() {
                execute!(std::io::stdout(), EnterAlternateScreen, Print("\x1b[?1007h"))?;
                full = Some(Terminal::new(CrosstermBackend::new(std::io::stdout()))?);
            }
            if let Some(term) = &mut full { term.draw(|f| app.draw(f))?; }
        } else {
            if full.take().is_some() { execute!(std::io::stdout(), LeaveAlternateScreen)? }
            if moved.is_none() { print(&show(&mut app, &mut paper, wide, high))? }
        }
        let mut act = None;
        tokio::select! {
            key = keys.recv() => match key {
                None => return Ok(()),
                Some(event::Event::Paste(text)) => if app.menu.is_none() && app.question.as_ref().is_none_or(|q| q.fill) {
                    app.insert(&text);
                    if app.shelf.as_ref().is_some_and(|s| s.edit.is_none()) { act = app.list() }
                },
                Some(event::Event::Key(k)) if k.kind != KeyEventKind::Release => act = app.key(k, cwd.as_deref()),
                Some(event::Event::Resize(..)) => moved = Some(tokio::time::Instant::now() + STILL),
                Some(_) => {}
            },
            Some((asked, got)) = lists.recv() => app.fill(asked, got),
            _ = tick.tick(), if app.busy() => {}
            _ = frame.tick(), if app.behind() => app.step(),
            _ = async { tokio::time::sleep_until(moved.unwrap()).await }, if moved.is_some() => {
                moved = None;
                (wide, high) = size()?;
                paper.resize(wide as usize, high as usize);
            }
            line = hear(&mut link) => match line {
                Some(l) => if let Ok(e) = serde_json::from_str(&l) { app.apply(e) },
                None => { link = None; app.lost(End::Failed) }
            },
        }
        match act {
            None => {}
            Some(Act::Quit) => {
                if full.take().is_some() { execute!(std::io::stdout(), LeaveAlternateScreen)? }
                return Ok(print(&app.leave(&mut paper, wide))?);
            }
            Some(Act::Send(v)) => if let Err(e) = deliver(sock, &mut link, &v).await {
                app.error = e.to_string();
                if let Some(text) = v["ask"]["text"].as_str() { app.write(text.into()) }
            },
            Some(Act::Pair(args)) => {
                let found = found.clone();
                tokio::spawn(async move { let _ = found.send((0, Ok(Found::Paired(crate::pair(&args).await.unwrap_or_else(|e| e.to_string()))))); });
            }
            Some(Act::Plan(what)) => {
                if let Err(e) = desk.internal("lupa", "plan", &json!({"do": what})).await { app.error = e.to_string() }
                if link.is_none() && what != "usage" { link = Link::open(sock).await.ok() }
            }
            Some(act) => if let Some(s) = &app.shelf {
                let (tab, days, query, asked, desk, found) = (s.tab, s.days, app.input.clone(), s.asked, desk.clone(), found.clone());
                tokio::spawn(async move {
                    let done = match act {
                        Act::Memory("forget", args) if tab == "jobs" => desk.internal("lupa", "jobDrop", &json!({"id": args["ids"][0]})).await.map(|_| ()),
                        Act::Memory(method, args) => desk.internal("memory", method, &args).await.map(|_| ()), _ => Ok(()) };
                    let _ = found.send((asked, match done { Ok(()) => list(&desk, tab, &query, days).await, Err(e) => Err(e.to_string()) }));
                });
            },
        }
    }
}

pub async fn run(sock: &Path, private: bool) -> anyhow::Result<()> {
    let link = Link::open(sock).await?;
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| { ratatui::restore(); hook(p) }));
    enable_raw_mode()?;
    let _ = execute!(std::io::stdout(), EnableBracketedPaste);
    let r = drive(sock, link, private).await;
    let _ = execute!(std::io::stdout(), DisableBracketedPaste, cursor::Show);
    disable_raw_mode()?;
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_core::Choice;
    use ratatui::backend::TestBackend;

    fn press(app: &mut App, code: KeyCode) -> Option<Act> { app.key(KeyEvent::new(code, KeyModifiers::NONE), None) }
    fn hold(app: &mut App, c: char) -> Option<Act> { app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL), None) }
    fn typed(app: &mut App, text: &str) { for c in text.chars() { press(app, KeyCode::Char(c)); } }
    fn screen(app: &mut App, w: u16, h: u16) -> String {
        if app.shelf.is_none() { let mut term = Term::new(w as usize, h as usize); term.feed(&show(app, &mut Paper::new(0, h as usize), w, h)); return term.all().join("\n") }
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| app.draw(f)).unwrap();
        t.backend().to_string()
    }
    fn caught(app: &mut App) { while app.behind() { app.step() } }
    fn notes(t: &Turn) -> Vec<&str> { t.parts.iter().filter_map(|p| if let Part::Note(n) = p { Some(n.as_str()) } else { None }).collect() }

    struct Term { w: usize, h: usize, past: Vec<Vec<char>>, grid: Vec<Vec<char>>, x: usize, y: usize, shows: bool, sync: bool }

    impl Term {
        fn new(w: usize, h: usize) -> Self { Self { w, h, past: vec![], grid: vec![vec![]; h], x: 0, y: 0, shows: true, sync: false } }
        fn all(&self) -> Vec<String> { self.past.iter().chain(&self.grid).map(|r| r.iter().filter(|c| **c != '\0').collect::<String>().trim_end().to_string()).collect() }
        fn feed(&mut self, s: &str) {
            let mut it = s.chars().peekable();
            while let Some(c) = it.next() {
                match c {
                    '\x1b' => {
                        assert_eq!(it.next(), Some('['));
                        let mut arg = String::new();
                        let end = loop { let c = it.next().unwrap(); if c.is_ascii_alphabetic() { break c } arg.push(c) };
                        let n = arg.parse().unwrap_or(1);
                        match (end, arg.as_str()) {
                            ('A', _) => self.y = self.y.saturating_sub(n),
                            ('C', _) => { self.x += n; assert!(self.x < self.w.max(1)) }
                            ('H', _) => (self.x, self.y) = (0, 0),
                            ('K', "2") => self.grid[self.y].clear(),
                            ('J', "2") => for r in &mut self.grid { r.clear() },
                            ('J', "") => { assert_eq!(self.x, 0); for r in &mut self.grid[self.y..] { r.clear() } }
                            ('m', _) => {}
                            (c @ ('h' | 'l'), "?2026") => self.sync = c == 'h',
                            (c @ ('h' | 'l'), "?25") => self.shows = c == 'h',
                            ('h' | 'l', "?7") => {}
                            other => panic!("{other:?}"),
                        }
                    }
                    '\r' => self.x = 0,
                    '\n' => if self.y + 1 < self.h { self.y += 1 } else { let r = self.grid.remove(0); self.past.push(r); self.grid.push(vec![]) },
                    c => {
                        assert!(self.sync && c >= ' ');
                        let row = &mut self.grid[self.y];
                        while row.len() < self.x { row.push(' ') }
                        row.truncate(self.x);
                        row.push(c);
                        for _ in 1..width(c.encode_utf8(&mut [0; 4])) { row.push('\0') }
                        self.x = row.len();
                        assert!(self.x <= self.w, "a row is never wider than the terminal");
                    }
                }
            }
        }
        fn resize(&mut self, w: usize, h: usize) {
            let (at, mut spot, mut rows) = (self.past.len() + self.y, 0, vec![]);
            for (i, r) in self.past.drain(..).chain(self.grid.drain(..)).enumerate() {
                if i == at { spot = rows.len() + self.x / w }
                let mut r = r;
                while r.last() == Some(&' ') { r.pop(); }
                if r.is_empty() { rows.push(r) } else { rows.extend(r.chunks(w).map(<[char]>::to_vec)) }
            }
            while rows.len() > spot + 1 && rows.last().is_some_and(Vec::is_empty) { rows.pop(); }
            let cut = rows.len().saturating_sub(h).min(spot);
            self.grid = rows.split_off(cut);
            self.past = rows;
            self.grid.resize(h, vec![]);
            (self.x, self.y, self.w, self.h) = (self.x % w, spot - cut, w, h);
        }
    }
    fn started() -> App {
        let mut a = App::default();
        a.apply(Event::Session { session: "s1".into(), turns: vec![] });
        a.apply(Event::Ask { id: 1, from: Front::Cli, text: "send it".into() });
        a
    }
    fn confirm(id: u64, choices: &[&str], fill: bool) -> Event {
        Event::Confirm { id, q: "Send it to Ana?".into(), from: Front::Shell, at: None, choices: choices.iter().map(|l| Choice { label: l.to_string(), at: None }).collect(), fill }
    }

    #[test]
    fn a_turn_is_drawn_from_its_events() {
        let mut a = started();
        a.apply(Event::Status { text: "reading mail".into() });
        a.apply(Event::Status { text: "say".into() });
        assert_eq!(notes(&a.turns[0]), ["reading mail"]);
        a.apply(Event::Reply { text: "Sen".into(), done: false, at: None });
        a.apply(Event::Reply { text: "t.".into(), done: false, at: None });
        caught(&mut a);
        let s = screen(&mut a, 60, 14);
        for part in ["› send it", "reading mail", "Sent.", "Thinking", "Esc stop"] { assert!(s.contains(part), "{part} in {s}") }
        a.apply(Event::Reply { text: "Sent. Bye.".into(), done: true, at: None });
        a.apply(Event::End { id: 1, end: End::Failed, text: "No mail app.".into() });
        caught(&mut a);
        let s = screen(&mut a, 60, 14);
        assert!(s.contains("No mail app.") && s.contains("failed") && s.matches("Sent.").count() == 1, "{s}");
    }

    #[test]
    fn a_question_needs_a_choice_before_enter() {
        let mut a = started();
        typed(&mut a, "half a thou");
        a.apply(confirm(7, &[], false));
        typed(&mut a, "yes ");
        assert_eq!(press(&mut a, KeyCode::Enter), None, "a stray Enter answers nothing");
        assert_eq!(a.input, "half a thou");
        press(&mut a, KeyCode::Right);
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Send(json!({"confirm": {"id": 7, "yes": true, "text": ""}}))));
        press(&mut a, KeyCode::Right);
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Send(json!({"confirm": {"id": 7, "yes": false, "text": ""}}))));
        assert_eq!(press(&mut a, KeyCode::Esc), Some(Act::Send(json!({"confirm": {"id": 7, "yes": false, "text": ""}}))));
        a.apply(confirm(8, &["Monday", "Friday"], false));
        press(&mut a, KeyCode::Left);
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Send(json!({"confirm": {"id": 8, "yes": true, "text": "Friday"}}))));
        a.apply(Event::Answered { id: 8, yes: true, text: "Friday".into() });
        assert!(a.question.is_none() && notes(&a.turns[0]) == ["Send it to Ana? Friday"]);
    }

    #[test]
    fn a_typed_answer_gives_the_draft_back() {
        let mut a = started();
        typed(&mut a, "draft");
        a.apply(confirm(3, &[], true));
        assert_eq!(press(&mut a, KeyCode::Enter), None);
        typed(&mut a, "Q4");
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Send(json!({"confirm": {"id": 3, "yes": true, "text": "Q4"}}))));
        a.apply(Event::Answered { id: 3, yes: true, text: "Q4".into() });
        assert_eq!((a.input.as_str(), a.at), ("draft", 5));
    }

    #[test]
    fn typing_edits_whole_characters() {
        let mut a = App::default();
        typed(&mut a, "añ 界x");
        press(&mut a, KeyCode::Left);
        press(&mut a, KeyCode::Backspace);
        assert_eq!(a.input, "añ x");
        hold(&mut a, 'w');
        assert_eq!(a.input, "x");
        press(&mut a, KeyCode::End);
        hold(&mut a, 'j');
        a.insert("b\r\nc");
        assert_eq!(a.input, "x\nb\nc");
        hold(&mut a, 'p');
        let Some(Act::Send(v)) = press(&mut a, KeyCode::Enter) else { panic!() };
        assert_eq!((v["ask"]["text"].as_str(), v["ask"]["local"].as_bool(), v["ask"]["from"].as_str()), (Some("x\nb\nc"), Some(true), Some("cli")));
        assert!(a.input.is_empty());
        assert_eq!(hold(&mut a, 'c'), Some(Act::Quit));
    }

    #[test]
    fn older_requests_come_back_with_up() {
        let mut a = started();
        a.apply(Event::End { id: 1, end: End::Completed, text: String::new() });
        a.apply(Event::Session { session: "s2".into(), turns: vec![] });
        a.apply(Event::Ask { id: 1, from: Front::Voice, text: "second".into() });
        a.apply(Event::End { id: 1, end: End::Completed, text: "Two.".into() });
        assert_eq!((a.turns.len(), &a.turns[0].parts[..], &a.turns[1].parts[..]), (2, &[][..], &[Part::Said("Two.".into())][..]), "a new session keeps the old one on screen");
        press(&mut a, KeyCode::Up);
        press(&mut a, KeyCode::Up);
        assert_eq!(a.input, "send it");
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Down);
        assert_eq!(a.input, "");
    }

    #[test]
    fn a_lost_agent_ends_the_turn_and_drops_its_question() {
        let mut a = started();
        a.apply(confirm(1, &[], false));
        a.lost(End::Failed);
        assert!(!a.busy() && a.question.is_none());
    }

    fn offer(name: &str, local: bool) -> Offer { Offer { id: format!("x/{name}"), name: name.into(), by: "x".into(), from: "Provider".into(), local } }

    #[test]
    fn long_text_wraps() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(wrap("界界界", 4), ["界界", "界"]);
        assert_eq!(rows("abc\n", 4, 3).1, (0, 1));
    }

    #[test]
    fn any_size_draws() {
        let mut a = started();
        a.apply(Event::Models { now: offer("home", true), loaded: true, plan: Plan::Waiting });
        a.apply(Event::Offers { list: vec![offer("far", false), offer("home", true)] });
        a.apply(confirm(1, &["A long choice that does not fit", "界界", "x"], false));
        a.insert("some text\nthat is long enough to wrap 界界界界");
        a.insert("/");
        for menu in [None, Some(Menu { chats: false, on: 1, find: String::new() })] { a.menu = menu; for w in 1..50 { for h in 1..16 { screen(&mut a, w, h); } } }
    }

    #[test]
    fn the_menu_picks_a_model() {
        let mut a = App::default();
        a.apply(Event::Models { now: offer("far", false), loaded: false, plan: Plan::Out });
        a.apply(Event::Offers { list: vec![offer("far", false), offer("home", true)] });
        hold(&mut a, 'o');
        press(&mut a, KeyCode::Down);
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Send(json!({"model": "x/home"}))));
        hold(&mut a, 'o');
        typed(&mut a, "HOM");
        assert!(screen(&mut a, 60, 14).contains("Provider"));
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Send(json!({"model": "x/home"}))));
    }

    #[test]
    fn an_earlier_chat_goes_on() {
        let mut a = started();
        typed(&mut a, "/resume");
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Send(json!({"chats": true}))));
        a.apply(Event::Chats { list: vec![Talk { session: "s7".into(), title: "Sort my scans".into(), at: 0, turns: 2 }] });
        assert!(screen(&mut a, 70, 14).contains("Sort my scans"));
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Send(json!({"resume": "s7"}))));
        a.apply(Event::Session { session: "s7".into(), turns: vec![dome_core::TurnLog { id: 1, from: Front::Cli, text: "Sort my scans".into(), reply: "Sorted.".into(), end: Some(End::Completed) }] });
        assert!(screen(&mut a, 70, 14).contains("Sorted."));
    }

    #[test]
    fn a_chatgpt_plan_is_joined_and_left() {
        let mut a = App::default();
        let now = |a: &mut App, plan| a.apply(Event::Models { now: offer("Luna", false), loaded: false, plan });
        for (word, what) in [("/login", "in"), ("/logout", "out"), ("/plan", "usage")] {
            now(&mut a, Plan::Out);
            typed(&mut a, word);
            assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Plan(what)));
        }
        now(&mut a, Plan::Waiting);
        a.apply(Event::Open { url: "https://auth.openai.com/x".into() });
        let s = screen(&mut a, 80, 14);
        assert!(s.contains("waiting for ChatGPT") && s.contains("https://auth.openai.com/x") && !s.contains('›'), "{s}");
        now(&mut a, Plan::In);
        assert!(screen(&mut a, 80, 14).contains("ChatGPT plan"));
        now(&mut a, Plan::Off);
        typed(&mut a, "/login");
        assert_eq!(press(&mut a, KeyCode::Enter), None);
    }

    #[test]
    fn a_narrow_welcome_wraps_and_an_error_is_said_once() {
        let mut a = App::fresh(false);
        let s = screen(&mut a, 40, 14);
        for word in ["anything", "desktop", "commands"] { assert!(s.contains(word), "{word} in {s}") }
        a.browse("memory", "");
        a.fill(a.asks, Err("no daemon".into()));
        assert_eq!(screen(&mut a, 90, 12).matches("no daemon").count(), 1);
    }

    #[test]
    fn a_slash_runs_a_command_and_a_path_is_still_said() {
        let mut a = App::default();
        typed(&mut a, "/mem");
        assert!(screen(&mut a, 70, 20).contains("/memory"));
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::List));
        assert_eq!(a.shelf.as_ref().unwrap().tab, "memory");
        press(&mut a, KeyCode::Esc);
        typed(&mut a, "/history red shoes");
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::List));
        assert_eq!(a.input, "red shoes");
        press(&mut a, KeyCode::Esc);
        typed(&mut a, "/home/x is full");
        assert!(matches!(press(&mut a, KeyCode::Enter), Some(Act::Send(v)) if v["ask"]["text"] == "/home/x is full"));
        typed(&mut a, "/model home");
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Send(json!({"model": "home"}))));
        typed(&mut a, "/help");
        press(&mut a, KeyCode::Enter);
        assert!(screen(&mut a, 70, 40).contains("Alt+Enter"));
        typed(&mut a, "/");
        press(&mut a, KeyCode::Up);
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Quit));
    }

    #[test]
    fn memory_is_kept_corrected_and_forgotten_only_when_sure() {
        let mut a = App::default();
        a.browse("memory", "");
        let asked = a.asks;
        let row = |id, text: &str| Row { id, title: text.into(), text: text.into(), note: "preference".into(), editable: true, ..Default::default() };
        a.fill(asked + 9, Ok(Found::Rows(vec![row(9, "late")])));
        assert!(a.shelf.as_ref().unwrap().rows.is_empty(), "an old answer is dropped");
        a.fill(asked, Ok(Found::Rows(vec![row(1, "dark themes"), row(2, "tabs")])));
        assert!(screen(&mut a, 60, 14).contains("dark themes"));
        press(&mut a, KeyCode::Down);
        assert_eq!(hold(&mut a, 'k'), Some(Act::Memory("pin", json!({"id": 2, "pinned": true}))));
        assert_eq!(hold(&mut a, 'x'), None);
        press(&mut a, KeyCode::Up);
        assert_eq!(hold(&mut a, 'x'), None, "moving takes the first press back");
        assert_eq!(hold(&mut a, 'x'), Some(Act::Memory("forget", json!({"ids": [1]}))));
        hold(&mut a, 'r');
        typed(&mut a, "!");
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Memory("correct", json!({"id": 1, "text": "dark themes!"}))));
        a.apply(confirm(4, &[], false));
        assert!(a.shelf.is_none(), "a question comes first");
    }

    #[test]
    fn lists_scroll_by_page() {
        let mut a = App::default();
        a.browse("history", "");
        a.fill(a.asks, Ok(Found::Rows((0..30).map(|i| Row { id: i, title: format!("ask {i}"), ..Default::default() }).collect())));
        screen(&mut a, 40, 20);
        press(&mut a, KeyCode::PageDown);
        assert!(a.shelf.as_ref().unwrap().on > 3);
        a.key(KeyEvent::new(KeyCode::Home, KeyModifiers::CONTROL), None);
        assert_eq!(a.shelf.as_ref().unwrap().on, 0);
    }

    #[test]
    fn the_log_is_written_once_and_in_order() {
        let mut seed = 7u64;
        let mut roll = move |n: u64| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed % n };
        for round in 0..60 {
            let (w, h) = (24 + roll(60) as u16, 6 + roll(24) as u16);
            let mut term = Term::new(w as usize, h as usize);
            let start = roll(h as u64) as usize;
            for i in 0..start { term.feed(&format!("\x1b[?2026hold {i}\r\n\x1b[?2026l")) }
            let (mut a, mut paper) = (App::fresh(false), Paper::new(start, h as usize));
            a.apply(Event::Session { session: "s".into(), turns: vec![] });
            let mut word = 0;
            for id in 0..4 {
                a.apply(Event::Ask { id, from: Front::Cli, text: format!("ask{id}.") });
                for _ in 0..roll(40) {
                    match roll(8) {
                        0 => { word += 1; a.apply(Event::Status { text: format!("w{word}. note") }) }
                        1 => a.apply(confirm(9, &["One", "Two"], false)),
                        2 => a.settle(),
                        3 => a.insert("/"),
                        4 => a.write(String::new()),
                        _ => a.apply(Event::Reply { text: (0..roll(9)).map(|i| { word += 1; format!("w{word}.{}", if i % 3 == 2 { "\n" } else { " " }) }).collect(), done: false, at: None }),
                    }
                    a.step();
                    term.feed(&show(&mut a, &mut paper, w, h));
                    assert!(!term.sync && term.all().iter().filter(|r| r.contains("╰") && r.contains("╯") && r.len() > 40).count() < 5);
                }
                a.settle();
                word += 1;
                a.apply(Event::End { id, end: End::Completed, text: format!("w{word}. end") });
            }
            term.feed(&a.leave(&mut paper, w));
            let all = term.all().join(" ");
            let said: Vec<&str> = all.split_whitespace().filter(|s| s.ends_with('.') && (s.starts_with('w') || s.starts_with("ask"))).collect();
            let words: Vec<usize> = said.iter().filter_map(|s| s.strip_prefix('w')?.trim_end_matches('.').parse().ok()).collect();
            assert_eq!(words, (1..=word).collect::<Vec<_>>(), "round {round} at {w}x{h}\n{}", term.all().join("\n"));
            assert_eq!(said.iter().filter(|s| s.starts_with("ask")).count(), 4);
            assert_eq!(all.matches("old ").count(), start, "what was in the terminal stays");
            assert!(!all.contains("Ready") && !all.contains("Ask Lupa"), "the box leaves with it\n{all}");
        }
    }

    #[test]
    fn a_resize_loses_nothing() {
        for (w, h) in [(40, 20), (100, 20), (61, 9), (30, 40), (80, 30)] {
            let (mut a, mut paper, mut term) = (App::fresh(false), Paper::new(0, 20), Term::new(80, 20));
            a.apply(Event::Ask { id: 1, from: Front::Cli, text: "go".into() });
            a.apply(Event::Reply { text: (0..150).map(|i| format!("w{i}. ")).collect(), done: false, at: None });
            caught(&mut a);
            term.feed(&show(&mut a, &mut paper, 80, 20));
            term.resize(w, h);
            paper.resize(w, h);
            a.apply(Event::Reply { text: (150..300).map(|i| format!("w{i}. ")).collect(), done: false, at: None });
            caught(&mut a);
            term.feed(&show(&mut a, &mut paper, w as u16, h as u16));
            term.feed(&a.leave(&mut paper, w as u16));
            let all = format!("{} ", term.all().join(" "));
            for i in 0..300 { assert!(all.contains(&format!("w{i}. ")), "w{i} is gone at {w}x{h}\n{}", term.all().join("\n")) }
            assert_eq!(all.matches("Thinking").count(), 0, "{w}x{h}\n{}", term.all().join("\n"));
        }
    }

    #[test]
    fn text_flows_in_and_nothing_is_drawn_twice() {
        let (mut a, mut paper) = (started(), Paper::new(0, 20));
        a.apply(Event::Reply { text: "x".repeat(400), done: false, at: None });
        assert!(!show(&mut a, &mut paper, 100, 20).contains('x'));
        assert_eq!(show(&mut a, &mut paper, 100, 20), "", "the same frame writes nothing");
        a.step();
        assert_eq!(show(&mut a, &mut paper, 100, 20).matches('x').count(), 50);
        a.step();
        let next = show(&mut a, &mut paper, 100, 20);
        assert!(next.matches('x').count() == 94 && !next.contains("Thinking"), "only the changed row is written");
        for _ in 0..40 { a.step() }
        assert!(!a.behind());
    }

    #[test]
    fn usage_changes_its_time_and_scrolls() {
        let mut a = App::default();
        a.browse("usage", "");
        let u: Usage = serde_json::from_value(json!({"days": 7, "total": {"input": 9000, "output": 1000, "requests": 4, "finished": 3, "cost": 0.5}, "bars": [{"label": "Dec 22", "tokens": 4000}, {"label": "Dec 23", "tokens": 6000}],
            "models": [{"name": "big", "input": 7000, "output": 1000, "requests": 3, "finished": 3}, {"name": "tiny", "input": 2000, "requests": 1}]})).unwrap();
        a.fill(a.asks, Ok(Found::Spent(u)));
        let s = screen(&mut a, 80, 16);
        for part in ["10.0K", "75% finished", "$0.50", "Tokens by day"] { assert!(s.contains(part), "{part} in {s}") }
        assert!(!s.contains("tiny"));
        for _ in 0..27 { press(&mut a, KeyCode::Down); screen(&mut a, 80, 16); }
        assert!(screen(&mut a, 80, 16).contains("tiny"));
        press(&mut a, KeyCode::Up);
        assert!(a.shelf.as_ref().unwrap().top > 0);
        assert_eq!(press(&mut a, KeyCode::Right), Some(Act::List));
        assert_eq!((a.shelf.as_ref().unwrap().days, a.shelf.as_ref().unwrap().top), (30, 0));
        typed(&mut a, "x");
        assert!(a.input.is_empty());
        for w in 1..60 { for h in 1..16 { screen(&mut a, w, h); } }
    }
}
