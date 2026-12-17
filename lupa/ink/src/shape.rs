use crate::stroke::{Rect, Stroke, seg_dist, simplify};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hint {
    Enclosure { bounds: Rect },
    Arrow { tail: (f32, f32), head: (f32, f32) },
    Cross { bounds: Rect },
    Underline { bounds: Rect },
    Freeform,
}

const SIMPLIFY_EPS: f32 = 1.0;
const SHARP_TURN_COS: f32 = -0.17;

pub fn classify(stroke: &Stroke) -> Hint {
    let pts = simplify(&stroke.points, SIMPLIFY_EPS);
    let n = pts.len();
    if n < 2 {
        return Hint::Freeform;
    }
    let Some(bounds) = stroke.bounds() else {
        return Hint::Freeform;
    };
    let diag = bounds.w.hypot(bounds.h);
    if diag < 8.0 {
        return Hint::Freeform;
    }
    let len = polyline_len(&pts);
    let first = (pts[0].x, pts[0].y);
    let last = (pts[n - 1].x, pts[n - 1].y);
    let end_gap = seg_dist(last, first, first);
    let turns = sharp_turns(&pts, diag);

    if end_gap <= (0.2 * len).max(6.0)
        && len >= 1.5 * diag
        && bounds.w.min(bounds.h) >= 10.0
        && bounds.w.min(bounds.h) >= 0.25 * bounds.w.max(bounds.h)
        && (turns.0 == 0 || turns.1 == 0)
    {
        return Hint::Enclosure { bounds };
    }

    if let Some(hint) = arrow(&pts, first, len) {
        return hint;
    }

    if turns.0 + turns.1 >= 2 && len >= 2.0 * diag {
        return Hint::Cross { bounds };
    }

    if bounds.w >= 12.0 && bounds.h <= (0.15 * bounds.w).max(4.0) && len <= 1.2 * bounds.w {
        return Hint::Underline { bounds };
    }

    Hint::Freeform
}

fn polyline_len(pts: &[crate::stroke::Point]) -> f32 {
    pts.windows(2)
        .map(|w| {
            let a = (w[0].x, w[0].y);
            let b = (w[1].x, w[1].y);
            seg_dist(a, b, b)
        })
        .sum()
}

fn arrow(pts: &[crate::stroke::Point], tail: (f32, f32), _len: f32) -> Option<Hint> {
    let n = pts.len();
    if n < 3 {
        return None;
    }
    let mut far = (0usize, -1.0f32);
    for (i, p) in pts.iter().enumerate().skip(1) {
        let d = seg_dist((p.x, p.y), tail, tail);
        if d > far.1 {
            far = (i, d);
        }
    }
    let (hi, hd) = far;
    if hd < 12.0 || hi >= n - 1 {
        return None;
    }
    let head = (pts[hi].x, pts[hi].y);
    let wing_thresh = (0.05 * hd).max(2.0);
    let has_wing = pts[hi + 1..].iter().any(|p| {
        let q = (p.x, p.y);
        seg_dist(q, tail, head) >= wing_thresh && seg_dist(q, head, head) <= 0.5 * hd
    });
    has_wing.then_some(Hint::Arrow { tail, head })
}

fn sharp_turns(pts: &[crate::stroke::Point], diag: f32) -> (usize, usize) {
    let min_seg = (0.02 * diag).max(1.0);
    let mut pos = 0;
    let mut neg = 0;
    let mut prev: Option<(f32, f32)> = None;
    for w in pts.windows(2) {
        let dx = w[1].x - w[0].x;
        let dy = w[1].y - w[0].y;
        let l = dx.hypot(dy);
        if l < min_seg {
            continue;
        }
        let dir = (dx / l, dy / l);
        if let Some(p) = prev
            && p.0 * dir.0 + p.1 * dir.1 < SHARP_TURN_COS
        {
            if p.0 * dir.1 - p.1 * dir.0 > 0.0 {
                pos += 1;
            } else {
                neg += 1;
            }
        }
        prev = Some(dir);
    }
    (pos, neg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stroke::{Point, Rect};
    use lupa_core::ids::AgentId;

    fn stroke(xy: &[(f32, f32)]) -> Stroke {
        Stroke {
            id: 1,
            agent: None,
            points: xy
                .iter()
                .enumerate()
                .map(|(i, &(x, y))| Point {
                    x,
                    y,
                    t_ns: i as u64,
                    pressure: 1.0,
                })
                .collect(),
        }
    }

    fn circle(cx: f32, cy: f32, rx: f32, ry: f32, n: usize) -> Stroke {
        let xy: Vec<(f32, f32)> = (0..=n)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / n as f32;
                (cx + rx * a.cos(), cy + ry * a.sin())
            })
            .collect();
        stroke(&xy)
    }

    fn approx_rect(r: Rect, x: f32, y: f32, w: f32, h: f32) {
        assert!((r.x - x).abs() < 0.05, "x {}", r.x);
        assert!((r.y - y).abs() < 0.05, "y {}", r.y);
        assert!((r.w - w).abs() < 0.05, "w {}", r.w);
        assert!((r.h - h).abs() < 0.05, "h {}", r.h);
    }

    #[test]
    fn circle_is_enclosure() {
        let s = circle(100.0, 100.0, 50.0, 50.0, 64);
        let Hint::Enclosure { bounds } = classify(&s) else {
            panic!("not enclosure: {:?}", classify(&s));
        };
        approx_rect(bounds, 50.0, 50.0, 100.0, 100.0);
    }

    #[test]
    fn ellipse_and_rectangle_are_enclosures() {
        assert!(matches!(
            classify(&circle(200.0, 100.0, 80.0, 30.0, 64)),
            Hint::Enclosure { .. }
        ));
        let rect = stroke(&[
            (10.0, 10.0),
            (100.0, 10.0),
            (100.0, 60.0),
            (10.0, 60.0),
            (10.0, 10.0),
        ]);
        let Hint::Enclosure { bounds } = classify(&rect) else {
            panic!("not enclosure");
        };
        approx_rect(bounds, 10.0, 10.0, 90.0, 50.0);
    }

    #[test]
    fn open_arc_and_line_are_not_enclosures() {
        let arc: Vec<(f32, f32)> = (0..=40)
            .map(|i| {
                let a = std::f32::consts::PI * i as f32 / 40.0;
                (100.0 + 50.0 * a.cos(), 100.0 + 50.0 * a.sin())
            })
            .collect();
        assert_eq!(classify(&stroke(&arc)), Hint::Freeform);
        let line = stroke(&[(0.0, 0.0), (100.0, 0.0)]);
        assert!(matches!(classify(&line), Hint::Underline { .. }));
        let out_and_back = stroke(&[(0.0, 0.0), (100.0, 0.0), (0.0, 0.0)]);
        assert!(!matches!(classify(&out_and_back), Hint::Enclosure { .. }));
    }

    #[test]
    fn arrow_tail_to_head() {
        let s = stroke(&[
            (0.0, 0.0),
            (50.0, 0.0),
            (100.0, 0.0),
            (88.0, 10.0),
            (88.0, -10.0),
        ]);
        let Hint::Arrow { tail, head } = classify(&s) else {
            panic!("not arrow: {:?}", classify(&s));
        };
        assert_eq!(tail, (0.0, 0.0));
        assert_eq!(head, (100.0, 0.0));

        let angled = stroke(&[(10.0, 10.0), (60.0, 60.0), (48.0, 62.0), (62.0, 48.0)]);
        let Hint::Arrow { tail, head } = classify(&angled) else {
            panic!("not arrow: {:?}", classify(&angled));
        };
        assert_eq!(tail, (10.0, 10.0));
        assert_eq!(head, (60.0, 60.0));
    }

    #[test]
    fn checkmark_and_v_are_freeform() {
        let check = stroke(&[(0.0, 20.0), (20.0, 40.0), (70.0, 0.0)]);
        assert_eq!(classify(&check), Hint::Freeform);
        let v = stroke(&[(0.0, 0.0), (40.0, 50.0), (80.0, 0.0)]);
        assert_eq!(classify(&v), Hint::Freeform);
    }

    #[test]
    fn horizontal_line_is_underline() {
        let s = stroke(&[(10.0, 100.0), (150.0, 100.0), (300.0, 102.0)]);
        let Hint::Underline { bounds } = classify(&s) else {
            panic!("not underline");
        };
        approx_rect(bounds, 10.0, 100.0, 290.0, 2.0);
    }

    #[test]
    fn x_and_zigzag_are_cross() {
        let x = stroke(&[(0.0, 0.0), (40.0, 40.0), (0.0, 40.0), (40.0, 0.0)]);
        assert!(matches!(classify(&x), Hint::Cross { .. }));
        let zigzag = stroke(&[
            (0.0, 0.0),
            (40.0, 0.0),
            (0.0, 4.0),
            (40.0, 8.0),
            (0.0, 12.0),
        ]);
        let Hint::Cross { bounds } = classify(&zigzag) else {
            panic!("not cross: {:?}", classify(&zigzag));
        };
        approx_rect(bounds, 0.0, 0.0, 40.0, 12.0);
    }

    #[test]
    fn sine_and_dot_are_freeform() {
        let sine: Vec<(f32, f32)> = (0..=80)
            .map(|i| {
                let x = i as f32 * 2.5;
                (x, 50.0 + 20.0 * (x * 0.05).sin())
            })
            .collect();
        assert_eq!(classify(&stroke(&sine)), Hint::Freeform);
        assert_eq!(classify(&stroke(&[(5.0, 5.0)])), Hint::Freeform);
        assert_eq!(classify(&stroke(&[])), Hint::Freeform);
        let tick = stroke(&[(0.0, 0.0), (3.0, 2.0)]);
        assert_eq!(classify(&tick), Hint::Freeform);
    }

    #[test]
    fn annotation_roundtrip() {
        use crate::annotate::Annotation;

        let bounds = Rect {
            x: 50.0,
            y: 50.0,
            w: 100.0,
            h: 100.0,
        };
        let s = Annotation::Circle { bounds }.stroke(9, AgentId(3));
        assert_eq!(s.id, 9);
        assert_eq!(s.agent, Some(AgentId(3)));
        assert!(s.points.len() <= crate::stroke::MAX_POINTS);
        let Hint::Enclosure { bounds: b } = classify(&s) else {
            panic!("circle annotation not enclosure");
        };
        approx_rect(b, 50.0, 50.0, 100.0, 100.0);

        let from = (20.0, 30.0);
        let to = (220.0, 130.0);
        let s = Annotation::Arrow { from, to }.stroke(10, AgentId(3));
        let Hint::Arrow { tail, head } = classify(&s) else {
            panic!("arrow annotation not arrow: {:?}", classify(&s));
        };
        assert!((tail.0 - from.0).abs() < 1e-4 && (tail.1 - from.1).abs() < 1e-4);
        assert!((head.0 - to.0).abs() < 1e-4 && (head.1 - to.1).abs() < 1e-4);

        let ub = Rect {
            x: 30.0,
            y: 90.0,
            w: 180.0,
            h: 20.0,
        };
        let s = Annotation::Underline { bounds: ub }.stroke(11, AgentId(3));
        let Hint::Underline { bounds: b } = classify(&s) else {
            panic!("underline annotation not underline: {:?}", classify(&s));
        };
        approx_rect(b, 30.0, 110.0, 180.0, 0.0);
    }

    #[test]
    fn annotation_is_deterministic() {
        use crate::annotate::Annotation;

        let a = Annotation::Circle {
            bounds: Rect {
                x: 0.0,
                y: 0.0,
                w: 80.0,
                h: 40.0,
            },
        };
        assert_eq!(a.stroke(1, AgentId(2)), a.stroke(1, AgentId(2)));
        let arrow = Annotation::Arrow {
            from: (0.0, 0.0),
            to: (10.0, 0.0),
        };
        let s = arrow.stroke(1, AgentId(2));
        assert_eq!(s.points.len(), 5);
        assert!(s.points.windows(2).all(|w| w[0].t_ns < w[1].t_ns));
        let same = Annotation::Arrow {
            from: (5.0, 5.0),
            to: (5.0, 5.0),
        };
        assert_eq!(same.stroke(1, AgentId(2)).points.len(), 2);
    }
}
