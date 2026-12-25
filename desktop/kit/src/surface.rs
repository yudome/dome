use crate::{Act, Color, Key, Line, act::{Ask, Change, Held, Spot}, Frame, glide, Motion, Node, Size, Source, Space, Ui, line, motion, shadow, size, space};
use rune::{El, Transition, Tx};
use crate::part::{col, el};
use std::{cell::{Cell, RefCell}, collections::HashMap, sync::Arc, time::Duration};

type Call<S> = fn(&mut S, &str, &mut Act) -> Result<(), String>;

type Draw<S> = fn(&S, &mut Ui<S>) -> Node<S>;

pub(crate) const FRAME: &str = "surface-frame";

pub struct Calls<S> { known: Vec<(&'static str, Ask)>, other: Option<Call<S>> }

impl<S> Clone for Calls<S> { fn clone(&self) -> Self { Self { known: self.known.clone(), other: self.other } } }

impl<S> Calls<S> {
    pub fn run(&self, name: &str, s: &mut S, act: &mut Act) -> Result<(), String> {
        if let Some((_, ask)) = self.known.iter().find(|(n, _)| *n == name) { act.ask(*ask); return Ok(()) }
        self.other.map_or_else(|| Err(format!("nothing here is called {name}")), |f| f(s, name, act))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Screen { pub name: String, pub x: f32, pub y: f32, pub width: f32, pub height: f32, pub scale: f32 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side { Top, Bottom, Left, Right }

impl Side {
    pub(crate) fn upright(self) -> bool { matches!(self, Side::Left | Side::Right) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At { Start, Middle, End }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edges { Plain, Colored }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer { Background, Bottom, Top, Overlay }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screens { All, Focused }

pub trait Surface { fn id(&self) -> &'static str; }

pub struct Bar<S: 'static> { pub(crate) name: &'static str, pub(crate) view: Draw<S>, pub(crate) side: Side, pub(crate) thick: Size, pub(crate) reserve: bool, pub(crate) layer: Layer, pub(crate) side_by: Option<fn(&S) -> Side> }

impl<S> Bar<S> {
    pub const fn new(name: &'static str, view: Draw<S>) -> Self { Self { name, view, side: Side::Top, thick: size::BAR, reserve: true, layer: Layer::Top, side_by: None } }
    pub const fn side(mut self, side: Side) -> Self { self.side = side; self }
    pub const fn side_by(mut self, f: fn(&S) -> Side) -> Self { self.side_by = Some(f); self }
    pub const fn thick(mut self, s: Size) -> Self { self.thick = s; self }
    pub const fn over_windows(mut self) -> Self { self.reserve = false; self }
    pub const fn layer(mut self, l: Layer) -> Self { self.layer = l; self }
}

pub struct Popup<S: 'static> { pub(crate) name: &'static str, pub(crate) layer: &'static str, pub(crate) view: Draw<S>, pub(crate) width: Option<Size>, pub(crate) at: At, pub(crate) gap: Space, pub(crate) edges: Option<(Space, Space)>, pub(crate) motion: Motion, pub(crate) framed: bool, pub(crate) still: bool, pub(crate) quiet: bool, pub(crate) spread: bool, pub(crate) line: Line, pub(crate) beside: &'static str, pub(crate) stands: Option<Stands<S>>, pub(crate) keys: Option<Keys<S>>, pub(crate) shown: Option<Turned<S>>, pub(crate) shift: Option<Turned<S>>, pub(crate) slides: Option<Side> }

pub(crate) type Stands<S> = fn(&S, &Screen, &str) -> Stand;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stand { Item, Bar, End, Screen(Option<At>, At) }
pub(crate) type Keys<S> = fn(&mut S, &Stroke, &mut Act) -> bool;
pub(crate) type Turned<S> = fn(&mut S, bool, &mut Act);

pub(crate) type Moved<S> = fn(&mut S, (f32, f32), &mut Act);

#[derive(Clone, Debug, PartialEq)]
pub struct Stroke { pub key: Key, pub shift: bool, pub ctrl: bool, pub alt: bool, pub logo: bool }

impl Stroke {
    pub(crate) fn of(k: &rune::KeyEvent) -> Self { Self { key: k.key.clone(), shift: k.mods.shift, ctrl: k.mods.ctrl, alt: k.mods.alt, logo: k.mods.logo } }
    pub fn with_ctrl(&self, c: char) -> bool { self.ctrl && match &self.key { Key::Command(k) => *k == c, Key::Text(t) => t.chars().eq([c]), _ => false } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seat { Middle, Down(f32), At(f32, f32) }

pub(crate) mod grip {
    use crate::{act::{Held, Spot}, glide, part::el, theme};
    use rune::{Drag, El, Phase, Tx};
    use std::{cell::Cell, rc::Rc};

    thread_local! { static HELD: Cell<bool> = const { Cell::new(false) }; }

    pub(crate) fn hold(on: bool) -> bool { HELD.replace(on) != on }

    #[derive(Default)]
    pub(crate) struct Grip { pub(crate) at: Cell<Option<(f32, f32)>>, from: Cell<(f32, f32)>, dragging: Cell<bool>, open: Cell<bool> }

    impl Grip {
        pub(crate) fn of(open: bool) -> Rc<Self> {
            let grip = glide::kept("grip", Self::default);
            if open && !grip.open.replace(open) { grip.at.set(None) }
            grip.open.set(open);
            grip
        }
        pub(crate) fn cover<S: 'static>(self: &Rc<Self>, spot: &Spot, now: (f32, f32), size: (f32, f32)) -> Option<El> {
            if !HELD.get() && !self.dragging.get() { return None }
            let (own, spot, room) = (self.clone(), spot.clone(), (spot.screen.width - size.0, spot.screen.height - size.1));
            Some(el().key("grip").hit().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).on_drag(move |h: &mut Held<S>, d: &mut Drag, tx: &mut Tx| {
                if d.phase == Phase::Down { own.from.set(now); own.dragging.set(true) }
                let (x, y) = own.from.get();
                let to = (inside(x + d.dx, room.0), inside(y + d.dy, room.1));
                own.at.set(Some(to));
                if d.phase == Phase::Up {
                    own.dragging.set(false);
                    if let Some(f) = h.hub.as_ref().and_then(|hub| hub.moved(spot.name)) { h.run(tx, |s, act| f(s, to, act)) }
                }
            }))
        }
    }

    pub(crate) fn inside(v: f32, room: f32) -> f32 { let s = theme::scale(); (v.min(room).max(0.0) * s).round() / s }
}

impl<S> Popup<S> {
    pub const fn new(name: &'static str, view: Draw<S>) -> Self { Self { name, layer: name, view, width: None, at: At::Middle, gap: space::SMALL, edges: None, motion: motion::QUICK, framed: true, still: false, quiet: false, spread: false, line: line::FRAME, beside: name, stands: None, keys: None, shown: None, shift: None, slides: None } }
    pub const fn on_shift(mut self, f: fn(&mut S, bool, &mut Act)) -> Self { self.shift = Some(f); self }
    pub const fn slides(mut self, from: Side) -> Self { self.slides = Some(from); self }
    pub const fn quiet(mut self) -> Self { self.quiet = true; self }
    pub const fn layer(mut self, name: &'static str) -> Self { self.layer = name; self }
    pub const fn line(mut self, l: Line) -> Self { self.line = l; self }
    pub const fn spreads(mut self) -> Self { self.spread = true; self }
    pub const fn beside(mut self, other: &Self) -> Self { self.beside = other.beside; self }
    pub const fn stands(mut self, f: Stands<S>) -> Self { self.stands = Some(f); self }
    pub const fn on_key(mut self, f: fn(&mut S, &Stroke, &mut Act) -> bool) -> Self { self.keys = Some(f); self }
    pub const fn on_show(mut self, f: fn(&mut S, bool, &mut Act)) -> Self { self.shown = Some(f); self }
    pub const fn edges(mut self, start: Space, end: Space) -> Self { self.edges = Some((start, end)); self }
    pub const fn still(mut self) -> Self { self.still = true; self }
    pub const fn width(mut self, s: Size) -> Self { self.width = Some(s); self }
    pub const fn at(mut self, at: At) -> Self { self.at = at; self }
    pub const fn gap(mut self, s: Space) -> Self { self.gap = s; self }
    pub const fn motion(mut self, m: Motion) -> Self { self.motion = m; self }
    pub const fn bare(mut self) -> Self { self.framed = false; self }
}

pub struct Overlay<S: 'static> { pub(crate) name: &'static str, pub(crate) view: Draw<S>, pub(crate) width: Option<Size>, pub(crate) full: bool, pub(crate) x: At, pub(crate) y: At, pub(crate) gap: Space, pub(crate) motion: Motion, pub(crate) framed: bool, pub(crate) quiet: bool, pub(crate) layer: Layer, pub(crate) screens: Screens, pub(crate) from_start: bool, pub(crate) veil: Option<(Color, Motion)>, pub(crate) keys: Option<Keys<S>>, pub(crate) shown: Option<Turned<S>>, pub(crate) shift: Option<Turned<S>>, pub(crate) lifted: Option<Turned<S>>, pub(crate) seat: Option<fn(&S) -> Seat>, pub(crate) moved: Option<Moved<S>>, pub(crate) space: &'static str, pub(crate) stir: Option<Stirred<S>>, pub(crate) stays: bool, pub(crate) when: Option<fn(&S) -> u64>, pub(crate) holds: Option<fn(&S, &Screen) -> bool>, pub(crate) through: Option<fn(&S) -> bool>, pub(crate) stands: Option<fn(&S) -> Option<String>> }

impl<S> Overlay<S> {
    pub const fn new(name: &'static str, view: Draw<S>) -> Self { Self { name, view, width: None, full: false, x: At::Middle, y: At::Middle, gap: space::SMALL, motion: motion::QUICK, framed: true, quiet: false, layer: Layer::Overlay, screens: Screens::Focused, from_start: false, veil: None, keys: None, shown: None, shift: None, lifted: None, seat: None, moved: None, space: name, stir: None, stays: false, when: None, holds: None, through: None, stands: None } }
    pub const fn width(mut self, s: Size) -> Self { self.width = Some(s); self }
    pub const fn at(mut self, x: At, y: At) -> Self { self.x = x; self.y = y; self }
    pub const fn full(mut self) -> Self { self.full = true; self.framed = false; self }
    pub const fn seat(mut self, f: fn(&S) -> Seat) -> Self { self.full = true; self.seat = Some(f); self }
    pub const fn on_move(mut self, f: fn(&mut S, (f32, f32), &mut Act)) -> Self { self.moved = Some(f); self }
    pub const fn on_super(mut self, f: fn(&mut S, bool, &mut Act)) -> Self { self.lifted = Some(f); self }
    pub const fn known_as(mut self, space: &'static str) -> Self { self.space = space; self }
    pub const fn draws_when(mut self, f: fn(&S) -> u64) -> Self { self.when = Some(f); self }
    pub const fn holds(mut self, f: fn(&S, &Screen) -> bool) -> Self { self.quiet = true; self.holds = Some(f); self }
    pub const fn through(mut self, f: fn(&S) -> bool) -> Self { self.through = Some(f); self }
    pub const fn on_screen(mut self, f: fn(&S) -> Option<String>) -> Self { self.stands = Some(f); self }
    pub const fn veil(mut self, c: Color, m: Motion) -> Self { self.full = true; self.veil = Some((c, m)); self }
    pub const fn on_key(mut self, f: fn(&mut S, &Stroke, &mut Act) -> bool) -> Self { self.keys = Some(f); self }
    pub const fn on_show(mut self, f: fn(&mut S, bool, &mut Act)) -> Self { self.shown = Some(f); self }
    pub const fn on_shift(mut self, f: fn(&mut S, bool, &mut Act)) -> Self { self.shift = Some(f); self }
    pub const fn gap(mut self, s: Space) -> Self { self.gap = s; self }
    pub const fn motion(mut self, m: Motion) -> Self { self.motion = m; self }
    pub const fn bare(mut self) -> Self { self.framed = false; self }
    pub const fn quiet(mut self) -> Self { self.quiet = true; self }
    pub const fn layer(mut self, l: Layer) -> Self { self.layer = l; self }
    pub const fn on_every_screen(mut self) -> Self { self.screens = Screens::All; self }
    pub(crate) fn body(&self) -> Body {
        if self.seat.is_some() { return Body::Seated { motion: self.motion, framed: self.framed } }
        if self.full { return Body::Full { motion: self.motion, framed: self.framed, veil: self.veil, stirs: self.stir.is_some() } }
        Body::Float { width: self.width, framed: self.framed, line: line::FRAME, motion: self.motion, from: match self.y { At::Start => Some(Side::Top), At::End => Some(Side::Bottom), At::Middle => None }, under: None, room: None }
    }
    pub const fn from_start(mut self) -> Self { self.from_start = true; self }
    pub const fn on_stir(mut self, f: fn(&mut S, &mut Act)) -> Self { self.stir = Some(f); self }
    pub const fn stays(mut self) -> Self { self.stays = true; self }
}

pub(crate) type Stirred<S> = fn(&mut S, &mut Act);

pub struct Lock<S: 'static> { pub(crate) name: &'static str, pub(crate) view: Draw<S>, pub(crate) keys: Option<Keys<S>>, pub(crate) stir: Option<Stirred<S>> }

impl<S> Lock<S> {
    pub const fn new(name: &'static str, view: Draw<S>) -> Self { Self { name, view, keys: None, stir: None } }
    pub const fn on_key(mut self, f: fn(&mut S, &Stroke, &mut Act) -> bool) -> Self { self.keys = Some(f); self }
    pub const fn on_stir(mut self, f: fn(&mut S, &mut Act)) -> Self { self.stir = Some(f); self }
}

impl<S> Surface for Popup<S> { fn id(&self) -> &'static str { self.name } }
impl<S> Surface for Overlay<S> { fn id(&self) -> &'static str { self.name } }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockNews { Locked, Unlocked, Refused(String), Lost }

pub struct Remote<S>(pub(crate) Arc<dyn Fn(Change<S>) + Send + Sync>);

impl<S> Clone for Remote<S> { fn clone(&self) -> Self { Self(self.0.clone()) } }

impl<S> Remote<S> {
    pub fn after(&self, wait: Duration, f: impl FnOnce(&mut S, &mut Act) + Send + 'static) where S: 'static {
        let to = self.clone();
        std::thread::spawn(move || { std::thread::sleep(wait); to.change(f) });
    }
    pub fn change(&self, f: impl FnOnce(&mut S, &mut Act) + Send + 'static) { (self.0)(std::boxed::Box::new(f)) }
}

pub struct Shell<S: 'static> {
    pub(crate) name: &'static str,
    pub(crate) init: std::boxed::Box<dyn FnOnce(Remote<S>) -> S>,
    pub(crate) set: Set<S>,
    pub(crate) theme: Option<&'static Source>,
    pub(crate) edges: Edges,
    pub(crate) call: Option<Call<S>>,
    pub(crate) ready: Option<std::boxed::Box<dyn FnOnce(Remote<S>)>>,
}

pub(crate) struct Set<S: 'static> { pub(crate) bars: Vec<&'static Bar<S>>, pub(crate) popups: Vec<&'static Popup<S>>, pub(crate) overlays: Vec<&'static Overlay<S>>, pub(crate) lock: Option<&'static Lock<S>>, pub(crate) news: Option<fn(&mut S, LockNews, &mut Act)>, pub(crate) sides: RefCell<HashMap<&'static str, Side>> }

impl<S> Shell<S> {
    pub fn new(name: &'static str, init: impl FnOnce(Remote<S>) -> S + 'static) -> Self { Self { name, init: std::boxed::Box::new(init), set: Set { bars: vec![], popups: vec![], overlays: vec![], lock: None, news: None, sides: RefCell::default() }, theme: None, edges: Edges::Plain, call: None, ready: None } }
    pub fn bar(mut self, b: &'static Bar<S>) -> Self { self.set.bars.push(b); self }
    pub fn popup(mut self, p: &'static Popup<S>) -> Self { self.set.popups.push(p); self }
    pub fn overlay(mut self, o: &'static Overlay<S>) -> Self { self.set.overlays.push(o); self }
    pub fn lock(mut self, l: &'static Lock<S>) -> Self { self.set.lock = Some(l); self }
    pub fn theme(mut self, t: &'static Source) -> Self { self.theme = Some(t); self }
    pub fn text_edges(mut self, e: Edges) -> Self { self.edges = e; self }
    pub fn on_call(mut self, f: Call<S>) -> Self { self.call = Some(f); self }
    pub fn when_ready(mut self, f: impl FnOnce(Remote<S>) + 'static) -> Self { self.ready = Some(std::boxed::Box::new(f)); self }
    pub fn name(&self) -> &'static str { self.name }
    pub fn calls(&self) -> Calls<S> { Calls { known: self.set.names().into_iter().filter_map(|n| self.set.known(n).map(|a| (n, a))).collect(), other: self.call } }
    pub fn on_lock(mut self, f: fn(&mut S, LockNews, &mut Act)) -> Self { self.set.news = Some(f); self }
}

impl Stand { pub(crate) fn under(self, side: Side, gap: Space) -> Option<(Side, Space)> { (!matches!(self, Self::Screen(..))).then_some((side, gap)) } }

impl<S> Set<S> {
    pub(crate) fn stand(&self, name: &str, s: &S, screen: &Screen) -> Stand { self.popup(name).and_then(|p| p.stands).map_or(Stand::Item, |f| f(s, screen, name)) }
    pub(crate) fn far(&self, name: &str, s: &S, screen: &Screen, size: Option<(f32, f32)>) -> Option<Away> {
        let p = self.popup(name)?;
        let (wide, tall) = size.unwrap_or_default();
        if let Some(side) = p.slides {
            let (start, end) = p.edges.map_or((p.gap.px(), p.gap.px()), |(a, b)| (a.px(), b.px()));
            let long = match side { Side::Left => wide + start, Side::Right => wide + end, Side::Top | Side::Bottom => tall + p.gap.px() };
            return Some(Away { side, long, fades: false, jumps: false })
        }
        let Stand::Screen(Some(_), y) = self.stand(name, s, screen) else { return None };
        Some(Away { side: if y == At::End { Side::Bottom } else { Side::Top }, long: tall + p.gap.px(), fades: true, jumps: false })
    }
    pub(crate) fn popup(&self, name: &str) -> Option<&'static Popup<S>> { self.popups.iter().find(|p| p.name == name).copied() }
    pub(crate) fn overlay(&self, name: &str) -> Option<&'static Overlay<S>> { self.overlays.iter().find(|o| o.name == name).copied() }
    pub(crate) fn keys(&self, name: &str) -> Option<Keys<S>> { self.popup(name).map(|p| p.keys).or_else(|| self.overlay(name).map(|o| o.keys)).or_else(|| self.locks(name).map(|l| l.keys)).flatten() }
    pub(crate) fn locks(&self, name: &str) -> Option<&'static Lock<S>> { self.lock.filter(|l| l.name == name) }
    pub(crate) fn stays(&self, name: &str) -> bool { self.locks(name).is_some() || self.overlay(name).is_some_and(|o| o.stays) }
    pub(crate) fn stir(&self, name: &str) -> Option<Stirred<S>> { self.locks(name).map(|l| l.stir).or_else(|| self.overlay(name).map(|o| o.stir)).flatten() }
    pub(crate) fn shown(&self, name: &str) -> Option<Turned<S>> { self.popup(name).map(|p| p.shown).or_else(|| self.overlay(name).map(|o| o.shown)).flatten() }
    pub(crate) fn shift(&self, name: &str) -> Option<Turned<S>> { self.popup(name).map(|p| p.shift).or_else(|| self.overlay(name).map(|o| o.shift)).flatten() }
    pub(crate) fn lifted(&self, name: &str) -> Option<Turned<S>> { self.overlay(name)?.lifted }
    pub(crate) fn seat(&self, name: &str, s: &S) -> Seat { self.overlay(name).and_then(|o| o.seat).map_or(Seat::Middle, |f| f(s)) }
    pub(crate) fn holds(&self, name: &str, s: &S, at: &Screen) -> bool { self.overlay(name).and_then(|o| o.holds).is_some_and(|f| f(s, at)) }
    pub(crate) fn through(&self, name: &str, s: &S) -> bool { self.overlay(name).and_then(|o| o.through).is_some_and(|f| f(s)) }
    pub(crate) fn when(&self, name: &str) -> Option<fn(&S) -> u64> { self.overlay(name)?.when }
    pub(crate) fn moved(&self, name: &str) -> Option<Moved<S>> { self.overlay(name)?.moved }
    pub(crate) fn grabs(&self, name: &str) -> bool { !self.popups.iter().any(|p| p.name == name && p.quiet) && !self.overlays.iter().any(|o| o.name == name && o.quiet) }
    pub(crate) fn passes(&self, name: &str) -> bool { self.grabs(name) || self.popup(name).is_some() }
    pub(crate) fn yields(&self, old: &str, new: &str) -> bool { if self.grabs(new) { self.passes(old) } else { self.popup(old).is_some() && self.popup(new).is_some() } }
    pub(crate) fn side(&self, b: &Bar<S>) -> Side { self.sides.borrow().get(b.name).copied().unwrap_or(b.side) }
    pub(crate) fn turn(&self, s: &S) { for b in &self.bars { if let Some(f) = b.side_by { self.sides.borrow_mut().insert(b.name, f(s)); } } }
    pub(crate) fn names(&self) -> Vec<&'static str> { self.popups.iter().map(|p| p.name).chain(self.overlays.iter().map(|o| o.name)).chain(self.lock.map(|l| l.name)).collect() }
    pub(crate) fn known(&self, name: &str) -> Option<Ask> {
        let floats = self.popups.iter().map(|p| p.name).chain(self.overlays.iter().map(|o| o.name)).find(|n| *n == name);
        floats.map(Ask::Toggle).or_else(|| self.lock.filter(|l| l.name == name).map(|_| Ask::Lock))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Body { Plain, Lock, Seated { motion: Motion, framed: bool }, Full { motion: Motion, framed: bool, veil: Option<(Color, Motion)>, stirs: bool }, Float { width: Option<Size>, framed: bool, line: Line, motion: Motion, from: Option<Side>, under: Option<(Side, Space)>, room: Option<(Side, (f32, f32))> } }

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Away { side: Side, long: f32, fades: bool, jumps: bool }

impl Away { pub(crate) fn at_once(self) -> Self { Self { jumps: true, ..self } } }

pub(crate) type Spare = [f32; 4];

pub(crate) fn spare(framed: bool, under: Option<(Side, Space)>) -> Spare {
    let mut all = [bleed(framed); 4];
    if let Some((side, gap)) = under { let i = match side { Side::Left => 0, Side::Top => 1, Side::Right => 2, Side::Bottom => 3 }; all[i] = all[i].min(gap.px()) }
    all
}

fn bleed(framed: bool) -> f32 { if framed { let (y, blur, _) = shadow::POPUP.drop(); (y.abs() + 1.5 * blur).ceil() } else { 0.0 } }

impl Body {
    pub(crate) fn lasts(self) -> f32 {
        match self {
            Body::Float { motion, .. } => motion.spring().duration,
            Body::Seated { motion, .. } => motion.spring().duration,
            Body::Full { motion, veil, .. } => motion.spring().duration.max(veil.map_or(0.0, |(_, m)| m.spring().duration)),
            Body::Plain | Body::Lock => 0.0,
        }
    }
    pub(crate) fn wrap<S: 'static>(self, inside: Node<S>, open: bool, far: Option<Away>, inset: f32, (seat, spot, size): (Seat, &Spot, Option<(f32, f32)>), through: bool) -> Node<S> {
        let seen = if open { 1.0 } else { 0.0 };
        match self {
            Body::Plain => inside,
            Body::Lock => Node::new(watched::<S>(el().w_full().h_full().child(inside.0))),
            Body::Seated { motion, framed } => {
                let grip = grip::Grip::of(open);
                let (screen, size) = (&spot.screen, size.unwrap_or_default());
                let middle = |room: f32, own: f32| grip::inside((room - own) / 2.0, room);
                let seat = grip.at.get().map_or(seat, |(x, y)| Seat::At(x, y));
                let (x, y) = match seat { Seat::Middle => (middle(screen.width, size.0), middle(screen.height, size.1)), Seat::Down(share) => (middle(screen.width, size.0), grip::inside(screen.height * share, screen.height)), Seat::At(x, y) => (grip::inside(x, screen.width - size.0), grip::inside(y, screen.height - size.1)) };
                let back = el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).key("around").hit().on_press(|h: &mut Held<S>, tx: &mut Tx| { h.shut(tx); });
                let inside = if framed { Frame::new(inside).into() } else { inside };
                let odd = |room: f32, own: f32| { let mid = (room - own) / 2.0; 2.0 * (grip::inside(mid, room) - mid) };
                let across = odd(screen.width, size.0);
                let room = el().w_full().h_full().child(back);
                let room = match seat {
                    Seat::At(..) => room.items_start().pl(x).pt(y),
                    Seat::Down(_) => room.items_start().justify_center().pt(y).pl(across.max(0.0)).pr((-across).max(0.0)),
                    Seat::Middle => { let down = odd(screen.height, size.1); room.items_center().justify_center().pt(down.max(0.0)).pb((-down).max(0.0)).pl(across.max(0.0)).pr((-across).max(0.0)) }
                };
                Node::new(room.child(motion::NONE.moves(col().items_stretch().key(FRAME).hit().preserve_focus_on_press(true).on_background_press(|_: &mut Held<S>, _: &mut Tx| {}).opacity(seen).child(inside.0).children(grip.cover::<S>(spot, (x, y), size))).opacity_motion(motion.plays())))
            }
            Body::Full { motion, framed, veil: Some((color, slow)), .. } => {
                let back = el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).key("veil").hit().fill(color.paint()).opacity(seen).on_press(|h: &mut Held<S>, tx: &mut Tx| { h.shut(tx); });
                let inside = if framed { Frame::new(inside).into() } else { inside };
                let odd = 1.0 / crate::theme::scale();
                Node::new(el().w_full().h_full().items_center().justify_center().pr(odd).pb(odd).child(slow.moves(back)).child(motion.moves(col().items_stretch().key(FRAME).hit().on_background_press(|_: &mut Held<S>, _: &mut Tx| {}).opacity(seen).child(inside.0))))
            }
            Body::Full { motion, stirs: true, .. } => Node::new(motion.moves(watched::<S>(el().key(FRAME).hit().w_full().h_full().opacity(seen).child(inside.0)))),
            Body::Full { motion, .. } => Node::new(motion.moves(el().key(FRAME).w_full().h_full().opacity(seen).child(inside.0))),
            Body::Float { width, framed, line, motion, from, under, room: most } => {
                let (from, long) = far.map_or((from, space::MEDIUM.px()), |a| (Some(a.side), a.long));
                let seen = if far.is_some_and(|a| !a.fades) { 1.0 } else { seen };
                let away = if open { 0.0 } else { long };
                let (x, y) = match from { Some(Side::Top) => (0.0, -away), Some(Side::Bottom) => (0.0, away), Some(Side::Left) => (-away, 0.0), Some(Side::Right) => (away, 0.0), None => (0.0, 0.0) };
                let e = col().items_stretch().key(FRAME);
                let e = if through { e } else { e.hit().on_background_press(|_: &mut Held<S>, _: &mut Tx| {}) }.shrink().opacity(seen).offset(x, y);
                let mut e = if far.is_some_and(|a| a.jumps) { motion::NONE } else { motion }.moves(e);
                if let Some(w) = width { e = e.w(w.px()) }
                let inside = if framed { Frame::new(inside).line(line).into() } else { inside };
                let [left, top, right, bottom] = spare(framed, under);
                let (left, top) = if most.is_some_and(|(side, _)| side.upright()) { (left, top + inset) } else { (left + inset, top) };
                let mut room = el().items_start().pl(left).pt(top).pr(right).pb(bottom);
                if let Some((side, (wide, tall))) = most {
                    room = room.min_w(wide).min_h(tall);
                    if side == Side::Bottom { room = room.items_end() }
                    if side == Side::Right { room = room.justify_end() }
                }
                Node::new(room.child(e.child(inside.0)))
            }
        }
    }
}

fn watched<S: 'static>(e: El) -> El {
    let last = glide::kept("stir", || Cell::new(None));
    e.on_pointer_move_local(move |h: &mut Held<S>, at, tx| { let now = Some((at.window_x, at.window_y)); if last.replace(now).is_some_and(|l| Some(l) != now) { h.stirred(tx) } })
        .on_background_press(|h: &mut Held<S>, tx: &mut Tx| { h.stirred(tx); h.focus_first(tx) })
}

thread_local! { static FLAPS: RefCell<Vec<([f32; 4], f32, El)>> = const { RefCell::new(vec![]) }; }

pub(crate) fn flap(n: usize) -> String { format!("flap-{n}") }

impl<S: 'static> Ui<'_, S> {
    pub fn flap(&mut self, beside: &str, gap: Space, inside: impl Into<Node<S>>) {
        if let Some(at) = self.0.layout(beside) { FLAPS.with(|f| f.borrow_mut().push((at, gap.px(), inside.into().0))) }
    }
}

pub(crate) fn flaps<S: 'static>(line: Line, motion: Motion, open: bool) -> Vec<El> {
    FLAPS.with(RefCell::take).into_iter().enumerate().map(|(n, ([x, y, w, h], gap, inside))| {
        let (edge, inside) = (line.px(), Node::<S>::from(Frame::new(Node::new(inside)).line(line)).0);
        let e = el().key(flap(n)).hit().on_background_press(|_: &mut Held<S>, _: &mut Tx| {}).opacity(if open { 1.0 } else { 0.0 }).anchored_rect([x, y - edge, w + edge, h], rune::Side::Right, rune::Align::Start, gap).child(inside);
        motion.comes(motion.moves(e), Transition::opacity())
    }).collect()
}

pub(crate) fn along(at: At, (start, long): (f32, f32), own: f32, room: f32, (first, last): (f32, f32)) -> f32 {
    let wish = match at { At::Start => start, At::Middle => start + (long - own) / 2.0, At::End => start + long - own };
    wish.min(room - own - last).max(first).round()
}

#[cfg(test)]
mod tests {
    use super::{At, along};

    #[test]
    fn a_popup_sits_by_its_item_and_stays_on_screen() {
        assert_eq!(along(At::Middle, (500.0, 40.0), 200.0, 1000.0, (8.0, 8.0)), 420.0);
        assert_eq!(along(At::Start, (500.0, 40.0), 200.0, 1000.0, (8.0, 8.0)), 500.0);
        assert_eq!(along(At::End, (500.0, 40.0), 200.0, 1000.0, (8.0, 8.0)), 340.0);
        assert_eq!(along(At::Middle, (4.0, 40.0), 200.0, 1000.0, (8.0, 8.0)), 8.0);
        assert_eq!(along(At::Middle, (960.0, 40.0), 200.0, 1000.0, (8.0, 8.0)), 792.0);
        assert_eq!(along(At::Middle, (960.0, 40.0), 200.0, 1000.0, (8.0, 3.0)), 797.0);
        assert_eq!(along(At::Middle, (0.0, 40.0), 1200.0, 1000.0, (8.0, 8.0)), 8.0);
    }
}
