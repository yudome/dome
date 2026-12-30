use ratatui::{backend::IntoCrossterm, buffer::{Buffer, Cell}, crossterm::{Command, style::{Attribute, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor}}, layout::Rect, style::{Color, Modifier}, text::Line, widgets::Widget};
use std::fmt::Write;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row { text: String, wide: usize }

fn put(out: &mut String, c: impl Command) { let _ = c.write_ansi(out); }

fn style(out: &mut String, c: &Cell) {
    put(out, SetAttribute(Attribute::Reset));
    put(out, ResetColor);
    if c.fg != Color::Reset { put(out, SetForegroundColor(c.fg.into_crossterm())) }
    if c.bg != Color::Reset { put(out, SetBackgroundColor(c.bg.into_crossterm())) }
    if c.modifier.contains(Modifier::BOLD) { put(out, SetAttribute(Attribute::Bold)) }
    if c.modifier.contains(Modifier::REVERSED) { put(out, SetAttribute(Attribute::Reverse)) }
}

pub fn rows(buf: &Buffer) -> Vec<Row> {
    let wide = buf.area.width as usize;
    if wide == 0 { return vec![] }
    buf.content.chunks(wide).map(|cells| {
        let plain = |c: &Cell| c.symbol() == " " && c.bg == Color::Reset && !c.modifier.contains(Modifier::REVERSED);
        let end = cells.iter().rposition(|c| !plain(c)).map_or(0, |i| i + 1);
        let (mut text, mut last, mut skip, mut full) = (String::new(), Cell::EMPTY, 0, 0);
        for c in &cells[..end] {
            if skip > 0 { skip -= 1; continue }
            if (c.fg, c.bg, c.modifier) != (last.fg, last.bg, last.modifier) { style(&mut text, c); last = c.clone() }
            let cell = Line::raw(c.symbol()).width().max(1);
            (skip, full) = (cell - 1, full + cell);
            text.push_str(c.symbol());
        }
        if (last.fg, last.bg, last.modifier) != (Color::Reset, Color::Reset, Modifier::empty()) { style(&mut text, &Cell::EMPTY) }
        Row { text, wide: full }
    }).collect()
}

pub fn sheet(lines: Vec<Line>, wide: u16) -> Vec<Row> {
    let mut buf = Buffer::empty(Rect::new(0, 0, wide, 1));
    lines.into_iter().flat_map(|line| {
        buf.reset();
        line.render(Rect::new(1.min(wide), 0, wide.saturating_sub(2), 1), &mut buf);
        rows(&buf)
    }).collect()
}

pub struct Paper { view: Vec<Row>, at: (usize, usize), top: usize, high: usize, torn: bool }

impl Paper {
    pub fn new(top: usize, high: usize) -> Self { Self { view: vec![], at: (0, 0), top, high, torn: false } }

    pub fn floor(&self) -> usize { if self.top + self.view.len() >= self.high { self.high.saturating_sub(self.top) } else { 0 } }

    pub fn resize(&mut self, wide: usize, high: usize) {
        let wide = wide.max(1);
        let low = self.floor() > 0;
        self.at = (self.at.0 % wide, self.view.iter().take(self.at.1).map(|r| r.wide.div_ceil(wide).max(1)).sum::<usize>() + self.at.0 / wide);
        self.top = if low { high } else { self.top.min(high.saturating_sub(1)) };
        (self.high, self.torn) = (high, true);
        self.view.clear();
    }

    pub fn clear(&mut self) -> &'static str {
        (self.view, self.at, self.top) = (vec![], (0, 0), 0);
        "\x1b[H\x1b[2J"
    }

    pub fn write(&mut self, past: Vec<Row>, view: Vec<Row>, spot: Option<(usize, usize)>) -> String {
        let at = spot.unwrap_or((0, view.len().saturating_sub(1)));
        if past.is_empty() && view == self.view && at == self.at && !self.torn { return String::new() }
        let mut out = String::from("\x1b[?2026h\x1b[?25l\x1b[?7l\r");
        if self.at.1 > 0 { let _ = write!(out, "\x1b[{}A", self.at.1); }
        if self.torn { out.push_str("\x1b[J") }
        let all = past.len() + view.len();
        for (i, row) in past.iter().chain(&view).enumerate() {
            if i > 0 { out.push_str("\r\n") }
            if !past.is_empty() || self.view.get(i) != Some(row) { out.push_str("\x1b[2K"); put(&mut out, Print(&row.text)) }
        }
        let mut here = all.saturating_sub(1);
        if self.view.len() > all.max(1) { out.push_str("\r\n\x1b[J"); here += 1 }
        let want = past.len() + at.1;
        if here > want { let _ = write!(out, "\x1b[{}A", here - want); }
        out.push('\r');
        if at.0 > 0 { let _ = write!(out, "\x1b[{}C", at.0); }
        out.push_str("\x1b[?7h");
        if spot.is_some() { out.push_str("\x1b[?25h") }
        out.push_str("\x1b[?2026l");
        self.top = (self.top + past.len()).min(self.high.saturating_sub(view.len()));
        (self.view, self.at, self.torn) = (view, at, false);
        out
    }
}
