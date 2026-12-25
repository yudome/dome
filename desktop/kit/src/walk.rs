use crate::{Color, Line, Motion, Node, effect, glide::{self, Moves, left}, part::{Slot, el, part}};
use rune::{Curve, ElementShader, Live, ShaderPending};
use std::{cell::RefCell, collections::VecDeque, time::Duration};

const PAIRS: usize = 12;

type Point = (f32, f32);
struct Along { turn: u64, by: Point, curve: Curve, since: Option<f64> }

#[derive(Default)]
struct Step { to: Point, curve: Option<Curve>, along: Option<Along>, goal: Point, from: Point, now: Point, since: f64, trail: VecDeque<Point>, most: usize, calm: f64, stirred: f64 }

struct Stride { step: RefCell<Step>, now: Live<[f32; 2]>, count: Live<[f32; 4]>, line: [Live<[f32; 4]>; PAIRS] }

impl Stride {
    fn new() -> Self { Self { step: RefCell::default(), now: Live::new([0.0; 2]), count: Live::new([0.0; 4]), line: std::array::from_fn(|_| Live::new([0.0; 4])) } }
    fn show(&self, s: &Step) {
        self.now.set([s.now.0, s.now.1]);
        self.count.set([s.trail.len() as f32, 0.0, 0.0, 0.0]);
        let at = |i: usize| s.trail.get(i).copied().unwrap_or_default();
        for (i, pair) in self.line.iter().enumerate() { let (a, b) = (at(2 * i), at(2 * i + 1)); pair.set([a.0, a.1, b.0, b.1]); }
    }
}

impl Step {
    fn mark(&mut self, clock: f64) {
        if self.most == 0 { return }
        self.trail.push_back(self.now);
        while self.trail.len() > self.most { self.trail.pop_front(); }
        self.stirred = clock;
    }
    fn go(&mut self, clock: f64) -> bool {
        let Some(curve) = self.curve else { return false };
        let share = if clock - self.since >= f64::from(curve.logical_duration()) { 0.0 } else { left(curve, (clock - self.since) as f32) };
        let next = (self.goal.0 + (self.from.0 - self.goal.0) * share, self.goal.1 + (self.from.1 - self.goal.1) * share);
        if next.0 != self.now.0 { self.now.0 = next.0; self.mark(clock) }
        if next.1 != self.now.1 { self.now.1 = next.1; self.mark(clock) }
        let mut goes = false;
        let mut goal = self.to;
        if let Some(a) = &mut self.along {
            let spent = clock - *a.since.get_or_insert(clock);
            goes = spent < f64::from(a.curve.logical_duration());
            let share = if goes { 1.0 - left(a.curve, spent as f32) } else { 1.0 };
            goal = (goal.0 + a.by.0 * share, goal.1 + a.by.1 * share);
        }
        if goal != self.goal { (self.from, self.goal, self.since) = (self.now, goal, clock) }
        goes || self.now != self.goal
    }
}

impl Moves for Stride {
    fn wake(&self, clock: f64) -> Option<Duration> {
        let mut s = self.step.borrow_mut();
        if !clock.is_finite() {
            let by = s.along.as_mut().map_or((0.0, 0.0), |a| { a.since = Some(f64::NEG_INFINITY); a.by });
            s.goal = (s.to.0 + by.0, s.to.1 + by.1);
            (s.from, s.now) = (s.goal, s.goal);
            s.trail.clear();
            self.show(&s);
            return None;
        }
        let goes = s.go(clock);
        let rests = clock - s.stirred;
        if rests >= s.calm { s.trail.clear() }
        self.show(&s);
        if goes { Some(Duration::ZERO) } else { (!s.trail.is_empty()).then(|| Duration::from_secs_f64((s.calm - rests).max(0.001))) }
    }
}

pub struct Walk<S> { slot: Slot, inside: Node<S>, to: Point, motion: Motion, along: Option<(u64, Point, Motion)>, trail: Option<(usize, Line, Color, Motion)> }
part!(Walk<S>);

impl<S> Walk<S> {
    #[track_caller]
    pub fn new(inside: impl Into<Node<S>>, x: f32, y: f32, motion: Motion) -> Self { Self { slot: Slot::new("Walk"), inside: inside.into(), to: (x, y), motion, along: None, trail: None } }
    pub fn along(mut self, turn: u64, by: (f32, f32), motion: Motion) -> Self { self.along = Some((turn, by, motion)); self }
    pub fn trail(mut self, most: usize, line: Line, color: Color, calm: Motion) -> Self { self.trail = Some((most.min(2 * PAIRS), line, color, calm)); self }
}

impl<S> From<Walk<S>> for Node<S> {
    fn from(w: Walk<S>) -> Self {
        let stride = glide::kept(&format!("{} walk", w.slot.place()), Stride::new);
        {
            let mut s = stride.step.borrow_mut();
            (s.to, s.curve) = (w.to, Some(w.motion.plays()));
            match (&mut s.along, w.along) {
                (Some(old), Some((turn, by, _))) if old.turn == turn => old.by = by,
                (old, new) => *old = new.map(|(turn, by, m)| Along { turn, by, curve: m.plays(), since: None }),
            }
            if let Some((most, _, _, calm)) = w.trail { (s.most, s.calm) = (most, f64::from(calm.spring().duration)) }
        }
        glide::drawn(stride.clone());
        let line = w.trail.map(|(_, line, color, _)| {
            let shader = ElementShader::new(effect::TRAIL.spec()).pending(ShaderPending::Hidden).uniform_vec4(color.seen()).uniform_vec4([line.px(), 0.0, 0.0, 0.0]).live_vec4(&stride.count);
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(rune::Color::WHITE).shader(stride.line.iter().fold(shader, ElementShader::live_vec4))
        });
        let hand = el().absolute(0.0, 0.0).live_offset(&stride.now).child(w.inside.0);
        Node::new(glide::starts(w.slot.put(el())).children(line).child(hand))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Easing;

    fn stride(to: Point) -> Stride {
        let s = Stride::new();
        { let mut s = s.step.borrow_mut(); (s.to, s.curve, s.most, s.calm) = (to, Some(Curve::tween(0.1, Easing::Linear)), 4, 0.14) }
        s
    }

    #[test]
    fn it_walks_to_its_point_draws_stairs_and_rests() {
        let s = stride((100.0, 50.0));
        assert_eq!((s.wake(1.0), s.now.get()), (Some(Duration::ZERO), [0.0; 2]));
        s.wake(1.05);
        assert!((s.now.get()[0] - 50.0).abs() < 0.1 && (s.now.get()[1] - 25.0).abs() < 0.1);
        assert_eq!(s.count.get()[0], 2.0);
        let stair = s.line[0].get();
        assert!(stair[1] == 0.0 && stair[0] == stair[2] && stair[3] > 0.0, "across first, then down");
        assert!(s.wake(1.1).is_some_and(|d| d > Duration::ZERO), "it is there and waits to wipe its trail");
        assert_eq!((s.now.get(), s.wake(1.25), s.count.get()[0]), ([100.0, 50.0], None, 0.0));
    }

    #[test]
    fn it_is_carried_along_a_stroke() {
        let s = stride((10.0, 0.0));
        s.step.borrow_mut().along = Some(Along { turn: 1, by: (100.0, 0.0), curve: Curve::tween(1.0, Easing::Linear), since: None });
        for i in 0..=50 { s.wake(f64::from(i) / 50.0); }
        let half = s.now.get()[0];
        assert!(half > 95.0 && half < 109.0, "{half} lags a little");
        assert_eq!((s.wake(2.0).is_some(), s.wake(f64::INFINITY), s.now.get()), (true, None, [110.0, 0.0]));
    }
}
