use crate::{Act, Node, Press, Box, Part, color, motion, part::{Slot, part}, radius, size, space};
use crate::part::el;

type Handler<S> = std::boxed::Box<dyn Fn(&mut S, bool, &mut Act)>;

pub struct Switch<S> { slot: Slot, name: String, on: bool, off: bool, change: Option<Handler<S>> }
part!(Switch<S>);

impl<S: 'static> Switch<S> {
    #[track_caller]
    pub fn new(name: impl Into<String>, on: bool) -> Self { Self { slot: Slot::new("Switch"), name: name.into(), on, off: false, change: None } }
    pub fn off(mut self, off: bool) -> Self { self.off = off; self }
    pub fn on_change(mut self, f: impl Fn(&mut S, bool, &mut Act) + 'static) -> Self { self.change = Some(std::boxed::Box::new(f)); self }
}

impl<S: 'static> From<Switch<S>> for Node<S> {
    fn from(s: Switch<S>) -> Self {
        let (on, knob, quick) = (s.on, size::KNOB.px(), motion::QUICK.spring());
        let (back, ink) = if on { (color::ACCENT, color::ON_ACCENT) } else { (color::PRESSED, color::TEXT) };
        let dot = el().size(knob, knob).radius(knob / 2.0).fill(ink.paint()).offset(if on { knob } else { 0.0 }, 0.0).motion(quick);
        let inside = Box::row().width(size::KNOB.times(2)).height(size::KNOB).child(Node::new(dot));
        let mut p = Press::new(s.name, Box::row().pad(space::HAIR).radius(radius::ROUND).color(back).motion(motion::QUICK).child(inside)).checked(on).hover_color(back).held_color(back).off(s.off);
        if let Some(f) = s.change { p = p.on_press(move |st, act| f(st, !on, act)) }
        let n: Node<S> = p.into();
        Node::new(s.slot.put(n.0))
    }
}
