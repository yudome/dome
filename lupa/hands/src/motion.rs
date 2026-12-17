use std::f32::consts::PI;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn distance(self, other: Self) -> f32 {
        (other.x - self.x).hypot(other.y - self.y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Deliberate,
    Balanced,
    Fast,
    Instant,
}

impl Preset {
    pub fn coefficients(self) -> (f32, f32) {
        match self {
            Self::Deliberate => (0.24, 0.20),
            Self::Balanced => (0.12, 0.13),
            Self::Fast => (0.06, 0.065),
            Self::Instant => (0.0, 0.0),
        }
    }

    pub fn duration_ms(self, distance: f32, width: f32) -> f32 {
        if self == Self::Instant {
            return 0.0;
        }
        let (a, b) = self.coefficients();
        fitts_ms(distance, width, a, b)
    }
}

pub fn fitts_ms(distance: f32, width: f32, a: f32, b: f32) -> f32 {
    let distance = distance.max(0.0);
    let width = width.max(1e-3);
    (a + b * (distance / width + 1.0).log2()) * 1000.0
}

pub fn min_jerk(t: f32) -> f32 {
    let t = f64::from(t.clamp(0.0, 1.0));
    (t * t * t * (10.0 + t * (-15.0 + 6.0 * t))) as f32
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    pub preset: Preset,
    pub curvature: f32,
    pub overshoot: f32,
}

impl Curve {
    pub const fn new(preset: Preset) -> Self {
        Self {
            preset,
            curvature: 0.0,
            overshoot: 0.0,
        }
    }
}

impl Default for Curve {
    fn default() -> Self {
        Self::new(Preset::Balanced)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub at_ms: f32,
    pub pos: Point,
}

#[derive(Clone, Debug)]
pub struct Stepper {
    from: Point,
    to: Point,
    duration_ms: f32,
    step_ms: f32,
    curvature: f32,
    overshoot: f32,
    index: u32,
    single: bool,
    done: bool,
}

impl Stepper {
    pub fn new(from: Point, to: Point, target_width: f32, curve: Curve, refresh_hz: f32) -> Self {
        let distance = from.distance(to);
        let duration_ms = curve.preset.duration_ms(distance, target_width);
        let hz = if refresh_hz.is_finite() {
            refresh_hz.clamp(1.0, 10_000.0)
        } else {
            120.0
        };
        let single = curve.preset == Preset::Instant
            || distance == 0.0
            || !duration_ms.is_finite()
            || duration_ms <= 0.0;
        Self {
            from,
            to,
            duration_ms: if single { 0.0 } else { duration_ms },
            step_ms: 1000.0 / hz,
            curvature: curve.curvature,
            overshoot: curve.overshoot.max(0.0),
            index: 0,
            single,
            done: false,
        }
    }

    pub fn duration_ms(&self) -> f32 {
        self.duration_ms
    }

    pub fn is_instant(&self) -> bool {
        self.single
    }

    fn at(&self, p: f32) -> Point {
        let p = p.clamp(0.0, 1.0);
        let displacement = if self.overshoot > 0.0 {
            const MAIN: f32 = 0.75;
            if p <= MAIN {
                (1.0 + self.overshoot) * min_jerk(p / MAIN)
            } else {
                1.0 + self.overshoot * (1.0 - min_jerk((p - MAIN) / (1.0 - MAIN)))
            }
        } else {
            min_jerk(p)
        };
        let dx = self.to.x - self.from.x;
        let dy = self.to.y - self.from.y;
        let mut x = self.from.x + dx * displacement;
        let mut y = self.from.y + dy * displacement;
        if self.curvature != 0.0 {
            let length = dx.hypot(dy);
            if length > 0.0 {
                let offset = length * self.curvature * (PI * p).sin();
                x -= dy / length * offset;
                y += dx / length * offset;
            }
        }
        Point::new(x, y)
    }
}

impl Iterator for Stepper {
    type Item = Sample;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        if self.single {
            self.done = true;
            return Some(Sample {
                at_ms: 0.0,
                pos: self.to,
            });
        }
        let at_ms = self.index as f32 * self.step_ms;
        if at_ms >= self.duration_ms {
            self.done = true;
            return Some(Sample {
                at_ms: self.duration_ms,
                pos: self.to,
            });
        }
        self.index += 1;
        Some(Sample {
            at_ms,
            pos: self.at(at_ms / self.duration_ms),
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        if self.done {
            return (0, Some(0));
        }
        if self.single {
            return (1, Some(1));
        }
        let remaining = ((self.duration_ms - self.index as f32 * self.step_ms) / self.step_ms)
            .max(0.0)
            .ceil() as usize
            + 1;
        (remaining, Some(remaining))
    }
}

impl std::iter::FusedIterator for Stepper {}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_count(preset: Preset, hz: f32) -> usize {
        Stepper::new(
            Point::new(10.0, 10.0),
            Point::new(410.0, 210.0),
            24.0,
            Curve::new(preset),
            hz,
        )
        .count()
    }

    #[test]
    fn min_jerk_endpoints() {
        assert_eq!(min_jerk(0.0), 0.0);
        assert_eq!(min_jerk(1.0), 1.0);
        assert_eq!(min_jerk(-5.0), 0.0);
        assert_eq!(min_jerk(5.0), 1.0);
    }

    #[test]
    fn min_jerk_monotonic() {
        let mut previous = 0.0;
        for i in 0..=1000 {
            let value = min_jerk(i as f32 / 1000.0);
            assert!(value >= previous);
            previous = value;
        }
    }

    #[test]
    fn endpoints_exact() {
        let from = Point::new(13.0, 29.0);
        let to = Point::new(913.0, 629.0);
        let stepper = Stepper::new(from, to, 24.0, Curve::new(Preset::Balanced), 120.0);
        let duration = stepper.duration_ms();
        let samples: Vec<Sample> = stepper.collect();
        assert!(samples.len() > 2);
        assert_eq!(samples.first().unwrap().pos, from);
        assert_eq!(samples.first().unwrap().at_ms, 0.0);
        assert_eq!(samples.last().unwrap().pos, to);
        assert_eq!(samples.last().unwrap().at_ms, duration);
    }

    #[test]
    fn timestamps_and_progress_monotonic() {
        let from = Point::new(0.0, 0.0);
        let to = Point::new(600.0, 300.0);
        let samples: Vec<Sample> =
            Stepper::new(from, to, 24.0, Curve::new(Preset::Deliberate), 120.0).collect();
        let dx = to.x - from.x;
        let dy = to.y - from.y;
        let length_sq = dx * dx + dy * dy;
        let mut last_ms = -1.0;
        let mut last_progress = -1e-6;
        for sample in samples {
            assert!(sample.at_ms > last_ms);
            last_ms = sample.at_ms;
            let progress =
                ((sample.pos.x - from.x) * dx + (sample.pos.y - from.y) * dy) / length_sq;
            assert!(progress >= last_progress);
            assert!(progress <= 1.0 + 1e-6);
            last_progress = progress;
        }
        assert!((last_progress - 1.0).abs() < 1e-6);
    }

    #[test]
    fn fitts_monotonic_in_distance() {
        let near = fitts_ms(50.0, 24.0, 0.12, 0.13);
        let mid = fitts_ms(300.0, 24.0, 0.12, 0.13);
        let far = fitts_ms(1200.0, 24.0, 0.12, 0.13);
        assert!(near < mid);
        assert!(mid < far);
    }

    #[test]
    fn fitts_inverse_in_width() {
        let small = fitts_ms(800.0, 8.0, 0.12, 0.13);
        let medium = fitts_ms(800.0, 32.0, 0.12, 0.13);
        let large = fitts_ms(800.0, 128.0, 0.12, 0.13);
        assert!(small > medium);
        assert!(medium > large);
        assert!(fitts_ms(0.0, 0.0, 0.12, 0.13).is_finite());
    }

    #[test]
    fn presets_are_ordered() {
        for (distance, width) in [(0.0, 24.0), (40.0, 8.0), (800.0, 24.0), (2000.0, 64.0)] {
            let deliberate = Preset::Deliberate.duration_ms(distance, width);
            let balanced = Preset::Balanced.duration_ms(distance, width);
            let fast = Preset::Fast.duration_ms(distance, width);
            let instant = Preset::Instant.duration_ms(distance, width);
            assert!(deliberate > balanced, "{deliberate} > {balanced}");
            assert!(balanced > fast, "{balanced} > {fast}");
            assert!(fast > instant);
            assert_eq!(instant, 0.0);
        }
    }

    #[test]
    fn preset_sample_counts_ordered() {
        let deliberate = sample_count(Preset::Deliberate, 120.0);
        let balanced = sample_count(Preset::Balanced, 120.0);
        let fast = sample_count(Preset::Fast, 120.0);
        assert!(deliberate > balanced);
        assert!(balanced > fast);
        assert_eq!(sample_count(Preset::Instant, 120.0), 1);
    }

    #[test]
    fn instant_is_single_target_step() {
        let to = Point::new(55.0, 66.0);
        let samples: Vec<Sample> = Stepper::new(
            Point::new(1.0, 2.0),
            to,
            24.0,
            Curve::new(Preset::Instant),
            240.0,
        )
        .collect();
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].pos, to);
        assert_eq!(samples[0].at_ms, 0.0);
    }

    #[test]
    fn faster_refresh_yields_more_samples() {
        let slow = sample_count(Preset::Balanced, 60.0);
        let fast = sample_count(Preset::Balanced, 240.0);
        assert!(fast > slow * 3);
    }

    #[test]
    fn zero_distance_single_step() {
        let point = Point::new(4.0, 5.0);
        let samples: Vec<Sample> =
            Stepper::new(point, point, 24.0, Curve::new(Preset::Deliberate), 120.0).collect();
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].pos, point);
    }

    #[test]
    fn curvature_keeps_endpoints_and_bends_path() {
        let from = Point::new(0.0, 0.0);
        let to = Point::new(100.0, 0.0);
        let curve = Curve {
            curvature: 0.2,
            ..Curve::new(Preset::Fast)
        };
        let samples: Vec<Sample> = Stepper::new(from, to, 24.0, curve, 240.0).collect();
        assert_eq!(samples.first().unwrap().pos, from);
        assert_eq!(samples.last().unwrap().pos, to);
        assert!(samples.iter().any(|sample| sample.pos.y.abs() > 1.0));
    }

    #[test]
    fn overshoot_passes_target_then_returns() {
        let from = Point::new(0.0, 0.0);
        let to = Point::new(100.0, 0.0);
        let curve = Curve {
            overshoot: 0.1,
            ..Curve::new(Preset::Balanced)
        };
        let samples: Vec<Sample> = Stepper::new(from, to, 24.0, curve, 240.0).collect();
        assert!(samples.iter().any(|sample| sample.pos.x > 101.0));
        assert_eq!(samples.last().unwrap().pos, to);
    }

    #[test]
    fn size_hint_matches_iterator() {
        let stepper = Stepper::new(
            Point::new(0.0, 0.0),
            Point::new(200.0, 200.0),
            24.0,
            Curve::new(Preset::Balanced),
            120.0,
        );
        let (hint, _) = stepper.size_hint();
        assert_eq!(hint, stepper.count());
    }
}
