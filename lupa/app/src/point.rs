use std::sync::Arc;
use std::time::{Duration, Instant};

use lupa_agent::CursorState;
use lupa_core::ids::ElementId;
use lupa_eyes::{Element, ElementKind, Rect, Rgba, Source};
use lupa_ink::{
    Annotation, Canvas, Entry, Point as InkPoint, Rect as InkRect, Rgba as InkRgba, Stroke as InkStroke,
};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use serde_json::{Value, json};

use crate::shared::Shared;
use crate::util::{Shutdown, timespec};

pub const DEFAULT_STROKE_TTL: Duration = Duration::from_secs(4);
pub const DEFAULT_STROKE_FADE: Duration = Duration::from_millis(400);
pub const DEFAULT_POINT_RADIUS: f32 = 18.0;
pub(crate) const GROUND_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const MAX_USER_INK_POINTS: usize = 2048;
const MIN_CIRCLE_EDGE: i32 = 8;
const INK_COMPOSITE_COLOR: InkRgba = InkRgba {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};
const INK_COMPOSITE_WIDTH: f32 = 4.0;
const POSITION_THIRD: f32 = 1.0 / 3.0;

const STOP_WORDS: &[&str] = &[
    "the", "a", "an", "this", "that", "these", "those", "my", "our", "your", "please", "now",
    "there", "here", "is", "are", "to", "at", "of", "for", "me", "from", "on", "in", "around",
    "about", "some", "any", "where", "what", "which", "show", "draw", "circle", "point", "find",
    "locate", "go",
];

pub(crate) struct GroundFrame {
    pub image: Rgba,
    pub scale: f32,
    pub revision: u64,
    pub changed_at: Instant,
}

pub(crate) fn match_a11y(elements: &[Element], query: &str) -> Option<(Rect, String)> {
    let raw_words = normalize_words(query);
    let mut names = Vec::new();
    let mut roles = Vec::new();
    for word in raw_words {
        if let Some(kind) = role_for(&word) {
            roles.push(kind);
        } else if !STOP_WORDS.contains(&word.as_str()) {
            names.push(word);
        }
    }
    if names.is_empty() && roles.is_empty() {
        return None;
    }
    let name_phrase = names.join(" ");
    let mut best: Option<(f32, i64, Rect, String)> = None;
    for element in elements {
        if element.source != Source::Accessibility {
            continue;
        }
        if !roles.is_empty() && !roles.contains(&element.kind) {
            continue;
        }
        let Some(label) = element
            .text
            .as_deref()
            .or(element.icon_label.as_deref())
            .filter(|label| !label.trim().is_empty())
        else {
            continue;
        };
        let label_words = normalize_words(label);
        if label_words.is_empty() {
            continue;
        }
        let name_score = if names.is_empty() {
            1.0
        } else {
            let label_phrase = label_words.join(" ");
            if label_phrase == name_phrase {
                4.0
            } else if label_phrase.contains(&name_phrase) || name_phrase.contains(&label_phrase) {
                3.0
            } else {
                let hits = names
                    .iter()
                    .filter(|name| label_words.iter().any(|word| token_match(name, word)))
                    .count();
                if hits == 0 {
                    continue;
                }
                hits as f32 / names.len() as f32 * 2.0
            }
        };
        let score = name_score + if roles.is_empty() { 0.0 } else { 1.0 };
        let area = i64::from(element.rect.w.max(0)) * i64::from(element.rect.h.max(0));
        if best
            .as_ref()
            .is_none_or(|(best_score, best_area, _, _)| {
                score > *best_score + 1e-4 || ((score - *best_score).abs() <= 1e-4 && area < *best_area)
            })
        {
            best = Some((score, area, element.rect, label.to_owned()));
        }
    }
    best.map(|(_, _, rect, label)| (rect, label))
}

fn normalize_words(text: &str) -> Vec<String> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word.to_lowercase())
        .collect()
}

fn token_match(a: &str, b: &str) -> bool {
    a == b
        || (a.len() >= 3 && b.len() >= 3 && (a.starts_with(b) || b.starts_with(a)))
}

fn role_for(word: &str) -> Option<ElementKind> {
    Some(match word {
        "button" | "btn" => ElementKind::Button,
        "field" | "input" | "entry" | "textbox" | "textfield" | "box" => ElementKind::Field,
        "checkbox" | "check" | "toggle" | "switch" => ElementKind::Checkbox,
        "link" | "hyperlink" => ElementKind::Link,
        "slider" | "range" => ElementKind::Slider,
        "icon" => ElementKind::Icon,
        "text" | "label" | "heading" => ElementKind::Text,
        _ => return None,
    })
}

pub(crate) fn annotation_for(bounds: Rect, cursor: CursorState) -> Annotation {
    if bounds.w.max(0) < MIN_CIRCLE_EDGE || bounds.h.max(0) < MIN_CIRCLE_EDGE {
        Annotation::Arrow {
            from: (cursor.x, cursor.y),
            to: (
                bounds.x as f32 + bounds.w as f32 / 2.0,
                bounds.y as f32 + bounds.h as f32 / 2.0,
            ),
        }
    } else {
        Annotation::Circle {
            bounds: InkRect {
                x: bounds.x as f32,
                y: bounds.y as f32,
                w: bounds.w as f32,
                h: bounds.h as f32,
            },
        }
    }
}

pub(crate) fn bubble_text(label: &str, bounds: Rect, size: Option<(u32, u32)>) -> String {
    let label = label.trim();
    match size.and_then(|(width, height)| position_phrase(bounds, width, height)) {
        Some(position) if !label.is_empty() => format!("{label}, {position}"),
        _ => label.to_owned(),
    }
}

fn position_phrase(bounds: Rect, width: u32, height: u32) -> Option<&'static str> {
    if width == 0 || height == 0 {
        return None;
    }
    let cx = (bounds.x as f32 + bounds.w as f32 / 2.0) / width as f32;
    let cy = (bounds.y as f32 + bounds.h as f32 / 2.0) / height as f32;
    let horizontal = if cx < POSITION_THIRD {
        "left"
    } else if cx > 1.0 - POSITION_THIRD {
        "right"
    } else {
        ""
    };
    let vertical = if cy < POSITION_THIRD {
        "top"
    } else if cy > 1.0 - POSITION_THIRD {
        "bottom"
    } else {
        ""
    };
    match (vertical, horizontal) {
        ("top", "left") => Some("top left"),
        ("top", "right") => Some("top right"),
        ("top", "") => Some("top"),
        ("bottom", "left") => Some("bottom left"),
        ("bottom", "right") => Some("bottom right"),
        ("bottom", "") => Some("bottom"),
        ("", "left") => Some("left"),
        ("", "right") => Some("right"),
        ("", "") => Some("center"),
        _ => None,
    }
}

pub(crate) fn stroke_json(entry: Entry<'_>, fading: bool) -> Value {
    let points: Vec<Value> = entry
        .stroke
        .points
        .iter()
        .map(|point| json!([point.x, point.y]))
        .collect();
    json!({
        "id": entry.stroke.id.to_string(),
        "agent": entry
            .stroke
            .agent
            .map(|agent| agent.0.to_string())
            .unwrap_or_default(),
        "by": if entry.stroke.agent.is_some() { "lupa" } else { "user" },
        "points": points,
        "fading": fading
    })
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InkHit {
    pub id: ElementId,
    pub label: String,
    pub kind: ElementKind,
    pub source: Source,
    pub rect: Rect,
}

pub(crate) fn parse_user_ink(value: &Value, screen: Rect) -> Option<Vec<InkPoint>> {
    let points = value.get("points")?.as_array()?;
    if points.is_empty() || points.len() > MAX_USER_INK_POINTS {
        return None;
    }
    let min_x = screen.x as f64;
    let min_y = screen.y as f64;
    let max_x = screen.right() as f64;
    let max_y = screen.bottom() as f64;
    let mut out = Vec::with_capacity(points.len());
    for point in points {
        let pair = point.as_array()?;
        if pair.len() != 2 {
            return None;
        }
        let x = pair[0].as_f64()?;
        let y = pair[1].as_f64()?;
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        if x < min_x || y < min_y || x > max_x || y > max_y {
            return None;
        }
        let x = x as f32;
        let y = y as f32;
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        out.push(InkPoint {
            x,
            y,
            t_ns: 0,
            pressure: 1.0,
        });
    }
    Some(out)
}

pub(crate) fn element_under_stroke(
    elements: &[Element],
    points: &[InkPoint],
    origin: (i32, i32),
    accessibility_only: bool,
) -> Option<InkHit> {
    if points.is_empty() {
        return None;
    }
    let ox = origin.0 as f32;
    let oy = origin.1 as f32;
    let mut local = Vec::with_capacity(points.len());
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for point in points {
        let x = point.x - ox;
        let y = point.y - oy;
        local.push((x, y));
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let mut best: Option<(u8, i64, InkHit)> = None;
    for element in elements {
        if accessibility_only && element.source != Source::Accessibility {
            continue;
        }
        let rect = element.rect;
        if rect.w <= 0 || rect.h <= 0 {
            continue;
        }
        let (x0, y0, x1, y1) = (
            rect.x as f32,
            rect.y as f32,
            rect.right() as f32,
            rect.bottom() as f32,
        );
        let contains_point = local
            .iter()
            .any(|(x, y)| *x >= x0 && *y >= y0 && *x <= x1 && *y <= y1);
        let center_x = (x0 + x1) / 2.0;
        let center_y = (y0 + y1) / 2.0;
        let center_inside = center_x >= min_x
            && center_x <= max_x
            && center_y >= min_y
            && center_y <= max_y;
        if !contains_point && !center_inside {
            continue;
        }
        let class = if contains_point { 0 } else { 1 };
        let area = i64::from(rect.w) * i64::from(rect.h);
        let label = element
            .text
            .as_deref()
            .or(element.icon_label.as_deref())
            .filter(|label| !label.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| element.kind.to_string());
        let hit = InkHit {
            id: element.id,
            label,
            kind: element.kind,
            source: element.source,
            rect,
        };
        let replace = match &best {
            None => true,
            Some((best_class, best_area, _)) => {
                class < *best_class || (class == *best_class && area < *best_area)
            }
        };
        if replace {
            best = Some((class, area, hit));
        }
    }
    best.map(|(_, _, hit)| hit)
}

pub(crate) fn composite_user_ink(
    image: &mut Rgba,
    scale: f32,
    origin: (i32, i32),
    strokes: &[InkStroke],
) -> bool {
    if strokes.is_empty() || image.width == 0 || image.height == 0 {
        return false;
    }
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let ox = origin.0 as f32;
    let oy = origin.1 as f32;
    let scaled: Vec<InkStroke> = strokes
        .iter()
        .map(|stroke| InkStroke {
            id: stroke.id,
            agent: stroke.agent,
            points: stroke
                .points
                .iter()
                .map(|point| InkPoint {
                    x: (point.x - ox) * scale,
                    y: (point.y - oy) * scale,
                    t_ns: point.t_ns,
                    pressure: point.pressure,
                })
                .collect(),
        })
        .collect();
    let mut canvas = Canvas::new(image.width, image.height);
    canvas.draw(&scaled, INK_COMPOSITE_COLOR, INK_COMPOSITE_WIDTH);
    canvas.composite_onto(&mut image.data)
}

pub(crate) fn snap_element(elements: &[Element], x: f32, y: f32) -> Option<(Rect, String)> {
    let mut best: Option<(i64, Rect, String)> = None;
    for element in elements {
        let rect = element.rect;
        if rect.w <= 0 || rect.h <= 0 {
            continue;
        }
        if x < rect.x as f32
            || y < rect.y as f32
            || x > rect.right() as f32
            || y > rect.bottom() as f32
        {
            continue;
        }
        let label = element
            .text
            .as_deref()
            .or(element.icon_label.as_deref())
            .map(str::to_owned)
            .unwrap_or_else(|| element.kind.to_string());
        let area = i64::from(rect.w) * i64::from(rect.h);
        if best.as_ref().is_none_or(|(best_area, _, _)| area < *best_area) {
            best = Some((area, rect, label));
        }
    }
    best.map(|(_, rect, label)| (rect, label))
}

pub(crate) fn point_bounds(x: f32, y: f32, radius: f32) -> Rect {
    let radius = radius.max(1.0);
    let left = (x - radius).round() as i32;
    let top = (y - radius).round() as i32;
    let size = (radius * 2.0).round().max(1.0) as i32;
    Rect::new(left, top, size, size)
}

pub(crate) fn ink_loop(shared: Arc<Shared>, shutdown: Shutdown) {
    loop {
        if shutdown.is_set() {
            break;
        }
        let next = shared.sync_strokes(lupa_core::clock::now_ns());
        let timeout = next.map(|deadline| {
            let now = lupa_core::clock::now_ns();
            Duration::from_nanos(deadline.saturating_sub(now).max(1_000))
        });

        let wake_fd = shared.ink_wake_fd();
        let shut_fd = shutdown.fd();
        let mut fds = [
            PollFd::new(&wake_fd, PollFlags::IN),
            PollFd::new(&shut_fd, PollFlags::IN),
        ];
        let ts = timeout.map(timespec);
        match poll(&mut fds, ts.as_ref()) {
            Err(Errno::INTR) => continue,
            Err(_) => break,
            Ok(_) => {}
        }
        if fds[1]
            .revents()
            .intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP)
        {
            break;
        }
        if fds[0].revents().intersects(PollFlags::IN) {
            shared.take_ink_wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lupa_core::ids::ElementId;

    #[test]
    fn matches_a11y_name_and_role() {
        let element = Element {
            id: ElementId(1),
            rect: Rect::new(280, 20, 80, 30),
            kind: ElementKind::Button,
            score: 1.0,
            text: Some("Save".to_owned()),
            icon_label: None,
            source: Source::Accessibility,
        };
        let elements = [element];
        assert_eq!(
            match_a11y(&elements, "where is the Save button"),
            Some((Rect::new(280, 20, 80, 30), "Save".to_owned()))
        );
        assert_eq!(match_a11y(&elements, "the field"), None);
        assert_eq!(match_a11y(&elements, "Save"), Some((Rect::new(280, 20, 80, 30), "Save".to_owned())));
    }

    #[test]
    fn snap_prefers_smallest_containing_element() {
        let outer = Element {
            id: ElementId(1),
            rect: Rect::new(0, 0, 400, 300),
            kind: ElementKind::Other,
            score: 1.0,
            text: Some("Window".to_owned()),
            icon_label: None,
            source: Source::Ocr,
        };
        let button = Element {
            id: ElementId(2),
            rect: Rect::new(100, 100, 80, 40),
            kind: ElementKind::Button,
            score: 1.0,
            text: Some("Save".to_owned()),
            icon_label: None,
            source: Source::Accessibility,
        };
        let elements = [outer, button];
        assert_eq!(
            snap_element(&elements, 150.0, 120.0),
            Some((Rect::new(100, 100, 80, 40), "Save".to_owned()))
        );
        assert_eq!(
            snap_element(&elements, 40.0, 40.0).map(|(_, label)| label),
            Some("Window".to_owned())
        );
        assert_eq!(snap_element(&elements, 500.0, 500.0), None);
    }

    #[test]
    fn grounding_parser_and_grammar_round_trip() {
        use lupa_mind::grounding::{GroundPoint, GRAMMAR, parse, prompt};
        for point in [
            GroundPoint { x: 0, y: 0 },
            GroundPoint { x: 500, y: 500 },
            GroundPoint { x: 1000, y: 1000 },
        ] {
            let answer = format!("{{\"x\": {}, \"y\": {}}}", point.x, point.y);
            assert_eq!(parse(&answer), Some(point));
        }
        assert!(GRAMMAR.contains("coord"));
        assert!(prompt("Save").ends_with("Target: Save"));
        assert_eq!(
            lupa_mind::grounding::point_to_window(
                GroundPoint { x: 500, y: 500 },
                800,
                600,
                2.0
            ),
            Some((200.0, 150.0))
        );
    }

    #[test]
    fn parse_user_ink_validates_count_bounds_and_finiteness() {
        let screen = Rect::new(0, 0, 100, 50);
        assert_eq!(
            parse_user_ink(&json!({"points": [[0, 0], [100, 50]]}), screen)
                .map(|points| points.len()),
            Some(2)
        );
        for bad in [
            json!({"points": []}),
            json!({"points": [[-1, 0]]}),
            json!({"points": [[0, 51]]}),
            json!({"points": [[0]]}),
            json!({"points": [[1e40, 0]]}),
            json!({}),
        ] {
            assert_eq!(parse_user_ink(&bad, screen), None, "{bad}");
        }
        let points: Vec<[u32; 2]> = (0..=MAX_USER_INK_POINTS)
            .map(|value| [value as u32 % 100, 0])
            .collect();
        let too_many = json!({"points": points});
        assert_eq!(parse_user_ink(&too_many, screen), None);
    }

    #[test]
    fn element_under_stroke_handles_circled_pointed_and_offscreen() {
        let element = Element {
            id: ElementId(7),
            rect: Rect::new(20, 20, 80, 40),
            kind: ElementKind::Button,
            score: 1.0,
            text: Some("Save".to_owned()),
            icon_label: None,
            source: Source::Accessibility,
        };
        let elements = [element];
        let circled = [
            InkPoint { x: 10.0, y: 10.0, t_ns: 0, pressure: 1.0 },
            InkPoint { x: 110.0, y: 10.0, t_ns: 0, pressure: 1.0 },
            InkPoint { x: 110.0, y: 70.0, t_ns: 0, pressure: 1.0 },
            InkPoint { x: 10.0, y: 70.0, t_ns: 0, pressure: 1.0 },
        ];
        assert_eq!(
            element_under_stroke(&elements, &circled, (0, 0), true)
                .map(|hit| hit.label),
            Some("Save".to_owned())
        );
        let pointed = [
            InkPoint { x: 120.0, y: 60.0, t_ns: 0, pressure: 1.0 },
            InkPoint { x: 140.0, y: 70.0, t_ns: 0, pressure: 1.0 },
        ];
        assert_eq!(
            element_under_stroke(&elements, &pointed, (100, 40), false)
                .map(|hit| hit.id),
            Some(ElementId(7))
        );
        let outside = [InkPoint { x: 200.0, y: 200.0, t_ns: 0, pressure: 1.0 }];
        assert!(element_under_stroke(&elements, &outside, (0, 0), false).is_none());
    }

    #[test]
    fn composite_user_ink_changes_frame_pixels() {
        let mut image = Rgba::new(40, 40, vec![0; 40 * 40 * 4]);
        let stroke = InkStroke {
            id: 1,
            agent: None,
            points: vec![
                InkPoint { x: 10.0, y: 10.0, t_ns: 0, pressure: 1.0 },
                InkPoint { x: 30.0, y: 10.0, t_ns: 0, pressure: 1.0 },
            ],
        };
        assert!(composite_user_ink(&mut image, 1.0, (0, 0), &[stroke]));
        let index = (10 * 40 + 20) * 4;
        assert_eq!(&image.data[index..index + 4], &[255, 255, 255, 255]);
        assert_eq!(image.pixel(39, 39), [0, 0, 0, 0]);
    }

    #[test]
    fn tiny_bounds_draw_arrow_from_cursor() {
        let cursor = CursorState {
            x: 5.0,
            y: 6.0,
            visible: true,
        };
        assert!(matches!(
            annotation_for(Rect::new(100, 100, 2, 2), cursor),
            Annotation::Arrow { .. }
        ));
        assert!(matches!(
            annotation_for(Rect::new(100, 100, 40, 20), cursor),
            Annotation::Circle { .. }
        ));
    }
}
