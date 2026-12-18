use lupa_eyes::{ElementKind, Rect};
use lupa_mind::Action;

use crate::{ElementInfo, Observation, classify};

const A11Y_RETRY_NS: u64 = 600_000_000;
const PIXEL_RETRY_NS: u64 = 2_500_000_000;
const CONFIRM_NS: u64 = 2_500_000_000;
const PIXEL_MISSING_FRAMES: u32 = 3;
const CLICK_STUCK_NS: u64 = 3_000_000_000;
pub(crate) const PROGRESS_NS: u64 = 3_000_000_000;

#[derive(Debug, PartialEq)]
pub(crate) enum Decision {
    Act(Action),
    Wait,
    Replan(&'static str),
    Done,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Progress {
    Pending,
    Done,
    Failed,
}

#[derive(Clone)]
struct TypedProgress {
    old_text: Option<String>,
    typed: String,
    source_label: String,
    source_rect: Rect,
    since_ns: u64,
}

#[derive(Clone)]
enum Pending {
    Click { label: String, rect: Rect },
    Type(TypedProgress),
}

#[derive(Clone)]
struct WatchBound {
    window: u64,
    title: String,
    app: String,
    pixels: bool,
    elements: Vec<(ElementKind, Rect)>,
}

#[derive(Default)]
pub(crate) struct Reflex {
    bound: Option<WatchBound>,
    destination: Option<Rect>,
    source_rect: Option<Rect>,
    typed: Option<String>,
    acted_ns: u64,
    blank_label: Option<Option<String>>,
    pending_source: Option<(String, u64, u64)>,
    pending: Option<Pending>,
    missing_frames: u32,
    missing_frame_id: u64,
}

fn text_of(element: &ElementInfo) -> Option<&str> {
    element.label().map(str::trim).filter(|label| !label.is_empty())
}

fn valid_field_initial(element: &ElementInfo, pixels: bool) -> bool {
    element.kind == ElementKind::Field
        || (pixels
            && matches!(element.kind, ElementKind::Button | ElementKind::Text)
            && element.rect.h > 0
            && element.rect.w >= element.rect.h.saturating_mul(4))
}

fn field_like(element: &ElementInfo, pixels: bool) -> bool {
    if pixels {
        matches!(
            element.kind,
            ElementKind::Field | ElementKind::Button | ElementKind::Text
        )
    } else {
        element.kind == ElementKind::Field
    }
}

fn same_region(bound: Rect, rect: Rect) -> bool {
    if bound == rect {
        return true;
    }
    let intersection = bound.intersection_area(&rect);
    if intersection <= 0 {
        return false;
    }
    let center_inside = |inner: Rect, outer: Rect| {
        let cx = inner.x * 2 + inner.w;
        let cy = inner.y * 2 + inner.h;
        cx >= outer.x * 2
            && cx <= outer.right() * 2
            && cy >= outer.y * 2
            && cy <= outer.bottom() * 2
    };
    intersection * 4 >= bound.area().min(rect.area()) || center_inside(bound, rect) || center_inside(rect, bound)
}

fn same_field_region(bound: Rect, rect: Rect) -> bool {
    let intersection = bound.intersection_area(&rect);
    intersection > 0
        && intersection * 2 >= bound.area()
        && intersection * 2 >= rect.area()
}

fn same_target(old: &str, old_rect: Rect, label: &str, rect: Rect) -> bool {
    old == label && same_region(old_rect, rect)
}

fn field_grew(old: Option<&str>, new: Option<&str>, typed: &str) -> bool {
    let old = old.unwrap_or("");
    let new = new.unwrap_or("");
    !typed.is_empty() && new.len() > old.len() && new.starts_with(old) && &new[old.len()..] == typed
}

fn role_counts(elements: &[(ElementKind, Rect)], exclude: &[Rect]) -> [usize; 8] {
    let mut counts = [0usize; 8];
    for (kind, rect) in elements {
        if rect.w <= 2 || rect.h <= 2 {
            continue;
        }
        if exclude.iter().any(|bound| same_region(*bound, *rect)) {
            continue;
        }
        counts[kind.index() as usize] += 1;
    }
    counts
}

fn role_tree_changed(baseline: [usize; 8], current: [usize; 8]) -> bool {
    let delta: usize = baseline
        .iter()
        .zip(current)
        .map(|(old, new)| old.abs_diff(new))
        .sum();
    if delta > 1 {
        return true;
    }
    baseline
        .iter()
        .zip(current)
        .any(|(old, new)| (*old == 0) != (new == 0))
}

fn bound_changed(bound: &WatchBound, obs: &Observation, exclude: &[Rect]) -> Option<&'static str> {
    if obs.window != bound.window {
        return Some("window changed");
    }
    if obs.window_title != bound.title || obs.window_app != bound.app {
        return Some("window changed");
    }
    if bound.pixels {
        return None;
    }
    let current: Vec<(ElementKind, Rect)> =
        obs.elements.iter().map(|element| (element.kind, element.rect)).collect();
    if role_tree_changed(
        role_counts(&bound.elements, exclude),
        role_counts(&current, exclude),
    ) {
        return Some("role tree changed");
    }
    None
}

fn bound_field(
    obs: &Observation,
    destination: Rect,
    pixels: bool,
) -> Result<&ElementInfo, &'static str> {
    let matches: Vec<&ElementInfo> = obs
        .elements
        .iter()
        .filter(|element| field_like(element, pixels) && same_field_region(destination, element.rect))
        .collect();
    match matches.as_slice() {
        [only] => Ok(*only),
        [] => Err("field disappeared"),
        _ => Err("ambiguous field"),
    }
}

impl Reflex {
    pub fn progress(&self, obs: &Observation) -> Progress {
        let excludes: Vec<Rect> = [self.destination, self.source_rect]
            .into_iter()
            .flatten()
            .collect();
        if let Some(bound) = &self.bound
            && bound_changed(bound, obs, &excludes).is_some()
        {
            return Progress::Failed;
        }
        match &self.pending {
            None => Progress::Done,
            Some(Pending::Click { label, rect }) => {
                let unchanged = obs.elements.iter().any(|element| {
                    text_of(element).is_some_and(|current| same_target(label, *rect, current, element.rect))
                });
                if unchanged {
                    Progress::Pending
                } else {
                    Progress::Done
                }
            }
            Some(Pending::Type(pending)) => {
                let pixels = !obs.changed.is_empty();
                let Some(destination) = self.destination else {
                    return Progress::Failed;
                };
                let Ok(field) = bound_field(obs, destination, pixels) else {
                    return Progress::Failed;
                };
                let field_text = text_of(field);
                if field_grew(pending.old_text.as_deref(), field_text, &pending.typed) {
                    return Progress::Done;
                }
                let reset = field_text.map(str::to_owned) == pending.old_text;
                let source_changed = obs.elements.iter().any(|element| {
                    text_of(element).is_some_and(|label| {
                        label != pending.source_label
                            && same_region(pending.source_rect, element.rect)
                    })
                });
                if source_changed && reset {
                    Progress::Done
                } else {
                    Progress::Pending
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn next(
        &mut self,
        rule: &Action,
        obs: &Observation,
        request: &str,
        remaining_ms: u64,
        anchor: Option<&Observation>,
        now_ns: u64,
        frame_id: u64,
    ) -> Decision {
        if remaining_ms == 0 {
            return Decision::Done;
        }
        let pixels = !obs.changed.is_empty();
        let baseline = anchor.unwrap_or(obs);
        if self.bound.is_none() {
            self.bound = Some(WatchBound {
                window: baseline.window,
                title: baseline.window_title.clone(),
                app: baseline.window_app.clone(),
                pixels,
                elements: baseline
                    .elements
                    .iter()
                    .map(|element| (element.kind, element.rect))
                    .collect(),
            });
        }
        let excludes: Vec<Rect> = [self.destination, self.source_rect]
            .into_iter()
            .flatten()
            .collect();
        if let Some(bound) = &self.bound
            && let Some(reason) = bound_changed(bound, obs, &excludes)
        {
            return Decision::Replan(reason);
        }
        let (prefix, destination_idx) = match rule {
            Action::WatchClick { prefix } => (prefix.trim(), None),
            Action::WatchType { element, prefix } => {
                let id = *element;
                if self.destination.is_none() {
                    let view = anchor.unwrap_or(obs);
                    let requested = view
                        .elements
                        .iter()
                        .find(|element| element.id.0 == id && valid_field_initial(element, pixels));
                    let field = if let Some(field) = requested {
                        Some(field)
                    } else {
                        let fields: Vec<&ElementInfo> =
                            view.elements.iter().filter(|e| e.kind == ElementKind::Field).collect();
                        match fields.as_slice() {
                            [only] => Some(*only),
                            [] => {
                                let candidates: Vec<&ElementInfo> = view
                                    .elements
                                    .iter()
                                    .filter(|e| valid_field_initial(e, pixels))
                                    .collect();
                                match candidates.as_slice() {
                                    [only] => Some(*only),
                                    _ => None,
                                }
                            }
                            _ => None,
                        }
                    };
                    let Some(field) = field else {
                        return Decision::Replan("invalid field");
                    };
                    self.destination = Some(field.rect);
                    self.blank_label = Some(text_of(field).map(str::to_owned));
                }
                let destination = self.destination.unwrap();
                let field = match bound_field(obs, destination, pixels) {
                    Ok(field) => field,
                    Err(reason) => return Decision::Replan(reason),
                };
                let index = obs
                    .elements
                    .iter()
                    .position(|element| std::ptr::eq(element, field))
                    .unwrap_or(0);
                (prefix.trim(), Some(index))
            }
            _ => return Decision::Replan("not a watch"),
        };
        let mut candidates: Vec<(usize, &str, String)> = Vec::new();
        for (index, element) in obs.elements.iter().enumerate() {
            let Some(label) = text_of(element) else {
                continue;
            };
            let role = match destination_idx {
                None => matches!(element.kind, ElementKind::Button | ElementKind::Icon),
                Some(field_index) if pixels => {
                    index != field_index
                        && element.kind != ElementKind::Field
                        && !element.rect.intersects(&obs.elements[field_index].rect)
                }
                Some(field_index) => {
                    index != field_index
                        && (element.kind == ElementKind::Text
                            || (!prefix.is_empty() && element.kind == ElementKind::Button))
                }
            };
            if !role || label.is_empty() {
                continue;
            }
            if prefix.is_empty() {
                if label.chars().any(char::is_alphanumeric) {
                    candidates.push((index, label, label.to_owned()));
                }
            } else {
                let Some(suffix) = label.get(prefix.len()..) else {
                    continue;
                };
                if !label[..prefix.len()].eq_ignore_ascii_case(prefix) {
                    continue;
                }
                if !suffix.is_empty() && !suffix.starts_with(char::is_whitespace) {
                    continue;
                }
                candidates.push((index, label, suffix.trim().to_owned()));
            }
        }
        if let Some(field_index) = destination_idx {
            let field = &obs.elements[field_index];
            candidates.retain(|(_, _, text)| !text.is_empty());
            if candidates.is_empty() {
                if pixels {
                    if self.missing_frame_id != frame_id {
                        self.missing_frame_id = frame_id;
                        self.missing_frames += 1;
                    }
                    if self.missing_frames < PIXEL_MISSING_FRAMES {
                        return Decision::Wait;
                    }
                }
                return Decision::Replan("no match");
            }
            if candidates.len() > 1 {
                return Decision::Replan("ambiguous source");
            }
            self.missing_frames = 0;
            let (source_index, label, text) = candidates.pop().unwrap();
            let source = &obs.elements[source_index];
            if let Some(bound) = self.source_rect {
                if !same_region(bound, source.rect) {
                    return Decision::Replan("source changed");
                }
            } else {
                self.source_rect = Some(source.rect);
            }
            if let Some(Pending::Type(pending)) = self.pending.clone() {
                let field_text = text_of(field);
                let grew = field_grew(pending.old_text.as_deref(), field_text, &pending.typed);
                let reset = field_text.map(str::to_owned) == pending.old_text;
                let source_changed = label != pending.source_label;
                if grew || (source_changed && reset) {
                    self.pending = None;
                    if !source_changed {
                        return Decision::Wait;
                    }
                } else if now_ns.saturating_sub(pending.since_ns) >= PROGRESS_NS {
                    return Decision::Replan("text did not grow");
                } else {
                    return Decision::Wait;
                }
            }
            if self.typed.as_deref() == Some(label) {
                let blank =
                    text_of(field).map(str::to_owned) == self.blank_label.clone().unwrap_or(None);
                let quiet = now_ns.saturating_sub(self.acted_ns);
                let quiet_ns = if pixels { PIXEL_RETRY_NS } else { A11Y_RETRY_NS };
                if !blank || quiet < quiet_ns {
                    return Decision::Wait;
                }
            }
            if text.len() > 512 || text.chars().any(char::is_control) {
                return Decision::Replan("unusable source text");
            }
            if pixels {
                let confirmed = match &self.pending_source {
                    Some((source, generation, since)) => {
                        source == &text
                            && (*generation != frame_id
                                || now_ns.saturating_sub(*since) >= CONFIRM_NS)
                    }
                    None => false,
                };
                if !confirmed {
                    if self
                        .pending_source
                        .as_ref()
                        .is_none_or(|(source, _, _)| source != &text)
                    {
                        self.pending_source = Some((text.clone(), frame_id, now_ns));
                    }
                    return Decision::Wait;
                }
            } else {
                self.pending_source = None;
            }
            let action = Action::Type {
                element: field.id.0,
                text,
            };
            if classify(&action, obs, request).requires_confirm(false) {
                return Decision::Replan("needs confirmation");
            }
            let old_text = text_of(field).map(str::to_owned);
            let typed = match &action {
                Action::Type { text, .. } => text.clone(),
                _ => String::new(),
            };
            self.pending = Some(Pending::Type(TypedProgress {
                old_text,
                typed,
                source_label: label.to_owned(),
                source_rect: source.rect,
                since_ns: now_ns,
            }));
            self.typed = Some(label.to_owned());
            self.acted_ns = now_ns;
            self.pending_source = None;
            Decision::Act(action)
        } else {
            if candidates.is_empty() {
                if pixels {
                    if self.missing_frame_id != frame_id {
                        self.missing_frame_id = frame_id;
                        self.missing_frames += 1;
                    }
                    if self.missing_frames < PIXEL_MISSING_FRAMES {
                        return Decision::Wait;
                    }
                }
                return Decision::Replan("no match");
            }
            self.missing_frames = 0;
            if candidates.len() > 1 {
                return Decision::Replan("ambiguous target");
            }
            let (source_index, label, _) = candidates.pop().unwrap();
            let source = &obs.elements[source_index];
            if let Some(Pending::Click {
                label: old_label,
                rect: old_rect,
            }) = self.pending.clone()
            {
                if same_target(&old_label, old_rect, label, source.rect) {
                    if now_ns.saturating_sub(self.acted_ns) >= CLICK_STUCK_NS {
                        return Decision::Replan("no visible change after click");
                    }
                    return Decision::Wait;
                }
                self.pending = None;
            }
            let action = Action::Click {
                element: source.id.0,
            };
            if classify(&action, obs, request).requires_confirm(false) {
                return Decision::Replan("needs confirmation");
            }
            self.pending = Some(Pending::Click {
                label: label.to_owned(),
                rect: source.rect,
            });
            self.acted_ns = now_ns;
            Decision::Act(action)
        }
    }
}
