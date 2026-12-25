use crate::{Color, Node, Place, Style, part::{Slot, part}, theme::scale};
use rune::{Align, El, tok::TextStyle};
use std::{cell::RefCell, collections::HashMap};

pub struct Text { slot: Slot, text: String, style: Style, color: Option<Color>, across: Place, lines: usize, own_ink: bool }
part!(Text);

impl Text {
    #[track_caller]
    pub fn new(text: impl Into<String>) -> Self {
        Self { slot: Slot::new("Text"), text: text.into(), style: crate::text::BODY, color: None, across: Place::Start, lines: 1, own_ink: false }
    }
    pub fn style(mut self, s: Style) -> Self { self.style = s; self }
    pub fn color(mut self, c: Color) -> Self { self.color = Some(c); self }
    pub fn across(mut self, p: Place) -> Self { self.across = p; self }
    pub fn lines(mut self, most: usize) -> Self { self.lines = most; self }
    pub fn wrap(self) -> Self { self.lines(usize::MAX) }
    pub fn by_own_ink(mut self) -> Self { self.own_ink = true; self }
}

thread_local! { static DRAWN: RefCell<HashMap<(String, String), [f32; 4]>> = RefCell::default(); }

const KEPT: usize = 512;

fn drawn(text: &str, font: TextStyle, scale: f32) -> [f32; 4] {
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

impl<S> From<Text> for Node<S> {
    fn from(t: Text) -> Self {
        let font = t.style.font();
        let (font, up) = if t.own_ink { seat(&t.text, font, true) } else { let (f, up) = seat("H", font, true); (f, [0.0, up[1]]) };
        let mut e: El = rune::text(t.text).font(font).offset(up[0], up[1]);
        e = match t.lines { 1 => e.truncate(), usize::MAX => e, n => e.max_lines(n) };
        e = match t.across { Place::Middle => e.align(Align::Center), Place::End => e.align(Align::End), _ => e };
        if let Some(c) = t.color { e = e.color(c.paint()) }
        Node::new(t.slot.put(rune::col().shrink().max_w_full()).child(e.w_full()))
    }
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
