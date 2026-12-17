use lupa_core::ids::AgentId;

pub const MAX_POINTS: usize = 256;

const ACCUM_LIMIT: usize = 1024;
const MIN_DIST: f32 = 0.75;
const DEFAULT_EPSILON: f32 = 1.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub t_ns: u64,
    pub pressure: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub id: u64,
    pub agent: Option<AgentId>,
    pub points: Vec<Point>,
}

impl Stroke {
    pub fn bounds(&self) -> Option<Rect> {
        let first = self.points.first()?;
        let mut x0 = first.x;
        let mut y0 = first.y;
        let mut x1 = first.x;
        let mut y1 = first.y;
        for p in &self.points[1..] {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        Some(Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }

    pub fn path_len(&self) -> f32 {
        self.points
            .windows(2)
            .map(|w| seg_dist((w[0].x, w[0].y), (w[1].x, w[1].y), (w[1].x, w[1].y)))
            .sum()
    }
}

pub struct StrokeBuilder {
    id: u64,
    agent: Option<AgentId>,
    points: Vec<Point>,
    min_dist: f32,
}

impl StrokeBuilder {
    pub fn new(id: u64, agent: Option<AgentId>) -> Self {
        Self {
            id,
            agent,
            points: Vec::new(),
            min_dist: MIN_DIST,
        }
    }

    pub fn sample(&mut self, x: f32, y: f32, t_ns: u64, pressure: f32) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        if let Some(last) = self.points.last()
            && (x - last.x).hypot(y - last.y) < self.min_dist
        {
            return false;
        }
        let pressure = if pressure.is_finite() {
            pressure.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.points.push(Point {
            x,
            y,
            t_ns,
            pressure,
        });
        if self.points.len() > ACCUM_LIMIT {
            self.decimate();
        }
        true
    }

    pub fn finish(self) -> Stroke {
        self.finish_with(DEFAULT_EPSILON)
    }

    pub fn finish_with(self, epsilon: f32) -> Stroke {
        let eps = epsilon.max(0.0);
        let mut points = simplify(&self.points, eps);
        let mut eps = eps;
        while points.len() > MAX_POINTS {
            eps = if eps > 0.0 { eps * 1.5 } else { 0.5 };
            points = simplify(&self.points, eps);
        }
        Stroke {
            id: self.id,
            agent: self.agent,
            points,
        }
    }

    fn decimate(&mut self) {
        let n = self.points.len();
        let mut kept = Vec::with_capacity(n / 2 + 1);
        for i in (0..n).step_by(2) {
            kept.push(self.points[i]);
        }
        if (n - 1) % 2 == 1 {
            kept.push(self.points[n - 1]);
        }
        self.points = kept;
        self.min_dist *= 2.0;
    }
}

pub(crate) fn seg_dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= f32::EPSILON {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    (p.0 - (a.0 + t * dx)).hypot(p.1 - (a.1 + t * dy))
}

pub(crate) fn simplify(points: &[Point], eps: f32) -> Vec<Point> {
    let n = points.len();
    if n <= 2 {
        return points.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let pa = (points[a].x, points[a].y);
        let pb = (points[b].x, points[b].y);
        let mut far = (0usize, -1.0f32);
        for (i, p) in points.iter().enumerate().take(b).skip(a + 1) {
            let d = seg_dist((p.x, p.y), pa, pb);
            if d > far.1 {
                far = (i, d);
            }
        }
        if far.1 > eps {
            keep[far.0] = true;
            stack.push((a, far.0));
            stack.push((far.0, b));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f32, y: f32) -> Point {
        Point {
            x,
            y,
            t_ns: 0,
            pressure: 1.0,
        }
    }

    fn stroke(points: &[(f32, f32)]) -> Stroke {
        Stroke {
            id: 1,
            agent: None,
            points: points.iter().map(|&(x, y)| pt(x, y)).collect(),
        }
    }

    #[test]
    fn builder_skips_close_samples() {
        let mut b = StrokeBuilder::new(7, Some(AgentId(2)));
        assert!(b.sample(10.0, 10.0, 0, 1.0));
        assert!(!b.sample(10.2, 10.2, 1, 1.0));
        assert!(b.sample(11.0, 10.0, 2, 0.5));
        assert!(!b.sample(f32::NAN, 3.0, 3, 1.0));
        let s = b.finish();
        assert_eq!(s.id, 7);
        assert_eq!(s.agent, Some(AgentId(2)));
        assert_eq!(s.points.len(), 2);
        assert_eq!(s.points[1].pressure, 0.5);
    }

    #[test]
    fn builder_caps_points() {
        let mut b = StrokeBuilder::new(1, None);
        for i in 0..5000u32 {
            let t = i as f32 * 0.01;
            b.sample(t * 10.0, (t * 3.0).sin() * 40.0, i as u64, 0.8);
        }
        let s = b.finish();
        assert!(s.points.len() <= MAX_POINTS);
        assert!(s.points.len() >= 2);
        let first = s.points.first().unwrap();
        let last = s.points.last().unwrap();
        assert_eq!((first.x, first.y), (0.0, 0.0));
        assert!(last.x > 490.0 && last.x <= 499.9);
        assert!(first.t_ns == 0 && last.t_ns < 5000);
    }

    #[test]
    fn builder_decimates_during_accumulation() {
        let mut b = StrokeBuilder::new(1, None);
        for i in 0..2000u32 {
            b.sample(i as f32 * 1.0, 0.0, i as u64, 1.0);
        }
        assert!(b.points.len() <= ACCUM_LIMIT + 1);
        let s = b.finish_with(0.01);
        assert!(s.points.len() <= MAX_POINTS);
    }

    #[test]
    fn rdp_drops_collinear_points() {
        let mut b = StrokeBuilder::new(3, None);
        for i in 0..=10u32 {
            b.sample(i as f32, 5.0, i as u64, 1.0);
        }
        let s = b.finish();
        assert_eq!(s.points.len(), 2);
        assert_eq!(s.points[0].x, 0.0);
        assert_eq!(s.points[1].x, 10.0);
    }

    #[test]
    fn rdp_keeps_corners() {
        let mut b = StrokeBuilder::new(3, None);
        for i in 0..=10u32 {
            b.sample(i as f32, 0.0, i as u64, 1.0);
        }
        for i in 1..=10u32 {
            b.sample(10.0, i as f32, 10 + i as u64, 1.0);
        }
        let s = b.finish();
        assert_eq!(s.points.len(), 3);
        assert_eq!((s.points[1].x, s.points[1].y), (10.0, 0.0));
    }

    #[test]
    fn bounds_and_length() {
        let s = stroke(&[(0.0, 0.0), (10.0, 0.0), (10.0, 20.0)]);
        let r = s.bounds().unwrap();
        assert_eq!(
            r,
            Rect {
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 20.0
            }
        );
        assert!((s.path_len() - 30.0).abs() < 1e-4);
        let empty = Stroke {
            id: 0,
            agent: None,
            points: vec![],
        };
        assert_eq!(empty.bounds(), None);
        assert_eq!(empty.path_len(), 0.0);
    }

    #[test]
    fn seg_dist_clamps_to_segment() {
        assert!((seg_dist((5.0, 3.0), (0.0, 0.0), (10.0, 0.0)) - 3.0).abs() < 1e-5);
        assert!((seg_dist((-4.0, 0.0), (0.0, 0.0), (10.0, 0.0)) - 4.0).abs() < 1e-5);
        assert!((seg_dist((3.0, 4.0), (0.0, 0.0), (0.0, 0.0)) - 5.0).abs() < 1e-5);
    }
}
