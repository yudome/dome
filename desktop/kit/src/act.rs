use crate::{Node, Screen, Seat, Size, Style, Surface, glide, space, scroll, surface::{Away, Body, FRAME, Keys, Set, Stroke, Stirred, Moved, Turned, flaps, grip}, tip::{self, Tip}};
use rune::{Cx, El, KeyEvent, Mods, Tx};
use std::{cell::{RefCell, UnsafeCell}, rc::Rc};

pub use rune::Key;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask { Redraw, Open(&'static str), Close(&'static str), Toggle(&'static str), CloseAll, ClosePopups, Lock, Unlock, Quit }

pub struct Act<'a> { tx: &'a mut Tx, asks: Vec<Ask> }

impl Act<'_> {
    pub fn focus(&mut self, key: &str) { self.tx.focus(key, false) }
    pub fn blur(&mut self) { self.tx.blur() }
    pub fn page(&mut self, scroll: &str, down: bool, keep: Size) { if let Some(by) = scroll::page(scroll, down, keep) { scroll::by(scroll, by, self.tx) } }
    pub fn give(&mut self, file: &std::path::Path) { self.tx.handoff_drag_out(rune::DragItem::new().file(file)) }
    pub fn copy(&mut self, text: &str) { self.tx.copy(text) }
    pub fn open(&mut self, s: &impl Surface) { self.asks.push(Ask::Open(s.id())) }
    pub fn close(&mut self, s: &impl Surface) { self.asks.push(Ask::Close(s.id())) }
    pub fn toggle(&mut self, s: &impl Surface) { self.asks.push(Ask::Toggle(s.id())) }
    pub fn close_popups(&mut self) { self.asks.push(Ask::ClosePopups) }
    pub fn close_all(&mut self) { self.asks.push(Ask::CloseAll) }
    pub fn lock(&mut self) { self.asks.push(Ask::Lock) }
    pub fn unlock(&mut self) { self.asks.push(Ask::Unlock) }
    pub fn dress(&mut self, theme: &str) -> Result<(), String> { if crate::theme::dress(theme)? { self.asks.push(Ask::Redraw) } Ok(()) }
    pub fn quit(&mut self) { self.asks.push(Ask::Quit) }
    pub(crate) fn ask(&mut self, ask: Ask) { self.asks.push(ask) }
}

#[derive(Default)]
pub(crate) struct Typing { first: Option<String>, was: Vec<(String, u64, bool)>, now: Vec<(String, u64, bool)> }

thread_local! { static TYPING: RefCell<Typing> = RefCell::default(); }

pub(crate) fn first(key: &str) { TYPING.with(|t| t.borrow_mut().first = Some(key.into())) }

pub(crate) fn swapped(name: &str, id: u64, holds: bool, wants: bool) -> bool {
    TYPING.with(|t| {
        let mut t = t.borrow_mut();
        let swapped = t.was.iter().any(|(n, i, before)| n == name && (*i != id || *before && !holds)) || wants && t.was.iter().all(|(n, ..)| n != name);
        if holds || wants || swapped { t.now.push((name.into(), id, swapped)) }
        swapped
    })
}

pub(crate) struct Shared<S>(Rc<UnsafeCell<S>>);

impl<S> Clone for Shared<S> { fn clone(&self) -> Self { Self(self.0.clone()) } }

#[allow(unsafe_code)]
impl<S> Shared<S> {
    pub(crate) fn new(state: S) -> Self { Self(Rc::new(UnsafeCell::new(state))) }
    pub(crate) fn get(&self) -> &S { unsafe { &*self.0.get() } }
    pub(crate) fn get_mut(&mut self) -> &mut S { unsafe { &mut *self.0.get() } }
    pub(crate) fn act<R>(&mut self, tx: &mut Tx, f: impl FnOnce(&mut S, &mut Act) -> R) -> (R, Vec<Ask>) {
        let mut act = Act { tx, asks: vec![] };
        let out = f(self.get_mut(), &mut act);
        (out, act.asks)
    }
}

pub(crate) type Change<S> = std::boxed::Box<dyn FnOnce(&mut S, &mut Act) + Send>;

pub(crate) trait Hub<S: 'static> {
    fn after(&self, from: &Spot, asks: Vec<Ask>, state: &Shared<S>, tx: &mut Tx) -> bool;
    fn gone(&self, spot: &Spot);
    fn is_open(&self, name: &str) -> bool;
    fn set(&self) -> &Set<S>;
    fn front(&self, _: &S) -> Option<&'static str> { None }
    fn known(&self, _: &str) -> Option<Ask> { None }
    fn names(&self) -> Vec<&'static str> { self.set().names() }
    fn mounted(&self, _: &str) {}
    fn stir(&self, name: &str) -> Option<Stirred<S>> { self.set().stir(name) }
    fn sweep(&self, _: f64) -> bool { false }
    fn stays(&self, name: &str) -> bool { self.set().stays(name) }
    fn keys(&self, name: &str) -> Option<Keys<S>> { self.set().keys(name) }
    fn shift(&self, name: &str) -> Option<Turned<S>> { self.set().shift(name) }
    fn lifted(&self, name: &str) -> Option<Turned<S>> { self.set().lifted(name) }
    fn far(&self, _: &Spot, _: &S, _: Option<(f32, f32)>) -> Option<Away> { None }
    fn through(&self, name: &str, s: &S) -> bool { self.set().through(name, s) }
    fn seat(&self, name: &str, s: &S) -> Seat { self.set().seat(name, s) }
    fn moved(&self, name: &str) -> Option<Moved<S>> { self.set().moved(name) }
    fn inset(&self, _: &Spot, _: (f32, f32)) -> f32 { 0.0 }
    fn corner(&self, _: &Spot) -> Option<(f32, f32)> { None }
    fn tip(&self, _: &Spot, _: Option<(&Tip, Option<[f32; 4]>)>) -> bool { false }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Spot { pub(crate) name: &'static str, pub(crate) screen: Screen }

pub(crate) type View<S> = Rc<dyn Fn(&S, &mut Ui<S>) -> Node<S>>;

pub(crate) struct Held<S: 'static> {
    pub(crate) state: Shared<S>,
    pub(crate) view: View<S>,
    pub(crate) spot: Spot,
    pub(crate) hub: Option<Rc<dyn Hub<S>>>,
    pub(crate) body: Body,
    pub(crate) open: bool,
    pub(crate) gone_at: Option<f64>,
    pub(crate) measured: bool,
    pub(crate) typing: RefCell<Typing>,
    pub(crate) tip: Option<Tip>,
}

impl<S> Held<S> {
    pub(crate) fn new(state: Shared<S>, view: View<S>, spot: Spot, hub: Option<Rc<dyn Hub<S>>>, body: Body, open: bool) -> Self { Self { state, view, spot, hub, body, open, gone_at: None, measured: false, typing: RefCell::default(), tip: None } }
    fn target(&self) -> Option<&'static str> { let hub = self.hub.as_ref()?; if self.body == Body::Plain { hub.front(self.state.get()) } else { Some(self.spot.name) } }
    pub(crate) fn draw(held: &Self, cx: &mut Cx<Self>) -> El {
        crate::theme::set_scale(cx.env().scale);
        TYPING.with(|t| *t.borrow_mut() = Typing { was: std::mem::take(&mut held.typing.borrow_mut().now), ..Default::default() });
        tip::drawing(&held.spot, false);
        glide::begin(&held.spot);
        crate::blame::begin();
        let inside = (held.view)(held.state.get(), &mut Ui(cx, held));
        crate::blame::end();
        *held.typing.borrow_mut() = TYPING.with(|t| t.take());
        let size = cx.layout(FRAME).map(|r| (r[2], r[3]));
        let far = held.hub.as_ref().and_then(|h| h.far(&held.spot, held.state.get(), size)).map(|a| if held.open || held.gone_at.is_some() { a } else { a.at_once() });
        let inset = held.hub.as_ref().map_or(0.0, |h| h.inset(&held.spot, size.unwrap_or_default()));
        let seat = held.hub.as_ref().map_or(Seat::Middle, |h| h.seat(held.spot.name, held.state.get()));
        let through = held.hub.as_ref().is_some_and(|h| h.through(held.spot.name, held.state.get()));
        let mut root = held.body.wrap(inside, held.open, far, inset, (seat, &held.spot, size), through).0;
        glide::end(&held.spot);
        if let Body::Float { line, motion, .. } = held.body { root = root.children(flaps::<S>(line, motion, held.open)) }
        let place = held.tip.as_ref().map(|t| (t, cx.layout(&t.key)));
        if held.hub.as_ref().is_some_and(|h| h.tip(&held.spot, place)) { return root }
        match &held.tip {
            Some(t) => root.child(rune::el().key("tip").anchored(t.key.clone(), if t.beside { rune::Side::Right } else { rune::Side::Bottom }, rune::Align::Center, space::TINY.px()).child(tip::bubble::<S>(&t.text).0)),
            None => root,
        }
    }
    pub(crate) fn focus_first(&self, tx: &mut Tx) { if let Some(key) = &self.typing.borrow().first { tx.focus_when_shown(key.as_str(), false) } }
    pub(crate) fn shut(&mut self, tx: &mut Tx) -> bool {
        let Some(name) = self.hub.as_ref().and_then(|h| match self.body { Body::Plain => h.front(self.state.get()), Body::Lock => None, _ => Some(self.spot.name) }) else { return false };
        self.run(tx, |_, act| act.ask(Ask::Close(name)));
        true
    }
    pub(crate) fn held(&mut self, m: Mods, tx: &mut Tx) {
        let name = self.target();
        if let Some(f) = name.and_then(|n| self.hub.as_ref()?.shift(n)) { self.run(tx, |s, act| f(s, m.shift, act)) }
        if grip::hold(m.logo) {
            let f = name.and_then(|n| self.hub.as_ref()?.lifted(n));
            self.run(tx, |s, act| if let Some(f) = f { f(s, m.logo, act) });
        }
    }
    pub(crate) fn stirred(&mut self, tx: &mut Tx) { if let Some(f) = self.target().and_then(|n| self.hub.as_ref()?.stir(n)) { self.run(tx, f) } }
    pub(crate) fn typed(&mut self, k: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(hub) = &self.hub else { return false };
        let name = self.target();
        if k.key == Key::Escape && !name.is_some_and(|n| hub.stays(n)) { return self.shut(tx) }
        let Some(f) = name.and_then(|n| hub.keys(n)) else { return false };
        self.run(tx, |s, act| f(s, &Stroke::of(k), act))
    }
    pub(crate) fn sweep(&mut self, clock: f64, tx: &mut Tx) -> bool { glide::wake(&self.spot, clock, tx) | tip::news(&self.spot, &mut self.tip) | self.hub.as_ref().is_some_and(|h| h.sweep(clock)) }
    pub(crate) fn run<R>(&mut self, tx: &mut Tx, f: impl FnOnce(&mut S, &mut Act) -> R) -> R {
        let (out, asks) = self.state.act(tx, f);
        glide::nudge(&self.spot, tx);
        if !asks.is_empty() { self.tip = None }
        if self.hub.as_ref().is_some_and(|hub| hub.after(&self.spot, asks, &self.state, tx)) { self.focus_first(tx) }
        out
    }
}

pub(crate) fn typed<S: 'static>(h: &mut Held<S>, k: &KeyEvent, tx: &mut Tx) -> bool { h.typed(k, tx) }

pub struct Ui<'a, S: 'static>(pub(crate) &'a mut Cx<Held<S>>, pub(crate) &'a Held<S>);

impl<S> Ui<'_, S> {
    pub fn scale(&self) -> f32 { self.0.env().scale }
    pub fn screen(&self) -> &Screen { &self.1.spot.screen }
    pub fn corner(&self) -> (f32, f32) {
        let (at, (x, y)) = (self.screen(), self.1.hub.as_ref().and_then(|h| h.corner(&self.1.spot)).unwrap_or_default());
        (at.x + x, at.y + y)
    }
    pub fn here(&self) -> bool { self.1.open }
    pub fn room(&self, text: &str, style: Style, most: f32) -> (f32, usize) { crate::words::room(text, style, most) }
    pub fn lines(&self, text: &str, style: Style, width: Size) -> usize { crate::words::room(text, style, width.px()).1 }
    pub fn is_open(&self, s: &impl Surface) -> bool { self.1.hub.as_ref().is_some_and(|h| h.is_open(s.id())) }
}

