use crate::{Act, Box, Color, Key, Motion, Node, Part, Space, Surface, Text, alpha, color, line, motion, radius, space, text, act::{Ask, Held}, part::{Slot, part}};
use rune::{Cursor, Drag, Phase, PointerButton, Tx};
use crate::part::el;

type Handler<S> = std::boxed::Box<dyn Fn(&mut S, &mut Act)>;
type Hover<S> = std::boxed::Box<dyn Fn(&mut S, bool, &mut Act)>;
type Point<S> = std::boxed::Box<dyn Fn(&mut S, (f32, f32), &mut Act)>;
type Wheel<S> = std::boxed::Box<dyn Fn(&mut S, f32, &mut Act)>;
type Keys<S> = std::boxed::Box<dyn Fn(&mut S, &Key, &mut Act) -> bool>;

pub struct Press<S> {
    slot: Slot,
    bare: bool,
    reach: Option<Space>,
    double: Option<Handler<S>>,
    inside: Box<S>,
    role: &'static str,
    checked: Option<bool>,
    stop: bool,
    off: bool,
    hover: Color,
    held: Color,
    press: Option<Handler<S>>,
    right: Option<Handler<S>>,
    middle: Option<Handler<S>>,
    hovered: Option<Hover<S>>,
    point: Option<Point<S>>,
    wheel: Option<Wheel<S>>,
    notch: Option<Wheel<S>>,
    keys: Option<Keys<S>>,
    drag: Option<Point<S>>,
    opens: Option<&'static str>,
    anchors: Option<&'static str>,
    motion: Motion,
    pointer: bool,
}

pub(crate) fn mark(surface: &str) -> String { format!("opens-{surface}") }
part!(Press<S>);

impl<S: 'static> Press<S> {
    #[track_caller]
    pub fn new(name: impl Into<String>, inside: Box<S>) -> Self {
        Self::item("button", inside).name(name)
    }
    #[track_caller]
    pub(crate) fn item(role: &'static str, inside: Box<S>) -> Self {
        Self { slot: Slot::new("Press"), bare: false, reach: None, double: None, inside, role, checked: None, stop: role == "button", off: false, hover: color::HOVER, held: color::PRESSED, press: None, right: None, middle: None, hovered: None, point: None, wheel: None, notch: None, keys: None, drag: None, opens: None, anchors: None, motion: motion::QUICK, pointer: false }
    }
    #[track_caller]
    pub fn chip(name: impl Into<String>, label: impl Into<String>, on: bool) -> Self {
        Self::new(name, Box::row().center().fill_height().pad_x(space::MEDIUM).radius(radius::SMALL).color(if on { color::RAISED } else { color::CLEAR }).child(Text::new(label).style(text::VALUE)))
    }
    #[track_caller]
    pub fn bare(name: impl Into<String>, inside: Box<S>) -> Self { Self { bare: true, stop: false, ..Self::new(name, inside) } }
    pub fn reach(mut self, s: Space) -> Self { self.reach = Some(s); self }
    pub fn on_double(mut self, f: impl Fn(&mut S, &mut Act) + 'static) -> Self { self.double = Some(std::boxed::Box::new(f)); self }
    pub fn on_press(mut self, f: impl Fn(&mut S, &mut Act) + 'static) -> Self { self.press = Some(std::boxed::Box::new(f)); self }
    pub fn on_right(mut self, f: impl Fn(&mut S, &mut Act) + 'static) -> Self { self.right = Some(std::boxed::Box::new(f)); self }
    pub fn on_middle(mut self, f: impl Fn(&mut S, &mut Act) + 'static) -> Self { self.middle = Some(std::boxed::Box::new(f)); self }
    pub fn on_hover(mut self, f: impl Fn(&mut S, bool, &mut Act) + 'static) -> Self { self.hovered = Some(std::boxed::Box::new(f)); self }
    pub fn on_point(mut self, f: impl Fn(&mut S, (f32, f32), &mut Act) + 'static) -> Self { self.point = Some(std::boxed::Box::new(f)); self }
    pub fn on_wheel(mut self, f: impl Fn(&mut S, f32, &mut Act) + 'static) -> Self { self.wheel = Some(std::boxed::Box::new(f)); self }
    pub fn on_notch(mut self, f: impl Fn(&mut S, f32, &mut Act) + 'static) -> Self { self.notch = Some(std::boxed::Box::new(f)); self }
    pub fn on_key(mut self, f: impl Fn(&mut S, &Key, &mut Act) -> bool + 'static) -> Self { self.keys = Some(std::boxed::Box::new(f)); self }
    pub fn on_drag(mut self, f: impl Fn(&mut S, (f32, f32), &mut Act) + 'static) -> Self { self.drag = Some(std::boxed::Box::new(f)); self }
    pub fn opens(mut self, s: &impl Surface) -> Self { self.opens = Some(s.id()); self }
    pub fn anchors(mut self, s: &impl Surface) -> Self { self.anchors = Some(s.id()); self }
    pub fn pointer_only(mut self) -> Self { self.pointer = true; self }
    pub fn motion(mut self, m: Motion) -> Self { self.motion = m; self }
    pub fn hover_color(mut self, c: Color) -> Self { self.hover = c; self }
    pub fn held_color(mut self, c: Color) -> Self { self.held = c; self }
    pub(crate) fn stop(mut self) -> Self { self.stop = true; self }
    pub(crate) fn selected(mut self, on: bool) -> Self { self.checked = Some(on); self }
    pub fn off(mut self, off: bool) -> Self { self.off = off; self }
    pub fn checked(mut self, on: bool) -> Self { self.role = "switch"; self.checked = Some(on); self }
}

impl<S: 'static> From<Press<S>> for Node<S> {
    fn from(mut p: Press<S>) -> Self {
        let (inner, e) = p.inside.split();
        let mut e = inner.put(e).role(p.role);
        if let Some(on) = p.checked { e = e.checked(on) }
        if p.off { return Node::new(p.slot.put(e.disabled(true).opacity(alpha::DISABLED.px()))) }
        let quick = p.motion.plays();
        let mut around = p.reach.map(|by| std::mem::replace(&mut e, el().pin(Some(-by.px()), Some(-by.px()), Some(-by.px()), Some(-by.px()))));
        if p.stop && !p.pointer { e = e.focusable(true).press_on_return() }
        let wide = around.is_some() && !p.bare;
        if !p.bare { e = e.cursor(Cursor::Pointer) }
        if !p.bare && !wide { e = e.hover_fill(p.hover.paint()).press_fill(p.held.paint()).hover_motion(quick, quick).press_motion(quick, quick)
            .focus_ring(if p.pointer { 0.0 } else { line::THICK.px() }, 0.0, color::FOCUS.paint()) }
        if let Some(name) = p.opens {
            let press = p.press.take();
            p.press = Some(std::boxed::Box::new(move |s, act| { if let Some(f) = &press { f(s, act) } act.ask(Ask::Toggle(name)) }));
        }
        if let Some(name) = p.opens.or(p.anchors) {
            let spot = el().key(mark(name)).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
            match &mut around { Some(whole) => *whole = std::mem::replace(whole, el()).child(spot), None => e = e.child(spot) }
        }
        if let Some(f) = p.press { e = e.on_press(move |s: &mut Held<S>, tx: &mut Tx| s.run(tx, |s, act| f(s, act))) }
        if let Some(f) = p.double { e = e.on_double_press(move |s: &mut Held<S>, tx: &mut Tx| s.run(tx, |s, act| f(s, act))) }
        if let Some(f) = p.right { e = e.on_secondary_press(move |s: &mut Held<S>, _, tx| s.run(tx, |s, act| f(s, act))) }
        if let Some(f) = p.middle { e = e.on_button(move |s: &mut Held<S>, b, tx| { let mine = b == PointerButton::Middle; if mine { s.run(tx, |s, act| f(s, act)) } mine }) }
        if let Some(f) = p.hovered { e = e.on_hover_change(move |s: &mut Held<S>, on, tx| s.run(tx, |s, act| f(s, on, act))) }
        if let Some(f) = p.point { e = e.on_pointer_move_local(move |s: &mut Held<S>, at, tx| s.run(tx, |s, act| f(s, (at.window_x, at.window_y), act))) }
        if let Some(f) = p.notch {
            let place = p.slot.place();
            e = e.on_wheel(move |s: &mut Held<S>, w, tx| { let by = crate::slider::rolled(&place, &w); if by != 0.0 { s.run(tx, |s, act| f(s, by, act)) } true });
        }
        if let Some(f) = p.wheel { e = e.on_wheel(move |s: &mut Held<S>, w, tx| { s.run(tx, |s, act| f(s, w.dy, act)); true }) }
        if let Some(f) = p.drag { e = e.on_drag(move |s: &mut Held<S>, d: &mut Drag, tx: &mut Tx| { if !matches!(d.phase, Phase::Up) { s.run(tx, |s, act| f(s, (d.dx, d.dy), act)) } }) }
        if let Some(f) = p.keys { e = e.on_key(move |s: &mut Held<S>, k, tx| s.run(tx, |s, act| f(s, &k.key, act))) }
        if let Some(whole) = around { e = whole.child(e) }
        if wide {
            let lit = e.fill(rune::Color::TRANSPARENT).group_fill(p.hover.paint()).group_press().press_fill(p.held.paint()).hover_motion(quick, quick).press_motion(quick, quick);
            e = crate::part::row().hover_group().press_group().hover_motion(quick, quick).child(lit);
        }
        Node::new(p.slot.put(e))
    }
}
