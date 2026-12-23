use crate::{connect, usage::{self, PERIODS, Usage}};
use dome_core::{Ask, End, Event, Front, State};
use ratatui::{Frame, Terminal, backend::Backend, crossterm::{event::{self, DisableBracketedPaste, EnableBracketedPaste, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEventKind}, execute, style::Print},
    layout::{Constraint, Layout, Position, Rect}, style::{Color, Style, Stylize}, text::{Line, Span}, widgets::{Block, BorderType, Clear, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState}};
use serde::Deserialize;
use serde_json::{Value, json};
use yudae_client::Client;
use std::{path::Path, time::{Duration, Instant}};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines}, net::unix::{OwnedReadHalf, OwnedWriteHalf}};

const INK: Color = Color::Magenta;
const LONGEST: usize = 6;
const WHEEL: usize = 3;
const MOUSE: (&str, &str) = ("\x1b[?1000h\x1b[?1006h", "\x1b[?1006l\x1b[?1000l");
const COMMANDS: [(&str, &str); 12] = [
    ("help", "every command and key"), ("new", "start over with nothing said"), ("memory", "what Lupa knows; add words to search"),
    ("history", "what you asked before; add words to search"), ("usage", "tokens and cost, by day and by model"), ("model", "switch model"),
    ("load", "load the local model now"), ("unload", "free the local model's memory"), ("private", "only a local model, nothing sent away"),
    ("stop", "stop everything Lupa is doing"), ("clear", "empty the screen, keep the talk"), ("quit", "leave; Lupa keeps running"),
];
const KEYS: [(&str, &str); 8] = [
    ("Enter", "send"), ("Alt+Enter, ^J", "new line"), ("Up, Down", "older requests"), ("Wheel, PgUp/Dn", "scroll; ^Home and ^End jump"), ("Shift+drag", "select text"), ("Esc", "stop, or no to a question"), ("^O  ^P", "model, private"), ("^C", "leave"),
];

#[derive(Default)]
struct Turn { session: String, id: u64, voice: bool, text: String, notes: Vec<String>, reply: String, end: Option<End> }

struct Question { id: u64, q: String, choices: Vec<String>, fill: bool, on: Option<usize>, draft: String }

#[derive(Debug, PartialEq)]
enum Act { Send(Value), List, Memory(&'static str, Value), Quit }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Row { id: u64, title: String, text: String, note: String, pinned: bool, editable: bool }

struct Shelf { tab: &'static str, rows: Vec<Row>, on: usize, edit: Option<u64>, sure: bool, asked: u64, ready: bool, said: String, days: u32, usage: Usage, top: usize }

enum Found { Rows(Vec<Row>), Spent(Usage) }

#[derive(Default)]
struct App {
    session: String, turns: Vec<Turn>, state: Option<State>, question: Option<Question>, input: String, at: usize, back: Option<usize>,
    models: Vec<String>, model: String, local: bool, menu: Option<usize>, private: bool, tokens: u64, loaded: bool, error: String, shelf: Option<Shelf>, pick: usize, help: bool, since: Option<Instant>, asks: u64, top: Option<usize>, seen: (usize, usize),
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

impl App {
    fn busy(&self) -> bool { self.turns.iter().any(|t| t.end.is_none()) }

    fn open(&mut self) -> Option<&mut Turn> { self.turns.iter_mut().find(|t| t.end.is_none()) }

    fn note(&mut self, text: String) { if let Some(t) = self.open() && !text.is_empty() && text != "say" && t.notes.last() != Some(&text) { t.notes.push(text) } }

    fn lost(&mut self) {
        self.settle();
        self.state = None;
        for t in self.turns.iter_mut().filter(|t| t.end.is_none()) { t.end = Some(End::Failed) }
    }

    fn settle(&mut self) {
        if let Some(q) = self.question.take() && q.fill { self.write(q.draft) }
    }

    fn write(&mut self, text: String) { self.at = text.len(); self.input = text }

    fn apply(&mut self, e: Event) {
        match e {
            Event::Session { session, turns } => {
                self.turns.retain(|t| t.session != session);
                self.turns.extend(turns.into_iter().map(|t| Turn { session: session.clone(), id: t.id, voice: t.from == Front::Voice, text: t.text, reply: t.reply, end: t.end, notes: vec![] }));
                self.session = session;
            }
            Event::Ask { id, from, text } => {
                self.error.clear();
                self.help = false;
                if !self.busy() { self.since = Some(Instant::now()) }
                self.turns.push(Turn { session: self.session.clone(), id, voice: from == Front::Voice, text, ..Default::default() });
            }
            Event::Reply { text, .. } => if let Some(t) = self.open() { t.reply.push_str(&text) },
            Event::Status { text } | Event::Show { text, .. } => self.note(text),
            Event::Job { text, .. } => self.note(text),
            Event::End { id, end, text } => {
                let session = self.session.clone();
                if let Some(t) = self.turns.iter_mut().find(|t| t.session == session && t.id == id) {
                    if end != End::Cancelled { t.reply = text }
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
                self.top = None;
            }
            Event::Answered { id, yes, text } => if self.question.as_ref().is_some_and(|q| q.id == id) {
                let q = self.question.as_ref().unwrap().q.clone();
                self.settle();
                self.note(format!("{q} {}", if !yes { "No" } else if text.is_empty() { "Yes" } else { &text }));
            },
            Event::Models { now, local, loaded, list } => { (self.model, self.local, self.loaded) = (now, local, loaded); self.models = list }
            Event::Usage { today, .. } => self.tokens = today.total(),
            Event::State { s } => self.state = Some(s),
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
        let Some(s) = self.shelf.as_mut().filter(|s| s.asked == asked) else { return };
        s.ready = true;
        match got { Ok(Found::Spent(u)) => { s.usage = u; s.said.clear() } Ok(Found::Rows(rows)) => { s.on = s.on.min(rows.len().saturating_sub(1)); s.rows = rows; s.said.clear() } Err(e) => s.said = e }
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
        (self.help, self.top, self.pick) = (false, None, 0);
        self.error.clear();
        Some(match name {
            "help" => { self.help = true; None }
            "new" => { self.turns.clear(); Some(Act::Send(json!({"new": true}))) }
            "memory" | "history" | "usage" => self.browse(name, rest),
            "model" if !rest.is_empty() => Some(Act::Send(json!({"model": rest}))),
            "model" => { self.choose(); None }
            "load" => Some(Act::Send(json!({"load": if rest.is_empty() { &self.model } else { rest }}))),
            "unload" => Some(Act::Send(json!({"load": null}))),
            "private" => { self.private = !self.private; None }
            "stop" => Some(Act::Send(json!({"stop": true}))),
            "clear" => { self.turns.retain(|t| t.end.is_none()); None }
            _ => Some(Act::Quit),
        })
    }

    fn choose(&mut self) { if !self.models.is_empty() { self.menu = Some(self.models.iter().position(|m| *m == self.model).unwrap_or(0)) } }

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

    fn step(&self, forward: bool) -> usize {
        if forward { self.input[self.at..].chars().next().map_or(self.at, |c| self.at + c.len_utf8()) } else { self.input[..self.at].char_indices().next_back().map_or(0, |(i, _)| i) }
    }

    fn word(&self) -> usize { self.input[..self.at].trim_end().rfind(char::is_whitespace).map_or(0, |i| i + self.input[i..].chars().next().map_or(1, char::len_utf8)) }

    fn cut(&mut self, from: usize, to: usize) { self.input.replace_range(from..to, ""); self.at = from }

    fn recall(&mut self, older: bool) {
        let said: Vec<&str> = self.turns.iter().map(|t| t.text.as_str()).collect();
        let next = match (self.back, older) { (None, true) => said.len().checked_sub(1), (Some(i), true) => Some(i.saturating_sub(1)), (Some(i), false) if i + 1 < said.len() => Some(i + 1), _ => None };
        if next.is_none() && self.back.is_none() { return }
        let text = next.map_or(String::new(), |i| said[i].to_string());
        self.back = next;
        self.write(text);
    }

    fn roll(&mut self, up: bool, by: usize) {
        let (total, height) = self.seen;
        let last = total.saturating_sub(height);
        let go = |now: usize| if up { now.saturating_sub(by) } else { now.saturating_add(by).min(last) };
        match &mut self.shelf {
            Some(s) if s.tab == "usage" => s.top = go(s.top.min(last)),
            Some(s) => {
                let by = by.div_ceil(WHEEL);
                (s.sure, s.on) = (false, if s.edit.is_some() { s.on } else if up { s.on.saturating_sub(by) } else { s.on.saturating_add(by).min(s.rows.len().saturating_sub(1)) });
            }
            None => { let next = go(self.top.unwrap_or(last).min(last)); self.top = (next < last).then_some(next) }
        }
    }

    fn wheel(&mut self, up: bool) {
        match self.menu {
            Some(on) => self.menu = Some(if up { on.saturating_sub(1) } else { (on + 1).min(self.models.len().saturating_sub(1)) }),
            None => self.roll(up, WHEEL),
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
        if let Some(on) = self.menu {
            let count = self.models.len().max(1);
            match k.code {
                KeyCode::Up => self.menu = Some((on + count - 1) % count),
                KeyCode::Down => self.menu = Some((on + 1) % count),
                KeyCode::Enter => { self.menu = None; return self.models.get(on).map(|m| Act::Send(json!({"model": m}))) }
                KeyCode::Esc => self.menu = None,
                KeyCode::Char('o') if ctrl => self.menu = None,
                _ => {}
            }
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
                (self.back, self.top) = (None, None);
                return Some(Act::Send(json!({"ask": Ask { text, from: Front::Cli, cwd: cwd.map(Path::to_path_buf), local: self.private }})));
            }
            KeyCode::Esc if self.busy() => return Some(Act::Send(json!({"stop": true}))),
            KeyCode::Esc => { (self.back, self.help) = (None, false); self.write(String::new()) }
            KeyCode::Char('o') if ctrl => self.choose(),
            KeyCode::Char('p') if ctrl => self.private = !self.private,
            KeyCode::Char('a') if ctrl => self.at = 0,
            KeyCode::Char('e') if ctrl => self.at = self.input.len(),
            KeyCode::Char('u') if ctrl => self.cut(0, self.at),
            KeyCode::Char('w') if ctrl => self.cut(self.word(), self.at),
            KeyCode::Char(c) if !ctrl => self.insert(c.encode_utf8(&mut [0; 4])),
            KeyCode::Backspace => self.cut(self.step(false), self.at),
            KeyCode::Delete => { let to = self.step(true); self.cut(self.at, to) }
            KeyCode::Left => self.at = self.step(false),
            KeyCode::Right => self.at = self.step(true),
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

    fn lines(&self, room: usize) -> Vec<Line<'static>> {
        let mut out = vec![];
        if self.turns.is_empty() && !self.help {
            let (eyes, _, ink) = self.face();
            out.push(Line::from("╭─────╮").fg(ink));
            out.push(Line::from(vec![Span::raw(format!("│ {eyes} │  ")).fg(ink), Span::raw("Lupa").bold()]));
            for (i, row) in wrap("Ask for anything on this desktop, or type / for commands", room.saturating_sub(9)).into_iter().enumerate() {
                out.push(Line::from(vec![Span::raw(if i == 0 { "╰─────╯  " } else { "         " }).fg(ink), Span::raw(row).dark_gray()]));
            }
        }
        for t in &self.turns {
            if !out.is_empty() { out.push(Line::default()) }
            for (i, row) in wrap(&t.text, room.saturating_sub(2)).into_iter().enumerate() {
                out.push(Line::from(vec![Span::raw(if i > 0 { "  " } else if t.voice { "♪ " } else { "› " }).fg(INK), Span::raw(row).bold()]));
            }
            for note in &t.notes { out.extend(wrap(note, room.saturating_sub(4)).into_iter().enumerate().map(|(i, row)| if i == 0 { format!("  ● {row}") } else { format!("    {row}") }).map(|row| Line::from(row).dark_gray())) }
            if !t.reply.trim().is_empty() { out.extend(wrap(t.reply.trim(), room.saturating_sub(2)).into_iter().map(|row| Line::from(format!("  {row}")))) }
            else if t.end == Some(End::Completed) { out.push(Line::from("  Done").fg(Color::Green)) }
            if let Some((word, ink)) = ending(t.end) { out.push(Line::from(format!("  {word}")).fg(ink)) }
        }
        if self.help {
            if !out.is_empty() { out.push(Line::default()) }
            let row = |name: String, what: &str| Line::from(vec![Span::raw(format!("  {name:<16}")).fg(INK), Span::raw(what.to_string())]);
            out.extend(COMMANDS.iter().map(|c| row(format!("/{}", c.0), c.1)));
            out.push(Line::default());
            out.extend(KEYS.iter().map(|k| row(k.0.into(), k.1)));
        }
        out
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

    fn popup(&self, f: &mut Frame, above: Rect, title: &str, rows: Vec<String>, on: usize) {
        let area = f.area();
        let wide = (rows.iter().map(|r| width(r)).max().unwrap_or(0) as u16 + 4).max(12).min(area.width);
        let high = (rows.len() as u16 + 2).min(above.y.max(3)).min(area.height);
        let spot = Rect { x: area.x, y: above.y.saturating_sub(high), width: wide, height: high };
        let from = (on + 1).saturating_sub(high.saturating_sub(2) as usize);
        let list: Vec<Line> = rows.into_iter().enumerate().skip(from).map(|(i, r)| { let row = Line::from(format!(" {r} ")); if i == on { row.reversed() } else { row } }).collect();
        f.render_widget(Clear, spot);
        f.render_widget(Paragraph::new(list).block(Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(INK)).title(title.to_string())), spot);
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

    fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        let room = area.width.saturating_sub(4) as usize;
        let ask = self.asking(room);
        let (typed, spot) = rows(&self.input, self.at, room.saturating_sub(1));
        let tall = typed.len().min(LONGEST);
        let [talk, question, field, foot] = Layout::vertical([Constraint::Min(1), Constraint::Length(if ask.is_empty() { 0 } else { ask.len() as u16 + 2 }), Constraint::Length(tall as u16 + 2), Constraint::Length(1)]).areas(area);

        let inner = talk.width.saturating_sub(2) as usize;
        let (lines, held) = match &self.shelf { Some(s) if s.tab == "usage" && s.ready && s.said.is_empty() => (usage::lines(&s.usage, s.days, inner), Some((s.top, s.top))), Some(s) => { let (l, at) = self.shelving(s, inner); (l, Some(at)) } None => (self.lines(inner), None) };
        self.seen = (lines.len(), talk.height as usize);
        let last = lines.len().saturating_sub(talk.height as usize);
        let top = match (held, &self.shelf) { (Some((from, _)), Some(s)) if s.tab == "usage" => from, (Some((from, to)), _) => to.saturating_sub(talk.height as usize).min(from), _ => self.top.unwrap_or(last) }.min(last);
        let shown: Vec<Line> = lines.into_iter().skip(top).take(talk.height as usize).collect();
        let gap = if held.is_some() { 0 } else { talk.height.saturating_sub(shown.len() as u16) };
        f.render_widget(Paragraph::new(shown), Rect { x: talk.x + 1, y: talk.y + gap, width: talk.width.saturating_sub(2), height: talk.height - gap });
        if last > 0 {
            let mut bar = ScrollbarState::new(last + 1).position(top).viewport_content_length(talk.height as usize);
            f.render_stateful_widget(Scrollbar::new(ScrollbarOrientation::VerticalRight).begin_symbol(None).end_symbol(None).track_symbol(None).thumb_symbol("▐").thumb_style(Style::new().fg(Color::DarkGray)), talk, &mut bar);
        }

        let frame = |ink| Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(ink));
        if !ask.is_empty() { f.render_widget(Paragraph::new(ask).block(frame(Color::Yellow).padding(ratatui::widgets::Padding::horizontal(1))), question) }

        let (face, word, ink) = self.face();
        let secs = self.since.filter(|_| self.busy() && self.question.is_none()).map_or(0, |t| t.elapsed().as_secs());
        let mut title = if secs > 0 { format!(" {face} {word} {secs}s ") } else { format!(" {face} {word} ") };
        if let Some(s) = &self.shelf { title = if s.edit.is_some() { " Correct it ".into() } else { format!(" {} ", match s.tab { "memory" => "Memory", "history" => "History", _ => "Usage" }) } }
        let picks = self.question.as_ref().is_some_and(|q| !q.fill);
        let from = (spot.1 + 1).saturating_sub(tall);
        let body: Vec<Line> = if self.input.is_empty() { vec![Line::from(if picks { "Arrows to choose, Enter to answer, Esc for no" } else if self.question.is_some() { "Type the answer" } else if let Some(s) = &self.shelf { if s.tab == "usage" { "Left and Right change the time" } else { "Type to search" } } else { "Ask Lupa" }).dark_gray()] }
            else { typed.into_iter().skip(from).take(tall).map(Line::from).collect() };
        f.render_widget(Paragraph::new(body).block(frame(if picks { Color::DarkGray } else { ink }).padding(ratatui::widgets::Padding::horizontal(1)).title(Line::from(title).fg(ink).bold())), field);
        if !picks && self.menu.is_none() && self.shelf.as_ref().is_none_or(|s| s.tab != "usage") { f.set_cursor_position(Position::new((field.x + 2 + spot.0 as u16).min(field.right().saturating_sub(2)), field.y + 1 + (spot.1 - from) as u16)) }

        let mut left = vec![Span::raw(format!(" {}", self.model)).fg(INK)];
        if self.private { left.push(Span::raw("  private").fg(Color::Yellow)) } else if self.local { left.push(Span::raw(if self.loaded { "  local, loaded" } else { "  local" }).dark_gray()) }
        if self.tokens > 0 { left.push(Span::raw(format!("  {} tokens today", self.tokens)).dark_gray()) }
        if self.top.is_some() { left.push(Span::raw("  PgDn for newer").fg(Color::Yellow)) }
        if let Some(s) = &self.shelf {
            let words = if s.sure { "^X again to forget it for good" } else if s.edit.is_some() { "Enter save  Esc back" } else { match s.tab { "memory" => "^K keep  ^R correct  ^X forget  Esc close", "history" => "Enter ask again  ^K keep  ^X forget  Esc close", _ => "Up/Down scroll  Esc close" } };
            left = vec![Span::raw(format!(" {words}")).fg(if s.sure { Color::Red } else { Color::DarkGray })];
            if !s.said.is_empty() && !s.rows.is_empty() { left.push(Span::raw(format!("  {}", s.said)).red()) }
        }
        let foot_line = if self.error.is_empty() { Line::from(left) } else { Line::from(format!(" {}", clean(&self.error).replace('\n', " "))).red() };
        let keys = Line::from(if self.shelf.is_some() { "" } else if self.busy() { "Esc stop  ^C quit " } else { "/ commands  ^C quit " }).dark_gray();
        if foot_line.width() + keys.width() < foot.width as usize { f.render_widget(Paragraph::new(keys).right_aligned(), foot) }
        f.render_widget(Paragraph::new(foot_line), foot);

        let found = self.matches();
        if let Some(on) = self.menu {
            self.popup(f, field, " Model ", self.models.iter().map(|m| format!("{} {m}", if *m == self.model { "●" } else { " " })).collect(), on);
        } else if !found.is_empty() {
            self.popup(f, field, " Commands ", found.iter().map(|c| format!("/{:<9}{}", c.0, c.1)).collect(), self.pick.min(found.len() - 1));
        }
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

async fn drive<B: Backend>(term: &mut Terminal<B>, sock: &Path, link: Link, private: bool) -> anyhow::Result<()> where B::Error: Send + Sync + 'static {
    let (tx, mut keys) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || while let Ok(e) = event::read() { if tx.send(e).is_err() { break } });
    let (found, mut lists) = tokio::sync::mpsc::unbounded_channel();
    let desk = Client::new(dome_core::runtime_dir().with_file_name("yudaemond.sock"));
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let cwd = std::env::current_dir().ok();
    let (mut app, mut link) = (App { private, ..Default::default() }, Some(link));
    loop {
        term.draw(|f| app.draw(f))?;
        let mut act = None;
        tokio::select! {
            key = keys.recv() => match key {
                None => return Ok(()),
                Some(event::Event::Paste(text)) => if app.menu.is_none() && app.question.as_ref().is_none_or(|q| q.fill) {
                    app.insert(&text);
                    if app.shelf.as_ref().is_some_and(|s| s.edit.is_none()) { act = app.list() }
                },
                Some(event::Event::Key(k)) if k.kind != KeyEventKind::Release => act = app.key(k, cwd.as_deref()),
                Some(event::Event::Mouse(m)) => match m.kind { MouseEventKind::ScrollUp => app.wheel(true), MouseEventKind::ScrollDown => app.wheel(false), _ => {} },
                Some(_) => {}
            },
            Some((asked, got)) = lists.recv() => app.fill(asked, got),
            _ = tick.tick(), if app.busy() => {}
            line = hear(&mut link) => match line {
                Some(l) => if let Ok(e) = serde_json::from_str(&l) { app.apply(e) },
                None => { link = None; app.lost() }
            },
        }
        match act {
            None => {}
            Some(Act::Quit) => return Ok(()),
            Some(Act::Send(v)) => if let Err(e) = deliver(sock, &mut link, &v).await {
                app.error = e.to_string();
                if let Some(text) = v["ask"]["text"].as_str() { app.write(text.into()) }
            },
            Some(act) => if let Some(s) = &app.shelf {
                let (tab, days, query, asked, desk, found) = (s.tab, s.days, app.input.clone(), s.asked, desk.clone(), found.clone());
                tokio::spawn(async move {
                    let done = match act { Act::Memory(method, args) => desk.internal("memory", method, &args).await.map(|_| ()), _ => Ok(()) };
                    let _ = found.send((asked, match done { Ok(()) => list(&desk, tab, &query, days).await, Err(e) => Err(e.to_string()) }));
                });
            },
        }
    }
}

pub async fn run(sock: &Path, private: bool) -> anyhow::Result<()> {
    let link = Link::open(sock).await?;
    let mut term = ratatui::try_init()?;
    let _ = execute!(std::io::stdout(), EnableBracketedPaste, Print(MOUSE.0));
    let r = drive(&mut term, sock, link, private).await;
    let _ = execute!(std::io::stdout(), Print(MOUSE.1), DisableBracketedPaste);
    ratatui::restore();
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
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| app.draw(f)).unwrap();
        t.backend().to_string()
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
        assert_eq!(a.turns[0].notes, ["reading mail"]);
        a.apply(Event::Reply { text: "Sen".into(), done: false, at: None });
        a.apply(Event::Reply { text: "t.".into(), done: false, at: None });
        let s = screen(&mut a, 60, 14);
        for part in ["› send it", "reading mail", "Sent.", "Thinking", "Esc stop"] { assert!(s.contains(part), "{part} in {s}") }
        a.apply(Event::End { id: 1, end: End::Failed, text: "No mail app.".into() });
        let s = screen(&mut a, 60, 14);
        assert!(s.contains("No mail app.") && s.contains("failed") && !s.contains("Sent."), "{s}");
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
        assert!(a.question.is_none() && a.turns[0].notes == ["Send it to Ana? Friday"]);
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
        assert_eq!((a.turns.len(), a.turns[0].reply.as_str(), a.turns[1].reply.as_str()), (2, "", "Two."), "a new session keeps the old one on screen");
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
        a.lost();
        assert!(!a.busy() && a.question.is_none());
    }

    #[test]
    fn long_text_wraps_and_scrolls() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(wrap("界界界", 4), ["界界", "界"]);
        assert_eq!(rows("abc\n", 4, 3).1, (0, 1));
        let mut a = started();
        a.apply(Event::Reply { text: (0..80).map(|i| format!("line {i}\n")).collect(), done: true, at: None });
        assert!(screen(&mut a, 40, 20).contains("line 79"));
        press(&mut a, KeyCode::PageUp);
        assert!(!screen(&mut a, 40, 20).contains("line 79"));
        for _ in 0..9 { press(&mut a, KeyCode::PageDown); }
        assert!(a.top.is_none());
    }

    #[test]
    fn any_size_draws() {
        let mut a = started();
        a.apply(Event::Models { now: "home".into(), local: true, loaded: true, list: vec!["default".into(), "home".into()] });
        a.apply(confirm(1, &["A long choice that does not fit", "界界", "x"], false));
        a.insert("some text\nthat is long enough to wrap 界界界界");
        a.insert("/");
        for menu in [None, Some(1)] { a.menu = menu; for w in 1..50 { for h in 1..16 { screen(&mut a, w, h); } } }
    }

    #[test]
    fn the_menu_picks_a_model() {
        let mut a = App::default();
        a.apply(Event::Models { now: "default".into(), local: false, loaded: false, list: vec!["default".into(), "home".into()] });
        hold(&mut a, 'o');
        press(&mut a, KeyCode::Down);
        assert_eq!(press(&mut a, KeyCode::Enter), Some(Act::Send(json!({"model": "home"}))));
    }

    #[test]
    fn a_narrow_welcome_wraps_and_an_error_is_said_once() {
        let mut a = App::default();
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
    fn the_wheel_scrolls_what_is_shown() {
        let mut a = started();
        a.apply(Event::Reply { text: (0..80).map(|i| format!("line {i}\n")).collect(), done: true, at: None });
        screen(&mut a, 40, 20);
        a.wheel(true);
        assert!(!screen(&mut a, 40, 20).contains("line 79") && screen(&mut a, 40, 20).contains("line 76"));
        a.wheel(false);
        assert!(a.top.is_none(), "the end follows new text again");
        a.key(KeyEvent::new(KeyCode::Home, KeyModifiers::CONTROL), None);
        assert!(screen(&mut a, 40, 20).contains("send it"));
        a.browse("history", "");
        a.fill(a.asks, Ok(Found::Rows((0..30).map(|i| Row { id: i, title: format!("ask {i}"), ..Default::default() }).collect())));
        screen(&mut a, 40, 20);
        a.wheel(false);
        assert_eq!(a.shelf.as_ref().unwrap().on, 1);
        press(&mut a, KeyCode::PageDown);
        assert!(a.shelf.as_ref().unwrap().on > 3);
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
        for _ in 0..9 { a.wheel(false); screen(&mut a, 80, 16); }
        assert!(screen(&mut a, 80, 16).contains("tiny"));
        a.wheel(true);
        assert!(a.shelf.as_ref().unwrap().top > 0);
        assert_eq!(press(&mut a, KeyCode::Right), Some(Act::List));
        assert_eq!((a.shelf.as_ref().unwrap().days, a.shelf.as_ref().unwrap().top), (30, 0));
        typed(&mut a, "x");
        assert!(a.input.is_empty());
        for w in 1..60 { for h in 1..16 { screen(&mut a, w, h); } }
    }
}
