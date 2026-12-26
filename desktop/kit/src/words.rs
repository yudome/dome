use crate::{Color, Motion, Node, glide, Place, Size, Style, part::{Slot, part}, theme::scale};
use rune::{Align, El, Span, tok::TextStyle};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

type Words = Rc<dyn Fn(u32) -> String>;

pub struct Text { slot: Slot, text: String, style: Style, color: Color, across: Place, lines: usize, own_ink: bool, within: Option<Size>, tight: bool, plain: bool, motion: Option<Motion>, moving: Option<(Motion, Words)>, flush: bool, middle: bool, start: bool, fit: Option<(Size, Size)>, shown_in: Option<String>, under: Option<(usize, Size, usize)>, runs: Vec<Span> }
part!(Text);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run { pub text: String, pub bold: bool, pub italic: bool, pub underline: bool }

const BOLD: f32 = 700.0;

impl Text {
    #[track_caller]
    pub fn new(text: impl Into<String>) -> Self {
        Self { slot: Slot::new("Text"), text: text.into(), style: crate::text::BODY, color: crate::color::TEXT, across: Place::Start, lines: 1, own_ink: false, within: None, tight: false, plain: false, motion: None, moving: None, flush: false, middle: false, start: false, fit: None, shown_in: None, under: None, runs: vec![] }
    }
    #[track_caller]
    pub fn rich(runs: impl IntoIterator<Item = Run>) -> Self {
        let (mut text, mut marks) = (String::new(), vec![]);
        for r in runs {
            let from = text.len();
            text.push_str(&r.text);
            let mut span = Span::new(from, text.len());
            if r.bold { span = span.weight(BOLD) }
            if r.italic { span = span.italic() }
            if r.underline { span.underline = Some(rune::Color::WHITE) }
            if r.bold || r.italic || r.underline { marks.push(span) }
        }
        Self { runs: marks, ..Self::new(text) }
    }
    pub fn style(mut self, s: Style) -> Self { self.style = s; self }
    pub fn color(mut self, c: Color) -> Self { self.color = c; self }
    pub fn across(mut self, p: Place) -> Self { self.across = p; self }
    pub fn lines(mut self, most: usize) -> Self { self.lines = most; self }
    pub fn wrap(self) -> Self { self.lines(usize::MAX) }
    pub fn from_ink(mut self) -> Self { self.flush = true; self }
    pub fn by_own_ink(mut self) -> Self { self.own_ink = true; self }
    pub fn within(mut self, high: Size) -> Self { self.within = Some(high); self }
    pub fn tight(mut self) -> Self { self.tight = true; self }
    pub fn cut_middle(mut self) -> Self { self.middle = true; self }
    pub fn cut_start(mut self) -> Self { self.start = true; self }
    pub fn fit(mut self, width: Size, least: Size) -> Self { self.fit = Some((width, least)); self }
    pub fn shown_in(mut self, font: impl Into<String>) -> Self { self.shown_in = Some(font.into()); self }
    pub fn under(mut self, at: usize, step: Size, count: usize) -> Self { self.under = Some((at, step, count)); self }
    pub fn plain_edges(mut self) -> Self { self.plain = true; self }
    pub fn motion(mut self, m: Motion) -> Self { self.motion = Some(m); self }
    #[track_caller]
    pub fn moving(every: Motion, words: impl Fn(u32) -> String + 'static) -> Self { Self { moving: Some((every, Rc::new(words))), ..Self::new("") } }
}

thread_local! { static DRAWN: RefCell<HashMap<(String, String), [f32; 4]>> = RefCell::default(); }

const KEPT: usize = 512;
const BULLET: char = '\u{2022}';
const FAINT: f32 = 0.05;

pub(crate) fn drawn(text: &str, font: TextStyle, scale: f32) -> [f32; 4] {
    let key = (text.to_string(), format!("{scale} {font:?}"));
    if let Some(ink) = DRAWN.with(|d| d.borrow().get(&key).copied()) { return ink }
    let mut quads = vec![];
    let mut system = rune::text::TextSystem::for_child_surface();
    system.glyphs(text, font, scale, [0.0; 2], &mut quads);
    let edges = quads.iter().filter_map(|q| match &q.outline {
        Some(o) => {
            let ([x, y, w, h], [_, cap_y, _, cap]) = (rune::text::ink(text, font)?.bounds, rune::text::ink("H", font)?.bounds);
            let base = cap_y + cap;
            let top = o.pen[1] + (y - base) * scale;
            Some([x * scale, top, (x + w) * scale, top + h * scale])
        }
        None => mask_edges(q, system.atlas.page_data(q.atlas_page())?),
    });
    let ink = edges.reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]).unwrap_or_default();
    DRAWN.with(|d| { let mut d = d.borrow_mut(); if d.len() >= KEPT { d.clear() } d.insert(key, ink) });
    ink
}

fn mask_edges(q: &rune::text::GlyphQuad, page: &[u8]) -> Option<[f32; 4]> {
    let ([x, y, w, h], [u, v], wide) = (q.rect, q.atlas_uv(), rune::text::ATLAS_SIZE as usize);
    let (w, h, u, v) = (w as usize, h as usize, u as usize, v as usize);
    let cover = |c: usize, r: usize| page.get((v + r) * wide + u + c).map_or(0.0, |a| f32::from(*a) / 255.0);
    let rows: Vec<f32> = (0..h).map(|r| (0..w).map(|c| cover(c, r)).fold(0.0, f32::max)).collect();
    let columns: Vec<f32> = (0..w).map(|c| (0..h).map(|r| cover(c, r)).fold(0.0, f32::max)).collect();
    let span = |all: &[f32]| {
        let (first, last) = (all.iter().position(|c| *c > 0.05)?, all.iter().rposition(|c| *c > 0.05)?);
        Some((first as f32 + 1.0 - all[first], last as f32 + all[last]))
    };
    let ((top, bottom), (left, right)) = (span(&rows)?, span(&columns)?);
    Some([x + left, y + top, x + right, y + bottom])
}

pub(crate) fn seat(sample: &str, font: TextStyle, even: bool) -> (TextStyle, [f32; 2]) {
    let scale = scale();
    let line = (font.line_px() * scale).round();
    let [_, top, _, bottom] = drawn(sample, font.lh(line / scale), scale);
    let line = if !even || (line - (bottom - top).round()) % 2.0 == 0.0 { line } else { line + 1.0 };
    let font = font.lh(line / scale);
    let [left, top, right, bottom] = drawn(sample, font, scale);
    let wide = rune::text::measure(sample, &[], font, None).0 * scale;
    (font, [(wide - left - right) / 2.0 / scale, (line - top - bottom) / 2.0 / scale])
}

fn matched(name: &str, font: TextStyle) -> TextStyle {
    let line = font.line_px();
    let other = font.family(rune::tok::Family::intern(name));
    let x = |font| rune::text::ink("x", font).map_or(0.0, |ink| ink.bounds[3]);
    let size = (font.size * (x(font) / x(other).max(1.0)).clamp(0.7, 1.4)).round();
    TextStyle { size, ..other }.lh(line)
}

fn fitted(text: &str, font: TextStyle, width: f32, least: f32) -> TextStyle {
    let line = font.line_px();
    let mut font = font;
    while font.size > least && rune::text::measure(text, &[], font, None).0 > width { font = TextStyle { size: (font.size - 1.0).max(least), ..font }.lh(line) }
    font
}

fn within(high: Size, font: TextStyle) -> (TextStyle, f32) {
    let scale = scale();
    let font = font.lh((font.line_px() * scale).round() / scale);
    let [_, top, _, bottom] = drawn("H", font, scale).map(f32::round);
    (font, (((high.px() * scale).round() - bottom + top) / 2.0 + FAINT).round() / scale - top / scale)
}

pub(crate) fn paint(e: El, place: &str, color: Color, motion: Option<Motion>) -> El {
    let e = e.color(color.paint());
    match motion { Some(m) => e.live_text_color(glide::color(place, color.paint(), m.plays())), None => e }
}

impl<S> From<Text> for Node<S> {
    fn from(mut t: Text) -> Self {
        let talk = t.moving.take().map(|(every, words)| {
            let every = every.spring().duration;
            let talk = glide::kept(&format!("{} words {every}", t.slot.place()), || glide::Talk::new(every));
            t.text = talk.say(words);
            glide::drawn(talk.clone());
            talk
        });
        let live = |e: El| match &talk { Some(talk) => glide::starts(e.live_text(&talk.now)), None => e };
        t.text = crate::level::sample(t.text);
        let mut letters = t.text.chars();
        t.own_ink |= letters.next().is_some_and(|c| !c.is_alphanumeric() && (letters.next().is_none() || t.text.chars().all(|c| c == BULLET)));
        let mut font = t.style.font();
        if let Some(name) = &t.shown_in { font = matched(name, font) }
        if let Some((width, least)) = t.fit { font = fitted(&t.text, font, width.px(), least.px()) }
        if let Some(high) = t.within {
            let ((font, down), scale) = (within(high, font), scale());
            let wide = (rune::text::measure(&t.text, &[], font, None).0 * scale).round() / scale;
            let left = if t.flush { -drawn(&t.text, font, scale)[0].round() / scale } else { 0.0 };
            let e = paint(live(rune::text(t.text).font(font).nowrap()).offset(left, down), &t.slot.place(), t.color, t.motion);
            let e = if t.plain { e.cache() } else { e };
            return Node::new(t.slot.put(crate::part::row().items_start().w(wide + left).h(high.px()).paint_contained_self()).child(e));
        }
        if t.tight {
            let scale = scale();
            let [_, top, _, bottom] = drawn(&t.text, font, scale);
            let (top, bottom) = (top.floor(), bottom.ceil());
            let wide = (rune::text::measure(&t.text, &[], font, None).0 * scale).round() / scale;
            let e = paint(live(rune::text(t.text).font(font).nowrap()).offset(0.0, -top / scale), &t.slot.place(), t.color, t.motion);
            return Node::new(t.slot.put(crate::part::row().items_start().w(wide).h((bottom - top) / scale).paint_contained_self()).child(e));
        }
        let under = t.under.map(|(at, step, count)| {
            let (step, scale) = (step.px(), scale());
            let all = step * count as f32;
            let wide = ((rune::text::measure(&t.text, &[], font, None).0 * scale).ceil() / scale).min(all);
            let left = (at as f32 * step + (step - wide) / 2.0).min(all - wide).max(0.0);
            (all, (left * scale).round() / scale, wide)
        });
        let (font, up) = if t.own_ink { seat(&t.text, font, true) } else { let (f, up) = seat("H", font, true); (f, [0.0, up[1]]) };
        for r in &mut t.runs { if r.underline.is_some() { r.underline = Some(t.color.paint()) } }
        let words = if t.runs.is_empty() { rune::text(t.text) } else { rune::rich(t.text, t.runs) };
        let mut e: El = live(words.font(font)).offset(up[0], up[1]);
        e = match t.lines { 1 if t.fit.is_some() => e.nowrap(), 1 if t.middle => e.truncate_middle(), 1 if t.start => e.truncate_head(), 1 => e.truncate(), usize::MAX => e.wrap(), n => e.max_lines(n) };
        e = match t.across { Place::Middle => e.align(Align::Center), Place::End => e.align(Align::End), _ => e };
        e = paint(e, &t.slot.place(), t.color, t.motion);
        if t.plain { e = e.cache() }
        if let Some((all, left, wide)) = under { return Node::new(t.slot.put(crate::part::row().w(all).pl(left)).child(e.w(wide))) }
        Node::new(t.slot.put(crate::part::col().shrink().max_w_full()).child(e.w_full()))
    }
}

pub(crate) fn lines(text: &str, style: Style, width: Size) -> usize {
    let font = style.font();
    (rune::text::measure(text, &[], font, Some(width.px())).1 / font.line_px()).round() as usize
}

pub(crate) fn room(text: &str, style: Style, most: f32) -> (f32, usize) {
    let font = style.font();
    let wide = |room| rune::text::measure(text, &[], font, room);
    (wide(None).0.ceil(), (wide(Some(most)).1 / font.line_px()).round() as usize)
}

const TALL: f32 = 40.0;

pub(crate) fn sheet(letters: &str, font: TextStyle, across: u32) -> Result<crate::Picture, String> {
    let font = TextStyle { size: TALL * 0.8, ..font }.lh(TALL);
    let wide = rune::text::measure("M", &[], font, None).0.ceil().max(1.0) as usize;
    let (tall, across) = (TALL as usize, across as usize);
    let down = letters.chars().count().div_ceil(across.max(1));
    let mut rgba = vec![[255, 255, 255, 0]; across * wide * down * tall];
    let mut system = rune::text::TextSystem::for_child_surface();
    for (i, c) in letters.chars().enumerate() {
        let mut quads = vec![];
        system.glyphs(&c.to_string(), font, 1.0, [0.0; 2], &mut quads);
        for q in &quads {
            let ([x, y, w, h], [u, v]) = (q.rect, q.atlas_uv());
            let Some(page) = system.atlas.page_data(q.atlas_page()).filter(|_| q.outline.is_none()) else { return Err(format!("the font has no picture of {c:?}")) };
            for row in 0..h as usize {
                for column in 0..w as usize {
                    let (to_x, to_y) = (x as isize + column as isize, y as isize + row as isize);
                    if to_x < 0 || to_y < 0 || to_x >= wide as isize || to_y >= tall as isize { continue }
                    let at = ((i / across) * tall + to_y as usize) * across * wide + (i % across) * wide + to_x as usize;
                    rgba[at][3] = rgba[at][3].max(page[(v as usize + row) * rune::text::ATLAS_SIZE as usize + u as usize + column]);
                }
            }
        }
    }
    crate::Picture::from_rgba((across * wide) as u32, (down * tall) as u32, rgba.concat())
}
