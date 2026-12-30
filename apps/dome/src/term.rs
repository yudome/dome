use crate::{Dome, Lupa, look::*, view::BAR};
use rune::{Color, Drag, El, GridRow, Ime, Key, KeyEvent, Mods, Phase, PointerButton, Span, TextStyle, Tx, WheelEvent, col, el, grid, row};
use serde_json::{Value, json};
use std::{rc::Rc, time::{Duration, Instant}};

const CELL: [f32; 2] = [8.4, 18.0];
const TYPE: TextStyle = TextStyle::new(14.0, 400.0).lh(CELL[1]).mono();
const LONGEST: usize = 200_000;
const DOUBLE: Duration = Duration::from_millis(400);
const BOLD: u64 = 1;
const ITALIC: u64 = 2;
const FAINT: u64 = 4;
const INVERSE: u64 = 16;
const UNDERLINE: u64 = 7 << 8;

#[derive(Default)]
pub struct Term { pub on: bool, asked: bool, pub tabs: Vec<u64>, pub open: Option<u64>, pub title: String, pub trouble: String, pub rows: Vec<Rc<GridRow>>, pub cursor: Option<[u16; 2]>, pub size: [u16; 2], last: Option<u64>, begun: bool, wheel: f32, pub copied: Option<String>, pressed: Option<(Instant, [u16; 2], u8)>, held: Option<[u16; 2]> }

fn paper() -> Look { Look::new(&VIOLET, true) }

fn drawn(runs: &Value, k: &Look) -> GridRow {
    let (mut text, mut width, mut spans, mut fills, mut cells) = (String::new(), 0usize, vec![], vec![], vec![]);
    for r in runs.as_array().into_iter().flatten() {
        let n = |i: usize| r[i].as_i64().unwrap_or(0);
        let (at, wide, words, flags) = (n(0).clamp(0, 4096) as usize, n(1).clamp(1, 4096) as usize, r[2].as_str().unwrap_or(""), n(5) as u64);
        let color = |i: usize| u32::try_from(n(i)).ok().map(Color::srgb);
        let (mut front, mut back) = (color(3), color(4));
        if flags & INVERSE != 0 { (front, back) = (Some(back.unwrap_or(k.bg)), Some(front.unwrap_or(k.ink))) }
        if flags & FAINT != 0 { front = Some(mix(front.unwrap_or(k.ink), back.unwrap_or(k.bg), 0.4)) }
        if let Some(c) = back { fills.push((at as u16, (at + wide) as u16, c)) }
        while width < at { text.push(' '); width += 1 }
        let start = text.len();
        if words.chars().count() == wide { text.push_str(words) } else {
            text.extend(std::iter::repeat_n(' ', wide));
            cells.push((at as u16, wide as u16, words.to_string(), front.unwrap_or(k.ink)));
        }
        width = at + wide;
        let mut s = Span::new(start, text.len());
        (s.color, s.italic) = (front, flags & ITALIC != 0);
        if flags & BOLD != 0 { s.weight = Some(700.0) }
        if flags & UNDERLINE != 0 { s.underline = Some(front.unwrap_or(k.ink)) }
        spans.push(s);
    }
    let row = fills.into_iter().fold(GridRow::new(text, spans, TYPE).color(k.ink), |r, (a, b, c)| r.fill(a, b, c));
    cells.into_iter().fold(row, |r, (at, wide, words, c)| r.cell(at, wide, words, TYPE, c))
}

fn held(m: Mods) -> u8 { u8::from(m.shift) | u8::from(m.ctrl) << 1 | u8::from(m.alt) << 2 }

fn order(k: &KeyEvent, base: Option<char>, mac: bool) -> Option<Value> {
    let m = k.mods;
    let mods = held(m);
    let press = |name: &str| Some(json!({"press": name, "mods": mods}));
    match &k.key {
        Key::Command(_) if mac && !m.ctrl => None,
        Key::Command(c) => press(&c.to_string()),
        Key::Text(t) if m.ctrl && !(m.alt && !mac) || m.alt && !mac && !m.ctrl => press(&base.map_or_else(|| t.to_lowercase(), |c| c.to_lowercase().to_string())),
        Key::Text(t) => Some(json!({"text": t})),
        Key::Enter => press("Enter"), Key::Backspace => press("Backspace"), Key::Delete => press("Delete"), Key::Tab => press("Tab"), Key::Escape => press("Escape"), Key::Insert => press("Insert"),
        Key::Left => press("ArrowLeft"), Key::Right => press("ArrowRight"), Key::Up => press("ArrowUp"), Key::Down => press("ArrowDown"),
        Key::Home => press("Home"), Key::End => press("End"), Key::PageUp => press("PageUp"), Key::PageDown => press("PageDown"),
        Key::Function(n @ 1..=12) => press(&format!("F{n}")),
        _ => None,
    }
}

impl Lupa {
    pub fn show_term(&mut self) { self.term.on = true; self.say(json!({"term": {"list": true}})) }

    pub fn hide_term(&mut self) { if self.term.on { self.lose_term(); self.say(json!({"term": {"leave": true}})) } }

    pub fn lose_term(&mut self) { (self.term.on, self.term.begun) = (false, false); self.shut() }

    fn shut(&mut self) { (self.term.open, self.term.cursor) = (None, None); self.term.rows.clear(); self.term.title.clear() }

    pub fn open_term(&mut self, id: Option<u64>) {
        self.shut();
        self.term.trouble.clear();
        let size = if self.term.size[0] == 0 { [80, 24] } else { self.term.size };
        self.say(json!({"term": match id { Some(id) => json!({"open": id, "size": size}), None => json!({"new": size}) }}));
    }

    pub fn told_term(&mut self, v: &Value) {
        if !self.term.on { return }
        if let Some(why) = v["trouble"].as_str() { self.shut(); self.term.trouble = why.into() }
        if let Some(id) = v["taken"].as_u64().filter(|id| self.term.open == Some(*id)) { self.shut(); self.term.trouble = format!("Terminal {id} is open on another computer.") }
        if let Some(tabs) = v.get("tabs") {
            self.term.tabs = serde_json::from_value(tabs.clone()).unwrap_or_default();
            if let Some(id) = v["open"].as_u64() { (self.term.open, self.term.last) = (Some(id), Some(id)); self.focus = Some("terminal"); if self.term.size[0] > 0 { self.tell_term(json!({"size": self.term.size})) } }
            else if !std::mem::replace(&mut self.term.begun, true) || self.term.open.is_some_and(|id| !self.term.tabs.contains(&id)) {
                let last = self.term.last.filter(|id| self.term.tabs.contains(id)).or(self.term.tabs.last().copied());
                if last.is_some() || v.get("ended").is_none() && self.term.open.is_none() { self.open_term(last) } else { self.shut() }
            }
        }
        if v["id"].as_u64().is_some_and(|id| self.term.open == Some(id)) {
            if let Some(text) = v["copied"].as_str() { if std::mem::take(&mut self.term.asked) { self.term.copied = Some(text.into()) } } else { self.told_frame(&v["frame"]) }
        }
    }

    fn told_frame(&mut self, f: &Value) {
        let k = paper();
        let count = f["rows"].as_u64().unwrap_or(0).min(1024) as usize;
        if f["all"] == true { self.term.rows.clear() }
        self.term.rows.resize_with(count, || Rc::new(GridRow::new("", vec![], TYPE)));
        for l in f["lines"].as_array().into_iter().flatten() { if let Some(r) = l[0].as_u64().and_then(|y| self.term.rows.get_mut(y as usize)) { *r = Rc::new(drawn(&l[1], &k)) } }
        self.term.cursor = (f["cursor"][2] == true).then(|| [0, 1].map(|i| f["cursor"][i].as_u64().unwrap_or(0) as u16));
        self.term.title = f["title"].as_str().unwrap_or("").chars().take(80).collect();
        self.tell_term(json!({"done": f["n"]}));
    }

    fn tell_term(&self, v: Value) { self.say(json!({"term": {"do": v}})) }

    fn paste_term(&mut self, text: &str) {
        if text.len() > LONGEST { self.term.trouble = "That is too much to paste at once. Copy it as a file instead.".into() } else if !text.is_empty() { self.term.trouble.clear(); self.tell_term(json!({"paste": text})) }
    }

    fn fit_term(&mut self, w: f32, h: f32) {
        let size = [(w / CELL[0]).floor().clamp(2.0, 512.0) as u16, (h / CELL[1]).floor().clamp(1.0, 256.0) as u16];
        if size != self.term.size { self.term.size = size; if self.term.open.is_some() { self.tell_term(json!({"size": size})) } }
    }

    fn spot(&self, x: f32, y: f32) -> [u16; 2] { [(x / CELL[0]).clamp(0.0, f32::from(self.term.size[0].max(1) - 1)) as u16, (y / CELL[1]).clamp(0.0, f32::from(self.term.size[1].max(1) - 1)) as u16] }

    fn point_term(&mut self, phase: Phase, at: [u16; 2], button: u8, mods: u8, now: Instant) {
        let what = match phase {
            Phase::Down => {
                let clicks = self.term.pressed.filter(|p| p.1 == at && now - p.0 < DOUBLE).map_or(1, |p| p.2 % 3 + 1);
                (self.term.pressed, self.term.held) = (Some((now, at, clicks)), Some(at));
                "down"
            }
            Phase::Move if self.term.held == Some(at) => return,
            Phase::Move => { self.term.held = Some(at); "move" }
            Phase::Up => { self.term.held = None; "up" }
        };
        self.tell_term(json!({"mouse": {"do": what, "at": at, "button": button, "mods": mods, "clicks": self.term.pressed.map_or(1, |p| p.2)}}));
    }

    fn wheel_term(&mut self, dy: f32, at: [u16; 2], mods: u8) {
        self.term.wheel += dy / CELL[1];
        let lines = self.term.wheel.trunc();
        if lines != 0.0 { self.term.wheel -= lines; self.tell_term(json!({"mouse": {"do": "wheel", "rows": -lines as i64, "at": at, "mods": mods}})) }
    }
}

pub fn composed(s: &mut Dome, e: &Ime, tx: &mut Tx) -> bool {
    if tx.focused() != Some("terminal") { return false }
    if let Ime::Commit(t) = e { s.tell_term(json!({"text": t})) }
    true
}

fn typed(s: &mut Dome, k: &KeyEvent, tx: &mut Tx) -> bool {
    let mac = cfg!(target_os = "macos");
    if k.is_command('v') && (mac && !k.mods.ctrl || k.mods.shift) { tx.read_clipboard(|s: &mut Dome, c, _| s.paste_term(c.text())); return true }
    if k.is_command('c') && (mac && !k.mods.ctrl || k.mods.shift) { s.term.asked = true; s.tell_term(json!({"copy": true})); return true }
    let Some(v) = order(k, tx.key_base(), mac) else { return false };
    s.tell_term(v);
    true
}

pub fn term(s: &Dome, k: &Look) -> El {
    let t = &s.term;
    let mut bar = row().key("term-bar").w_full().gap(GAP).flex_wrap().center_y().px(PAD);
    for id in t.tabs.iter().copied() {
        let (key, name) = (format!("term-{id}"), format!("Terminal {id}"));
        bar = bar.child(if t.open == Some(id) { full(&key, &name, k.field, k.on, k) } else { quiet(&key, &name, k.ink, k) }.on_press(move |s: &mut Dome| s.open_term(Some(id))));
    }
    bar = bar.child(quiet("term-new", "New", k.ink, k).label("New terminal").on_press(|s: &mut Dome| s.open_term(None)));
    if let Some(id) = t.open { bar = bar.child(quiet("term-end", "Close", k.ink, k).label("Close this terminal").on_press(move |s: &mut Dome| s.say(json!({"term": {"end": id}})))) }
    bar = bar.child(el().grow(1.0)).child(words(if t.trouble.is_empty() { t.title.as_str() } else { t.trouble.as_str() }, SMALL, k.ink.alpha(0.74)).truncate());
    let dark = paper();
    let mut page = grid(t.size[0].max(2), CELL[0], CELL[1], t.rows.clone()).key("terminal").label("Terminal").w_full().h(0.0).grow(1.0).focusable(true)
        .on_layout(|s: &mut Dome, r| s.fit_term(r[2], r[3]))
        .on_key(typed)
        .pointer_buttons([PointerButton::Secondary, PointerButton::Middle])
        .on_drag(|s: &mut Dome, d: &mut Drag, tx: &mut Tx| {
            let button = match tx.button() { PointerButton::Secondary => 2, PointerButton::Middle => 3, _ => 1 };
            if d.phase == Phase::Down { tx.focus("terminal", false) }
            let at = s.spot(d.x, d.y);
            s.point_term(d.phase, at, button, held(tx.mods()), Instant::now());
        })
        .on_wheel(|s: &mut Dome, e: WheelEvent, tx: &mut Tx| { let at = s.spot(e.x, e.y); s.wheel_term(e.dy, at, held(e.mods)); tx.live_only(); true });
    if let (Some([x, y]), Some(_)) = (t.cursor, t.open) { page = page.grid_caret(x, y).grid_caret_color(dark.ink.alpha(0.5)).ime_cursor() }
    let sheet = col().w_full().h(0.0).grow(1.0).padding(PAD).radius(20.0).fill(dark.bg).child(page);
    col().key("term").w_full().h_full().pt(BAR + GAP).gap(GAP).child(bar).child(col().w_full().h(0.0).grow(1.0).px(GAP).pb(GAP).child(sheet))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    fn key(key: Key, f: impl Fn(&mut Mods)) -> KeyEvent { let mut mods = Mods::default(); f(&mut mods); KeyEvent { key, mods } }

    #[test]
    fn keys_become_what_the_shell_expects() {
        assert_eq!(order(&key(Key::Text("é".into()), |_| {}), None, true), Some(json!({"text": "é"})));
        assert_eq!(order(&key(Key::Text("C".into()), |m| (m.ctrl, m.shift) = (true, true)), Some('c'), true), Some(json!({"press": "c", "mods": 3})));
        assert_eq!(order(&key(Key::Command('c'), |m| (m.ctrl, m.cmd) = (true, true)), None, false), Some(json!({"press": "c", "mods": 2})));
        assert_eq!(order(&key(Key::Command('c'), |m| m.cmd = true), None, true), None, "the Mac keeps its own shortcuts");
        assert_eq!(order(&key(Key::Text("@".into()), |m| (m.ctrl, m.alt) = (true, true)), Some('2'), false), Some(json!({"text": "@"})), "AltGr types");
        assert_eq!(order(&key(Key::Text("|".into()), |m| m.alt = true), Some('7'), true), Some(json!({"text": "|"})), "Option types on a Mac");
        assert_eq!(order(&key(Key::Up, |_| {}), None, true), Some(json!({"press": "ArrowUp", "mods": 0})));
    }

    #[test]
    fn a_line_keeps_its_columns() {
        let r = drawn(&json!([[2, 2, "ab", 255, -1, 1], [4, 2, "你", -1, 65280, 0], [7, 1, "x", -1, -1, 16]]), &paper());
        assert_eq!(r.text(), "  ab   x");
        assert_eq!((r.cell_count(), r.fill_count()), (1, 2));
    }

    #[test]
    fn clicks_in_one_place_mark_a_word_then_a_line() {
        let mut l = Lupa::default();
        l.term.size = [80, 24];
        assert_eq!((l.spot(0.0, 0.0), l.spot(9999.0, 9999.0), l.spot(9.0, 19.0)), ([0, 0], [79, 23], [1, 1]));
        let t = Instant::now();
        let mut click = |at, ms| { l.point_term(Phase::Down, at, 1, 0, t + Duration::from_millis(ms)); l.point_term(Phase::Up, at, 1, 0, t); l.term.pressed.unwrap().2 };
        assert_eq!([click([1, 1], 0), click([1, 1], 200), click([1, 1], 400), click([1, 1], 600), click([2, 1], 700), click([2, 1], 1500)], [1, 2, 3, 1, 1, 1]);
    }

    #[test]
    fn a_window_measured_while_the_terminal_opens_still_counts() {
        let mut l = Lupa::default();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        (l.line, l.term.on) = (Some(tx), true);
        l.open_term(None);
        l.fit_term(CELL[0] * 191.0, CELL[1] * 50.0);
        l.told_term(&json!({"tabs": [1], "open": 1}));
        let said: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok().flatten()).collect();
        assert_eq!(said, [json!({"term": {"new": [80, 24]}}), json!({"term": {"do": {"size": [191, 50]}}})]);
    }

    #[test]
    fn frames_change_only_their_lines_and_a_closed_tab_opens_the_next() {
        let mut l = Lupa::default();
        l.term.on = true;
        l.told_term(&json!({"tabs": [1, 2], "open": 2}));
        l.told_term(&json!({"id": 2, "frame": {"n": 1, "all": true, "rows": 2, "cursor": [1, 0, true], "title": "box", "lines": [[0, [[0, 1, "a", -1, -1, 0]]], [1, [[0, 1, "b", -1, -1, 0]]]]}}));
        l.told_term(&json!({"id": 2, "frame": {"n": 2, "all": false, "rows": 2, "cursor": [1, 0, false], "title": "box", "lines": [[1, [[0, 1, "c", -1, -1, 0]]], [9, []]]}}));
        l.told_term(&json!({"id": 1, "frame": {"n": 3, "all": true, "rows": 1}}));
        assert_eq!(l.term.rows.iter().map(|r| r.text().to_string()).collect::<Vec<_>>(), ["a", "c"]);
        assert_eq!((l.term.cursor, l.term.title.as_str()), (None, "box"));
        l.told_term(&json!({"tabs": [1], "ended": 2}));
        assert_eq!((l.term.open, l.term.rows.len()), (None, 0));
    }
}
