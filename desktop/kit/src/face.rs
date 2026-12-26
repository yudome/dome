use crate::{Node, effect, glide::{self, Moves}, part::{Slot, part}};
use rune::{ElementShader, Live, ShaderPending, ShaderSpec};
use crate::part::el;
use std::{cell::RefCell, rc::Rc, time::{Duration, Instant}};

const ROUND: f64 = 62.83185307179586;
const EVERY: f64 = 2.6;
const CLOSE: f64 = 0.07;
const OPEN: f64 = 0.26;
const CALM: f32 = 26.4;
const ARM: f32 = 2.5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mood { #[default] Idle, Listening, Thinking, Working, Blocked, Error, Done, Controlling }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Skin { pub top: [u8; 3], pub low: [u8; 3], pub spot: [u8; 3], pub dark: [u8; 3], pub tint: Option<[u8; 3]> }

impl Default for Skin {
    fn default() -> Self { Self { top: [0xf2, 0xb4, 0xff], low: [0x91, 0x68, 0xff], spot: [0x62, 0x42, 0xfa], dark: [0x1a, 0x03, 0x49], tint: None } }
}

#[derive(Default)]
struct Motion { point: Option<(f32, f32)>, seat: [f32; 4], mood: Mood, calm: bool, hears: f32, looks: [f32; 2], leans: f32, weights: [f32; 8], clock: f64, beat: f64, voice: f32, look: [f32; 2], lean: f32, last: Option<f64>, rest: Option<Instant>, since: Option<Instant> }

fn one(mood: Mood) -> [f32; 8] { std::array::from_fn(|i| if i == mood as usize { 1.0 } else { 0.0 }) }

fn ease(v: &mut f32, to: f32, rate: f64, dt: f64) -> bool {
    *v += (to - *v) * (1.0 - (-dt * rate).exp()) as f32;
    if (to - *v).abs() < 0.001 { *v = to }
    *v != to
}

impl Motion {
    fn aim(&mut self) {
        let ([x, y, w, h], Some((to_x, to_y))) = (self.seat, self.point) else { return };
        let arm = w.min(h) * ARM;
        if arm > 0.0 { self.looks = [((to_x - x - w / 2.0) / arm).tanh(), -((to_y - y - h / 2.0) / arm / 2.0).tanh()] }
    }
    fn blinks(&self) -> bool { !matches!(self.mood, Mood::Error | Mood::Working | Mood::Done | Mood::Controlling) }
    fn lids(&self) -> f32 {
        (if self.beat < CLOSE { 1.0 - self.beat / CLOSE } else if self.beat < CLOSE + OPEN { 1.0 - (1.0 - (self.beat - CLOSE) / OPEN).powi(3) } else { 1.0 }) as f32
    }
    fn step(&mut self, dt: f64) -> bool {
        let to = one(self.mood);
        let mut moves = false;
        for (w, to) in self.weights.iter_mut().zip(to) { moves |= ease(w, to, 10.0, dt) }
        moves |= ease(&mut self.voice, if self.mood == Mood::Listening { self.hears } else { 0.0 }, 16.0, dt);
        for i in 0..2 { moves |= ease(&mut self.look[i], self.looks[i], 12.5, dt) }
        moves |= ease(&mut self.lean, self.leans, 8.0, dt);
        self.beat += dt;
        if self.calm && matches!(self.mood, Mood::Idle | Mood::Blocked | Mood::Error) { return moves || self.beat < CLOSE + OPEN }
        if self.beat >= EVERY { self.beat = if self.blinks() { self.beat % EVERY } else { CLOSE + OPEN } }
        self.clock = (self.clock + dt) % ROUND;
        true
    }
}

struct Shown { motion: RefCell<Motion>, now: Live<[f32; 4]>, eyes: Live<[f32; 4]>, first: Live<[f32; 4]>, second: Live<[f32; 4]> }

impl Shown {
    fn show(&self) {
        let m = self.motion.borrow();
        let [a, b, c, d, e, f, g, h] = m.weights;
        self.now.set([m.clock as f32, m.voice, m.lids(), 0.0]);
        self.eyes.set([-1.0, m.look[0], m.look[1], m.lean]);
        self.first.set([a, b, c, d]);
        self.second.set([e, f, g, h]);
    }
}

#[derive(Clone)]
pub struct FaceMotion(Rc<Shown>);

impl Default for FaceMotion {
    fn default() -> Self {
        let motion = Motion { weights: one(Mood::Idle), beat: CLOSE + OPEN, ..Motion::default() };
        let made = Self(Rc::new(Shown { motion: RefCell::new(motion), now: Live::new([0.0; 4]), eyes: Live::new([0.0; 4]), first: Live::new([0.0; 4]), second: Live::new([0.0; 4]) }));
        made.0.show();
        made
    }
}

impl FaceMotion {
    fn set(&self, f: impl FnOnce(&mut Motion)) { f(&mut self.0.motion.borrow_mut()) }
    pub fn feel(&self, mood: Mood) { self.set(|m| m.mood = mood) }
    pub fn hear(&self, level: f32) { self.set(|m| m.hears = level.clamp(0.0, 1.0)) }
    pub fn look(&self, x: f32, y: f32) { self.set(|m| m.looks = [x.clamp(-1.0, 1.0), y.clamp(-1.0, 1.0)]) }
    pub fn lean(&self, by: f32) { self.set(|m| m.leans = by.clamp(-1.0, 1.0)) }
    pub fn settle(&self, mood: Mood) {
        self.set(|m| { m.mood = mood; m.weights = one(mood); m.voice = if mood == Mood::Listening { m.hears } else { 0.0 }; m.beat = CLOSE + OPEN });
        self.0.show();
    }
    pub fn tick(&self, time: f64) -> bool {
        let moves = { let mut m = self.0.motion.borrow_mut(); let dt = m.last.map_or(0.0, |l| time - l).clamp(0.0, 0.05); m.last = Some(time); m.step(dt) };
        self.0.show();
        moves
    }
    fn wake(&self, now: Instant) -> Option<Duration> {
        let every = Duration::from_secs_f64(EVERY);
        let mut m = self.0.motion.borrow_mut();
        let dt = m.since.map_or(0.0, |s| now.duration_since(s).as_secs_f64()).min(0.05);
        m.since = Some(now);
        if m.rest.is_some_and(|r| now.duration_since(r) >= every) && m.blinks() { m.beat = 0.0 }
        let moves = m.step(dt);
        let next = if moves { m.rest = None; Some(Duration::ZERO) } else { let from = *m.rest.get_or_insert(now); m.blinks().then(|| every.saturating_sub(now.duration_since(from))) };
        drop(m);
        self.0.show();
        next
    }
}

impl Moves for FaceMotion { fn wake(&self, _: f64) -> Option<Duration> { self.wake(Instant::now()) } }

enum Of { Motion(FaceMotion), Still(f32) }

pub struct Face { point: Option<(f32, f32)>, slot: Slot, of: Of, skin: Skin, shadow: bool, paused: bool }
part!(Face);

impl Face {
    #[track_caller]
    pub fn new(motion: &FaceMotion, skin: &Skin) -> Self { Self { point: None, slot: Slot::new("Face"), of: Of::Motion(motion.clone()), skin: *skin, shadow: false, paused: false } }
    #[track_caller]
    pub fn still(skin: &Skin, small: f32) -> Self { Self { point: None, slot: Slot::new("Face"), of: Of::Still(small), skin: *skin, shadow: false, paused: false } }
    pub fn shadow(mut self) -> Self { self.shadow = true; self }
    pub fn watches(mut self, x: f32, y: f32) -> Self { self.point = Some((x, y)); self }
    pub fn paused(mut self, paused: bool) -> Self { self.paused = paused; self }
    #[doc(hidden)]
    pub fn shader() -> ShaderSpec { effect::FACE.spec() }
}

impl<S> From<Face> for Node<S> {
    fn from(f: Face) -> Self {
        let zoom = if f.shadow { 1.0 } else { 0.53 };
        let shader = ElementShader::new(Face::shader());
        let mut e = el().fill(rune::Color::WHITE);
        let shader = match f.of {
            Of::Motion(m) => {
                if f.point.is_some() { m.set(|m| { m.point = f.point; m.aim() }) }
                if !f.paused { glide::drawn(Rc::new(m.clone())) }
                let sized = m.clone();
                e = e.on_layout_any(move |seat, tx| { sized.set(|m| { m.calm = seat[2].min(seat[3]) <= CALM; m.seat = seat; m.aim() }); tx.wake_after(Duration::ZERO); tx.live_only() });
                shader.live_vec4(&m.0.now).live_vec4(&m.0.eyes).live_vec4(&m.0.first).live_vec4(&m.0.second)
            }
            Of::Still(small) => shader.uniform_vec4([0.6, 0.0, 1.0, 0.0]).uniform_vec4([small, 0.0, 0.0, 0.0]).uniform_vec4([1.0, 0.0, 0.0, 0.0]).uniform_vec4([0.0; 4]),
        };
        let color = |[r, g, b]: [u8; 3], a: f32| [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, a];
        let Skin { top, low, spot, dark, tint } = f.skin;
        let own = if tint.is_some() { 1.0 } else { 0.0 };
        let shader = [color(top, zoom), color(low, 1.0), color(spot, 1.0), color(dark, 1.0), color(tint.unwrap_or([255; 3]), own)].into_iter().fold(shader, ElementShader::uniform_vec4);
        Node::new(f.slot.put(e.shader(shader.pending(ShaderPending::Hidden))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_looks_at_a_point_from_where_it_sits() {
        let mut m = Motion { point: Some((122.0, 22.0)), seat: [0.0, 0.0, 44.0, 44.0], ..Motion::default() };
        m.aim();
        assert!((m.looks[0] - (100.0_f32 / 110.0).tanh()).abs() < 1e-6 && m.looks[1] == 0.0);
        m.point = Some((22.0, 242.0));
        m.aim();
        assert!(m.looks[0] == 0.0 && (m.looks[1] + 1.0_f32.tanh()).abs() < 1e-6, "down is negative");
    }

    #[test]
    fn a_small_face_rests_and_blinks_and_a_voice_moves_a_listening_one() {
        let f = FaceMotion::default();
        f.set(|m| m.calm = true);
        assert!(!f.tick(0.0) && !f.tick(1.0));
        let start = Instant::now();
        assert_eq!(f.wake(start), Some(Duration::from_secs_f64(EVERY)));
        assert_eq!(f.wake(start + Duration::from_secs_f64(EVERY)), Some(Duration::ZERO));
        assert!(f.0.now.get()[2] < 0.5, "the eyes close");
        f.hear(0.8);
        for i in 0..60 { f.tick(10.0 + f64::from(i) / 60.0); }
        assert_eq!(f.0.now.get()[1], 0.0, "it only hears while it listens");
        f.feel(Mood::Listening);
        for i in 0..90 { assert!(f.tick(20.0 + f64::from(i) / 60.0)) }
        assert!((f.0.now.get()[1] - 0.8).abs() < 0.01 && f.0.first.get()[1] > 0.99);
    }
}
