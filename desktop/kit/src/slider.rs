use crate::{Act, Color, Effect, Motion, Node, Shader, Part, act::Held, color, effect, line, motion, part::{Slot, part}, radius, size};
use rune::{Cursor, Drag, Phase, Shape, Tx, canvas_with};
use crate::part::{el, row};
use std::{cell::RefCell, rc::Rc};

struct Face<S> { inside: Node<S>, hover: Option<Hover<S>> }

type Pick = std::boxed::Box<dyn Fn(f32, bool) -> f32>;
type Hover<S> = std::boxed::Box<dyn Fn(&mut S, bool, &mut Act)>;
type Handler<S> = Rc<dyn Fn(&mut S, f32, &mut Act)>;

const NOTCH: f32 = 40.0;

thread_local! { static ROLLED: RefCell<(String, f32)> = const { RefCell::new((String::new(), 0.0)) }; }

pub struct Slider<S> { slot: Slot, name: String, value: f32, range: Range, color: Color, off: bool, change: Option<Handler<S>>, done: Option<Handler<S>>, face: Option<Face<S>>, pick: Option<Pick>, pointer: bool, still: bool }
part!(Slider<S>);

#[derive(Clone, Copy)]
struct Range { low: f32, high: f32, step: f32 }

impl Range {
    fn share(self, v: f32) -> f32 { if self.high > self.low { ((v - self.low) / (self.high - self.low)).clamp(0.0, 1.0) } else { 0.0 } }
    fn snap(self, v: f32) -> f32 {
        let v = if self.step > 0.0 { self.low + ((v - self.low) / self.step).round() * self.step } else { v };
        v.min(self.high).max(self.low)
    }
    fn stride(self) -> f32 { if self.step > 0.0 { self.step } else { (self.high - self.low) / 20.0 } }
    fn at(self, x: f32, wide: f32, knob: f32) -> f32 { self.snap(self.low + ((x - knob / 2.0) / (wide - knob).max(1.0)).clamp(0.0, 1.0) * (self.high - self.low)) }
}

impl<S: 'static> Slider<S> {
    #[track_caller]
    pub fn new(name: impl Into<String>, value: f32) -> Self {
        Self { slot: Slot::new("Slider"), name: name.into(), value, range: Range { low: 0.0, high: 1.0, step: 0.0 }, color: color::ACCENT, off: false, change: None, done: None, face: None, pick: None, pointer: false, still: false }
    }
    pub fn range(mut self, low: f32, high: f32) -> Self { self.range = Range { low, high, ..self.range }; self }
    pub fn step(mut self, by: f32) -> Self { self.range.step = by; self }
    pub fn color(mut self, c: Color) -> Self { self.color = c; self }
    pub fn face(mut self, inside: impl Into<Node<S>>) -> Self { self.face = Some(Face { inside: inside.into(), hover: None }); self }
    pub fn pick(mut self, f: impl Fn(f32, bool) -> f32 + 'static) -> Self { self.pick = Some(std::boxed::Box::new(f)); self }
    pub fn no_wheel(mut self, on: bool) -> Self { self.still = on; self }
    pub fn pointer_only(mut self) -> Self { self.pointer = true; self }
    pub fn on_hover(mut self, f: impl Fn(&mut S, bool, &mut Act) + 'static) -> Self { if let Some(face) = &mut self.face { face.hover = Some(std::boxed::Box::new(f)) } self }
    pub fn off(mut self, off: bool) -> Self { self.off = off; self }
    pub fn on_change(mut self, f: impl Fn(&mut S, f32, &mut Act) + 'static) -> Self { self.change = Some(Rc::new(f)); self }
    pub fn on_done(mut self, f: impl Fn(&mut S, f32, &mut Act) + 'static) -> Self { self.done = Some(Rc::new(f)); self }
}

pub(crate) fn rolled(name: &str, w: &rune::WheelEvent) -> f32 {
    if w.notch { return -w.dy.signum() }
    ROLLED.with(|r| {
        let mut r = r.borrow_mut();
        if r.0 != name { *r = (name.into(), 0.0) }
        r.1 -= w.dy;
        let whole = (r.1 / NOTCH).trunc();
        r.1 -= whole * NOTCH;
        whole
    })
}

impl<S: 'static> From<Slider<S>> for Node<S> {
    fn from(s: Slider<S>) -> Self {
        let (range, value, knob, thick) = (s.range, s.range.snap(s.value), size::KNOB.px(), size::TRACK.px());
        let (rail, fill, ink) = (color::PRESSED.paint(), s.color.paint(), color::TEXT.paint());
        let share = range.share(value);
        let draw = canvas_with(move |[w, h], _| {
            let (top, x) = ((h - thick) / 2.0, (w - knob).max(0.0) * share);
            Shape::new().rounded_rect([0.0, top, w, thick], thick / 2.0, rail).rounded_rect([0.0, top, x + knob / 2.0, thick], thick / 2.0, fill).rounded_rect([x, (h - knob) / 2.0, knob, knob], knob / 2.0, ink)
        });
        let (knob, own) = if s.face.is_some() { (0.0, true) } else { (knob, false) };
        let (inside, hover) = match s.face { Some(f) => (f.inside.0, f.hover), None => (draw.grow(1.0), None) };
        let e = row().items_stretch();
        let e = if own { e } else { e.h(size::CONTROL.px()) };
        let e = e.role("slider").label(s.name.clone()).range_value(value.into(), range.low.into(), range.high.into()).range_step(range.stride().into()).radius(if own { 0.0 } else { radius::SMALL.px() }).child(inside);
        let e = match hover { Some(f) => e.on_hover_change(move |h: &mut Held<S>, on, tx: &mut Tx| h.run(tx, |s, act| f(s, on, act))), None => e };
        let (pick, pointer, still) = (s.pick, s.pointer, s.still);
        if s.off { return Node::new(s.slot.put(e.disabled(true).opacity(crate::alpha::DISABLED.px()))) }
        let set = move |h: &mut Held<S>, to: f32, end: bool, tx: &mut Tx| h.run(tx, |st, act| {
            if to != value && let Some(f) = &s.change { f(st, to, act) }
            if end && let Some(f) = &s.done { f(st, to, act) }
        });
        let set = Rc::new(set);
        let (drag, step, limit, direct, wheel, name) = (set.clone(), set.clone(), set.clone(), set.clone(), set, s.name);
        let e = e.cursor(Cursor::Pointer)
            .on_drag(move |h: &mut Held<S>, d: &mut Drag, tx: &mut Tx| {
                if d.phase == Phase::Down { d.data = value }
                let to = if d.cancelled() { d.data } else if let Some(f) = &pick { f((d.x / d.w.max(1.0)).clamp(0.0, 1.0), d.press_mods.shift).min(range.high).max(range.low) } else { range.at(d.x, d.w, knob) };
                drag(h, to, d.phase == Phase::Up, tx);
            });
        if pointer { return Node::new(s.slot.put(e)) }
        let e = e.focusable(true).focus_ring(line::THICK.px(), 0.0, color::FOCUS.paint())
            .on_step(move |h: &mut Held<S>, by, tx: &mut Tx| step(h, range.snap(value + by as f32 * range.stride()), true, tx))
            .on_step_limit(move |h: &mut Held<S>, end, tx: &mut Tx| limit(h, if end { range.high } else { range.low }, true, tx))
            .on_set_value(move |h: &mut Held<S>, v, tx: &mut Tx| direct(h, range.snap(v as f32), true, tx))
            .on_wheel(move |h: &mut Held<S>, w, tx: &mut Tx| {
                if still { return false }
                let by = rolled(&name, &w);
                if by != 0.0 { wheel(h, range.snap(value + by * range.stride()), true, tx) }
                true
            });
        Node::new(s.slot.put(e))
    }
}

pub struct Progress { slot: Slot, name: String, share: Option<f32>, color: Color, motion: Motion, busy: Effect }
part!(Progress);

impl Progress {
    #[track_caller]
    pub fn new(name: impl Into<String>, share: f32) -> Self { Self { slot: Slot::new("Progress"), name: name.into(), share: Some(share.clamp(0.0, 1.0)), color: color::ACCENT, motion: motion::SMOOTH, busy: effect::BUSY } }
    #[track_caller]
    pub fn busy(name: impl Into<String>) -> Self { Self { share: None, ..Self::new(name, 0.0) } }
    pub fn color(mut self, c: Color) -> Self { self.color = c; self }
    pub fn motion(mut self, m: Motion) -> Self { self.motion = m; self }
}

impl<S> From<Progress> for Node<S> {
    fn from(p: Progress) -> Self {
        let thick = size::TRACK.px();
        let inside = match p.share {
            Some(share) => el().h_full().w_frac(share).radius(thick / 2.0).fill(p.color.paint()).motion(p.motion.spring()),
            None => { let n: Node<S> = Shader::new(p.busy).color(p.color).moving().fill().into(); n.0 }
        };
        let e = row().items_stretch().h(thick).radius(thick / 2.0).clip_corners([thick / 2.0; 4]).fill(color::PRESSED.paint()).role("progressbar").label(p.name).range_value(p.share.map_or(f64::NAN, f64::from), 0.0, 1.0);
        Node::new(p.slot.put(e.child(inside)))
    }
}

#[cfg(test)]
mod tests {
    use super::Range;

    #[test]
    fn a_slider_snaps_and_stays_in_its_range() {
        let r = Range { low: 0.0, high: 100.0, step: 5.0 };
        assert_eq!((r.snap(12.4), r.snap(13.0), r.snap(-9.0), r.snap(400.0)), (10.0, 15.0, 0.0, 100.0));
        assert_eq!((r.at(7.0, 114.0, 14.0), r.at(57.0, 114.0, 14.0), r.at(114.0, 114.0, 14.0)), (0.0, 50.0, 100.0));
        assert_eq!(Range { low: 3.0, high: 3.0, step: 0.0 }.share(3.0), 0.0);
    }
}
