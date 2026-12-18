pub use lupa_core::ids::ElementId;

pub mod a11y;
mod bound;
pub mod detector;
pub mod embed;
pub mod error;
pub mod model;
pub mod ocr;
pub mod pipeline;
mod pool;
pub mod rgba;
mod tokenizer;

pub use detector::DfineDetector;
pub use embed::{
    EmbedModel, EmbedPaths, Embedder, ICON_VOCABULARY, cosine, rank_icons,
};
pub use error::{EyesError, Result};
pub use model::Ep;
pub use ocr::{Ocr, OcrParams, OcrPaths, TextBox};
pub use pipeline::{Detected, Detector, Pipeline};
pub use rgba::Rgba;

use std::collections::HashMap;
use std::fmt;
use std::fmt::Write as _;

const MATCH_IOU: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(&self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub const fn area(&self) -> i64 {
        if self.w <= 0 || self.h <= 0 {
            0
        } else {
            self.w as i64 * self.h as i64
        }
    }

    pub fn intersects(&self, other: &Rect) -> bool {
        self.w > 0
            && self.h > 0
            && other.w > 0
            && other.h > 0
            && self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    pub fn intersection_area(&self, other: &Rect) -> i64 {
        let x0 = self.x.max(other.x) as i64;
        let x1 = self.right().min(other.right()) as i64;
        let y0 = self.y.max(other.y) as i64;
        let y1 = self.bottom().min(other.bottom()) as i64;
        let w = x1 - x0;
        let h = y1 - y0;
        if w <= 0 || h <= 0 { 0 } else { w * h }
    }

    pub fn iou(&self, other: &Rect) -> f32 {
        let inter = self.intersection_area(other);
        let union = self.area() + other.area() - inter;
        if union <= 0 {
            0.0
        } else {
            inter as f32 / union as f32
        }
    }

    pub fn distance_sq(&self, x: i32, y: i32) -> i64 {
        let px = x as i64;
        let py = y as i64;
        let dx = (self.x as i64 - px).max(px - self.right() as i64).max(0);
        let dy = (self.y as i64 - py).max(py - self.bottom() as i64).max(0);
        dx * dx + dy * dy
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ElementKind {
    Button,
    Icon,
    Field,
    Text,
    Checkbox,
    Slider,
    Link,
    Other,
}

impl ElementKind {
    pub const fn index(&self) -> u8 {
        match self {
            Self::Button => 0,
            Self::Icon => 1,
            Self::Field => 2,
            Self::Text => 3,
            Self::Checkbox => 4,
            Self::Slider => 5,
            Self::Link => 6,
            Self::Other => 7,
        }
    }

    pub const fn from_index(index: u8) -> Self {
        match index {
            0 => Self::Button,
            1 => Self::Icon,
            2 => Self::Field,
            3 => Self::Text,
            4 => Self::Checkbox,
            5 => Self::Slider,
            6 => Self::Link,
            _ => Self::Other,
        }
    }
}

impl fmt::Display for ElementKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Button => "button",
            Self::Icon => "icon",
            Self::Field => "field",
            Self::Text => "text",
            Self::Checkbox => "checkbox",
            Self::Slider => "slider",
            Self::Link => "link",
            Self::Other => "other",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Accessibility,
    Ocr,
    Detector,
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Accessibility => "a11y",
            Self::Ocr => "ocr",
            Self::Detector => "detector",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detection<'a> {
    pub rect: Rect,
    pub kind: ElementKind,
    pub score: f32,
    pub text: Option<&'a str>,
    pub icon_label: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub id: ElementId,
    pub rect: Rect,
    pub kind: ElementKind,
    pub score: f32,
    pub text: Option<String>,
    pub icon_label: Option<String>,
    pub source: Source,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WaiterId(pub u64);

#[derive(Clone, Debug, PartialEq)]
pub enum WaitCondition {
    TextAppears(String),
    TextDisappears(String),
    RegionChanges(Rect),
}

struct Waiter {
    id: WaiterId,
    window: u64,
    cond: WaitCondition,
}

struct WindowState {
    elements: Vec<Element>,
    next_id: u32,
}

struct Pair {
    iou: f32,
    det: u32,
    elem: u32,
}

pub struct ElementIndex {
    windows: HashMap<u64, WindowState>,
    waiters: Vec<Waiter>,
    next_waiter: u64,
    fired: Vec<WaiterId>,
    fresh: Vec<Element>,
    replaced: Vec<Option<Element>>,
    pairs: Vec<Pair>,
    det_used: Vec<bool>,
    elem_used: Vec<bool>,
}

impl Default for ElementIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl ElementIndex {
    pub fn new() -> Self {
        Self {
            windows: HashMap::new(),
            waiters: Vec::new(),
            next_waiter: 1,
            fired: Vec::new(),
            fresh: Vec::new(),
            replaced: Vec::new(),
            pairs: Vec::new(),
            det_used: Vec::new(),
            elem_used: Vec::new(),
        }
    }

    pub fn update(
        &mut self,
        window: u64,
        changed_tiles: &[Rect],
        detections: &[Detection<'_>],
    ) -> &[WaiterId] {
        self.update_inner(window, changed_tiles, detections, None)
    }

    pub fn update_sourced(
        &mut self,
        window: u64,
        changed_tiles: &[Rect],
        detections: &[Detection<'_>],
        sources: &[Source],
    ) -> &[WaiterId] {
        self.update_inner(window, changed_tiles, detections, Some(sources))
    }

    fn update_inner(
        &mut self,
        window: u64,
        changed_tiles: &[Rect],
        detections: &[Detection<'_>],
        sources: Option<&[Source]>,
    ) -> &[WaiterId] {
        self.fired.clear();
        let ws = self.windows.entry(window).or_insert_with(|| WindowState {
            elements: Vec::new(),
            next_id: 1,
        });
        if !changed_tiles.is_empty() {
            self.fresh.clear();
            self.replaced.clear();
            for el in ws.elements.drain(..) {
                if changed_tiles.iter().any(|t| t.intersects(&el.rect)) {
                    self.replaced.push(Some(el));
                } else {
                    self.fresh.push(el);
                }
            }
            self.pairs.clear();
            for (di, det) in detections.iter().enumerate() {
                if !changed_tiles.iter().any(|t| t.intersects(&det.rect)) {
                    continue;
                }
                for (ei, slot) in self.replaced.iter().enumerate() {
                    if let Some(el) = slot
                        && det.rect.intersects(&el.rect)
                    {
                        let iou = det.rect.iou(&el.rect);
                        if iou >= MATCH_IOU {
                            self.pairs.push(Pair {
                                iou,
                                det: di as u32,
                                elem: ei as u32,
                            });
                        }
                    }
                }
            }
            self.pairs.sort_unstable_by(|a, b| {
                b.iou
                    .total_cmp(&a.iou)
                    .then(a.det.cmp(&b.det))
                    .then(a.elem.cmp(&b.elem))
            });
            self.det_used.clear();
            self.det_used.resize(detections.len(), false);
            self.elem_used.clear();
            self.elem_used.resize(self.replaced.len(), false);
            for p in &self.pairs {
                let (di, ei) = (p.det as usize, p.elem as usize);
                if self.det_used[di] || self.elem_used[ei] {
                    continue;
                }
                self.det_used[di] = true;
                self.elem_used[ei] = true;
                let Some(mut el) = self.replaced[ei].take() else {
                    continue;
                };
                let det = &detections[di];
                el.rect = det.rect;
                el.kind = det.kind;
                el.score = det.score;
                el.source = sources
                    .and_then(|all| all.get(di))
                    .copied()
                    .unwrap_or(Source::Ocr);
                set_opt_str(&mut el.text, det.text);
                set_opt_str(&mut el.icon_label, det.icon_label);
                self.fresh.push(el);
            }
            for (di, det) in detections.iter().enumerate() {
                if self.det_used[di] || !changed_tiles.iter().any(|t| t.intersects(&det.rect)) {
                    continue;
                }
                self.fresh.push(Element {
                    id: ElementId(ws.next_id),
                    rect: det.rect,
                    kind: det.kind,
                    score: det.score,
                    text: det.text.map(str::to_owned),
                    icon_label: det.icon_label.map(str::to_owned),
                    source: sources
                        .and_then(|all| all.get(di))
                        .copied()
                        .unwrap_or(Source::Ocr),
                });
                ws.next_id += 1;
            }
            std::mem::swap(&mut ws.elements, &mut self.fresh);
            ws.elements.sort_unstable_by(|a, b| {
                a.rect
                    .y
                    .cmp(&b.rect.y)
                    .then(a.rect.x.cmp(&b.rect.x))
                    .then(a.id.0.cmp(&b.id.0))
            });
        }
        let mut i = 0;
        while i < self.waiters.len() {
            let fire = {
                let w = &self.waiters[i];
                w.window == window
                    && match &w.cond {
                        WaitCondition::TextAppears(t) => {
                            ws.elements.iter().any(|e| text_matches(e, t))
                        }
                        WaitCondition::TextDisappears(t) => {
                            !ws.elements.iter().any(|e| text_matches(e, t))
                        }
                        WaitCondition::RegionChanges(r) => {
                            changed_tiles.iter().any(|t| t.intersects(r))
                        }
                    }
            };
            if fire {
                self.fired.push(self.waiters[i].id);
                self.waiters.swap_remove(i);
            } else {
                i += 1;
            }
        }
        &self.fired
    }

    pub fn add_waiter(&mut self, window: u64, cond: WaitCondition) -> WaiterId {
        let id = WaiterId(self.next_waiter);
        self.next_waiter += 1;
        self.waiters.push(Waiter { id, window, cond });
        id
    }

    pub fn cancel_waiter(&mut self, id: WaiterId) -> bool {
        if let Some(pos) = self.waiters.iter().position(|w| w.id == id) {
            self.waiters.swap_remove(pos);
            true
        } else {
            false
        }
    }

    pub fn forget(&mut self, window: u64) {
        self.windows.remove(&window);
        self.waiters.retain(|waiter| waiter.window != window);
    }

    pub fn elements(&self, window: u64) -> &[Element] {
        self.windows
            .get(&window)
            .map_or(&[], |w| w.elements.as_slice())
    }

    pub fn get(&self, window: u64, id: ElementId) -> Option<&Element> {
        self.elements(window).iter().find(|e| e.id == id)
    }

    pub fn find_text(&self, window: u64, needle: &str, out: &mut Vec<ElementId>) {
        for el in self.elements(window) {
            if el
                .text
                .as_deref()
                .is_some_and(|t| contains_ignore_case(t, needle))
            {
                out.push(el.id);
            }
        }
    }

    pub fn find_kind(&self, window: u64, kind: ElementKind, out: &mut Vec<ElementId>) {
        for el in self.elements(window) {
            if el.kind == kind {
                out.push(el.id);
            }
        }
    }

    pub fn nearest(&self, window: u64, x: i32, y: i32) -> Option<&Element> {
        let mut best: Option<(i64, &Element)> = None;
        for el in self.elements(window) {
            let d = el.rect.distance_sq(x, y);
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, el));
            }
        }
        best.map(|(_, el)| el)
    }

    pub fn render_marks(&self, window: u64, out: &mut String) {
        for el in self.elements(window) {
            let _ = write!(out, "#{} {} ", el.id, el.kind);
            if let Some(t) = el.text.as_deref().or(el.icon_label.as_deref()) {
                out.push('"');
                write_quoted(out, t);
                out.push_str("\" ");
            }
            let _ = writeln!(
                out,
                "({},{} {}x{})",
                el.rect.x, el.rect.y, el.rect.w, el.rect.h
            );
        }
    }
}

fn text_matches(el: &Element, needle: &str) -> bool {
    el.text
        .as_deref()
        .is_some_and(|t| contains_ignore_case(t, needle))
}

fn set_opt_str(slot: &mut Option<String>, val: Option<&str>) {
    match val {
        Some(v) => match slot {
            Some(buf) => {
                buf.clear();
                buf.push_str(v);
            }
            None => *slot = Some(v.to_owned()),
        },
        None => *slot = None,
    }
}

fn contains_ignore_case(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let h = hay.as_bytes();
    let n = needle.as_bytes();
    if h.is_ascii() && n.is_ascii() {
        n.len() <= h.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
    } else {
        hay.to_lowercase().contains(&needle.to_lowercase())
    }
}

fn write_quoted(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
}
