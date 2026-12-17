use std::collections::HashMap;

use lupa_core::ids::ElementId;
use lupa_eyes::{Detection, Element, ElementIndex, ElementKind, Rect};

use crate::event::{
    CropRef, DigestMark, MAX_CROP_SIDE, MAX_DIGEST_MARKS, MarkText, PATCH_PX, ScreenDigest,
    ShortText, TitleText,
};

pub const THUMBNAIL_INTERVAL_NS: u64 = 5_000_000_000;
pub const CROP_TOKEN_MIN: u32 = 64;
pub const CROP_TOKEN_MAX: u32 = 196;
pub const CROP_TOKEN_DEFAULT: u32 = CROP_TOKEN_MAX;
pub const DIGEST_RATE_PER_SEC: u64 = 1;
pub const DIGEST_BURST: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DigestConfig {
    pub thumbnail_interval_ns: u64,
    pub max_crop_tokens: u32,
}

impl Default for DigestConfig {
    fn default() -> Self {
        Self {
            thumbnail_interval_ns: THUMBNAIL_INTERVAL_NS,
            max_crop_tokens: CROP_TOKEN_DEFAULT,
        }
    }
}

impl DigestConfig {
    pub fn effective_crop_tokens(&self) -> u32 {
        self.max_crop_tokens.clamp(CROP_TOKEN_MIN, CROP_TOKEN_MAX)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CropRequest {
    pub rect: Rect,
    pub pool_slot: u32,
}

pub fn fit_crop(request: CropRequest, max_tokens: u32) -> Option<CropRef> {
    let rw = request.rect.w.max(0) as u32;
    let rh = request.rect.h.max(0) as u32;
    if rw == 0 || rh == 0 {
        return None;
    }
    let width = rw.min(MAX_CROP_SIDE as u32);
    let height = rh.min(MAX_CROP_SIDE as u32);
    let mut pw = width.div_ceil(PATCH_PX).max(1);
    let mut ph = height.div_ceil(PATCH_PX).max(1);
    let cap = max_tokens.max(1);
    while pw * ph > cap {
        if pw >= ph && pw > 1 {
            pw -= 1;
        } else if ph > 1 {
            ph -= 1;
        } else {
            break;
        }
    }
    let w = width.min(pw * PATCH_PX).min(MAX_CROP_SIDE as u32);
    let h = height.min(ph * PATCH_PX).min(MAX_CROP_SIDE as u32);
    Some(CropRef {
        pool_slot: request.pool_slot,
        width: w as u16,
        height: h as u16,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SeenElement {
    id: ElementId,
    kind: ElementKind,
    text: MarkText,
    rect: Rect,
}

fn element_text(element: &Element) -> &str {
    element
        .text
        .as_deref()
        .or(element.icon_label.as_deref())
        .unwrap_or("")
}

fn push_mark(pending: &mut Vec<DigestMark>, mark: DigestMark) -> bool {
    if let Some(pos) = pending.iter().position(|m| m.id == mark.id) {
        if pending[pos] == mark {
            return false;
        }
        pending[pos] = mark;
        return true;
    }
    if pending.len() >= MAX_DIGEST_MARKS {
        pending.remove(0);
    }
    pending.push(mark);
    true
}

pub struct DigestBuilder {
    config: DigestConfig,
    index: ElementIndex,
    seen: HashMap<u64, Vec<SeenElement>>,
    pending_marks: Vec<DigestMark>,
    pending_crop: Option<CropRequest>,
    dirty: bool,
    tokens: u32,
    last_refill_ns: u64,
    last_thumbnail_ns: u64,
}

impl DigestBuilder {
    pub fn new(config: DigestConfig) -> Self {
        Self {
            config,
            index: ElementIndex::new(),
            seen: HashMap::new(),
            pending_marks: Vec::with_capacity(MAX_DIGEST_MARKS),
            pending_crop: None,
            dirty: false,
            tokens: DIGEST_BURST,
            last_refill_ns: 0,
            last_thumbnail_ns: 0,
        }
    }

    pub fn config(&self) -> DigestConfig {
        self.config
    }

    pub fn index(&self) -> &ElementIndex {
        &self.index
    }

    fn refill(&mut self, now_ns: u64) {
        let elapsed = now_ns.saturating_sub(self.last_refill_ns);
        let seconds = elapsed / 1_000_000_000;
        if seconds > 0 {
            let gained = seconds * DIGEST_RATE_PER_SEC;
            self.tokens = self
                .tokens
                .saturating_add(gained.min(u32::MAX as u64) as u32)
                .min(DIGEST_BURST);
            self.last_refill_ns += seconds * 1_000_000_000;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn observe(
        &mut self,
        now_ns: u64,
        window: u64,
        app: &str,
        title: &str,
        changed_tiles: &[Rect],
        detections: &[Detection<'_>],
        crop: Option<CropRequest>,
    ) -> Option<ScreenDigest> {
        self.refill(now_ns);
        self.index.update(window, changed_tiles, detections);
        if !changed_tiles.is_empty() {
            self.dirty = true;
        }
        let current = self.index.elements(window);
        let mut changed = false;
        {
            let prev = self.seen.entry(window).or_default();
            for element in current {
                let text = MarkText::from_str(element_text(element));
                if let Some(seen) = prev.iter_mut().find(|s| s.id == element.id) {
                    if seen.kind != element.kind || seen.rect != element.rect || seen.text != text {
                        seen.kind = element.kind;
                        seen.rect = element.rect;
                        seen.text = text;
                        changed |= push_mark(
                            &mut self.pending_marks,
                            DigestMark {
                                id: element.id,
                                kind: element.kind,
                                text_delta: text,
                                rect: element.rect,
                                removed: false,
                            },
                        );
                    }
                } else {
                    prev.push(SeenElement {
                        id: element.id,
                        kind: element.kind,
                        text,
                        rect: element.rect,
                    });
                    changed |= push_mark(
                        &mut self.pending_marks,
                        DigestMark {
                            id: element.id,
                            kind: element.kind,
                            text_delta: text,
                            rect: element.rect,
                            removed: false,
                        },
                    );
                }
            }
            let mut i = 0;
            while i < prev.len() {
                let seen = prev[i];
                if current.iter().any(|e| e.id == seen.id) {
                    i += 1;
                } else {
                    changed |= push_mark(
                        &mut self.pending_marks,
                        DigestMark {
                            id: seen.id,
                            kind: seen.kind,
                            text_delta: seen.text,
                            rect: seen.rect,
                            removed: true,
                        },
                    );
                    prev.swap_remove(i);
                }
            }
        }
        if changed {
            self.dirty = true;
        }
        if self.dirty && crop.is_some() {
            self.pending_crop = crop;
        }
        let thumb_due = self.config.thumbnail_interval_ns > 0
            && now_ns
                >= self
                    .last_thumbnail_ns
                    .saturating_add(self.config.thumbnail_interval_ns);
        let emit_changes = self.dirty && self.tokens > 0;
        if !thumb_due && !emit_changes {
            return None;
        }
        let mut marks = [DigestMark::empty(); MAX_DIGEST_MARKS];
        let mut marks_len = 0usize;
        let mut crop_ref = None;
        if emit_changes {
            self.tokens -= 1;
            for (i, mark) in self.pending_marks.iter().enumerate() {
                if i >= MAX_DIGEST_MARKS {
                    break;
                }
                marks[i] = *mark;
            }
            marks_len = self.pending_marks.len().min(MAX_DIGEST_MARKS);
            crop_ref = self
                .pending_crop
                .and_then(|req| fit_crop(req, self.config.effective_crop_tokens()));
            self.pending_marks.clear();
            self.pending_crop = None;
            self.dirty = false;
        }
        if thumb_due {
            self.last_thumbnail_ns = now_ns;
        }
        Some(ScreenDigest {
            t_ns: now_ns,
            window,
            app: ShortText::from_str(app),
            title: TitleText::from_str(title),
            marks,
            marks_len: marks_len as u8,
            crop: crop_ref,
            thumbnail: thumb_due,
        })
    }
}
