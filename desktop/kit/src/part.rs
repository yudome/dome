use crate::{Alpha, At, blame::{self, Mark}, level::{self, Frame}, Motion, Size, Space};
use rune::{Curve, Easing, Edge, Effect, El, Spring, SpringPair, Transition, Vec2};
use std::marker::PhantomData;

pub(crate) fn el() -> El { rune::el().transition(Transition::none()) }
pub(crate) fn col() -> El { rune::col().transition(Transition::none()) }
pub(crate) fn row() -> El { rune::row().transition(Transition::none()) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enter { Fade, Grow, FromTop, FromBottom, FromLeft, FromRight, Pop(At) }

const SMALL: f32 = 0.55;

#[derive(Clone, Copy)]
enum Span { Fixed(Size), Share(f32), Fill }

#[doc(hidden)]
#[derive(Default)]
pub struct Slot {
    pub(crate) mark: Option<Mark>,
    pub(crate) frame: Option<Frame>,
    key: Option<String>,
    name: Option<String>,
    tip: Option<String>,
    width: Option<Span>,
    height: Option<Span>,
    least: [Option<Size>; 2],
    most: [Option<Size>; 2],
    grow: Option<f32>,
    shrink: bool,
    hidden: bool,
    alpha: Option<Alpha>,
    shift: [Option<(Space, f32)>; 2],
    enter: Option<(Enter, Motion)>,
}

impl Slot {
    #[track_caller]
    pub(crate) fn new(kind: &'static str) -> Self { Self { mark: Mark::new(kind), ..Self::default() } }
    pub(crate) fn least(mut self, width: Size) -> Self { self.least[0] = Some(width); self }
    pub(crate) fn keyed(mut self, key: String) -> Self { self.key = Some(key); self }
    pub(crate) fn place(&self) -> String { self.key.clone().unwrap_or_else(|| self.mark.map_or_else(String::new, Mark::place)) }
    pub(crate) fn put(self, mut e: El) -> El {
        e = level::placed(self.mark, self.key.as_deref(), self.frame, blame::placed(self.mark, self.key.as_deref(), e));
        if let Some(tip) = self.tip { e = crate::tip::watch(e, self.key.as_deref().or(self.name.as_deref()).unwrap_or(&tip), tip.clone()) }
        if let Some(k) = self.key { e = e.key(k) }
        if let Some(n) = self.name { e = e.label(n) }
        e = match self.width { Some(Span::Fixed(s)) => e.w(s.px()), Some(Span::Share(f)) => e.w_frac(f), Some(Span::Fill) => e.w_full(), None => e };
        e = match self.height { Some(Span::Fixed(s)) => e.h(s.px()), Some(Span::Share(f)) => e.h_frac(f), Some(Span::Fill) => e.h_full(), None => e };
        if let Some(s) = self.least[0] { e = e.min_w(s.px()) }
        if let Some(s) = self.least[1] { e = e.min_h(s.px()) }
        if let Some(s) = self.most[0] { e = e.max_w(s.px()) }
        if let Some(s) = self.most[1] { e = e.max_h(s.px()) }
        if let Some(share) = self.grow { e = e.grow(share) }
        if self.grow.is_some() || self.shrink { e = e.shrink() }
        if self.hidden { e = e.hidden(true) }
        if let Some(a) = self.alpha { e = e.opacity(a.px()) }
        if self.shift != [None, None] { e = e.offset(self.shift[0].map_or(0.0, |(s, way)| s.px() * way), self.shift[1].map_or(0.0, |(s, way)| s.px() * way)) }
        let Some((enter, motion)) = self.enter else { return e.transition(Transition::none()) };
        if let Enter::Pop(from) = enter {
            let anchor = Vec2::new(match from { At::Start => 0.0, At::Middle => 0.5, At::End => 1.0 }, 0.5);
            let pop = Transition { insertion: Effect { scale: SMALL, anchor, ..Effect::IDENTITY }, removal: Effect::IDENTITY, ..Transition::none() };
            return e.transition(pop.springs(SpringPair { enter: motion.spring(), exit: Spring::NONE })).transition_motion(motion.plays(), Curve::tween(0.0, Easing::Linear))
        }
        motion.comes(e, match enter {
            Enter::Pop(_) => Transition::none(),
            Enter::Fade => Transition::opacity(),
            Enter::Grow => Transition::scale(0.95).combined(Transition::opacity()),
            Enter::FromTop => Transition::move_edge(Edge::Top),
            Enter::FromBottom => Transition::move_edge(Edge::Bottom),
            Enter::FromLeft => Transition::move_edge(Edge::Leading),
            Enter::FromRight => Transition::move_edge(Edge::Trailing),
        })
    }
}

pub trait Part: Sized {
    #[doc(hidden)]
    fn slot(&mut self) -> &mut Slot;

    fn key(mut self, key: impl Into<String>) -> Self { self.slot().key = Some(key.into()); self }
    fn name(mut self, name: impl Into<String>) -> Self { self.slot().name = Some(name.into()); self }
    fn tip(mut self, text: impl Into<String>) -> Self { self.slot().tip = Some(text.into()); self }
    fn width(mut self, s: Size) -> Self { self.slot().width = Some(Span::Fixed(s)); self }
    fn height(mut self, s: Size) -> Self { self.slot().height = Some(Span::Fixed(s)); self }
    fn square(self, s: Size) -> Self { self.width(s).height(s) }
    fn width_share(mut self, share: f32) -> Self { self.slot().width = Some(Span::Share(share.clamp(0.0, 1.0))); self }
    fn height_share(mut self, share: f32) -> Self { self.slot().height = Some(Span::Share(share.clamp(0.0, 1.0))); self }
    fn fill_width(mut self) -> Self { self.slot().width = Some(Span::Fill); self }
    fn fill_height(mut self) -> Self { self.slot().height = Some(Span::Fill); self }
    fn fill(self) -> Self { self.fill_width().fill_height() }
    fn least_width(mut self, s: Size) -> Self { self.slot().least[0] = Some(s); self }
    fn least_height(mut self, s: Size) -> Self { self.slot().least[1] = Some(s); self }
    fn most_width(mut self, s: Size) -> Self { self.slot().most[0] = Some(s); self }
    fn most_height(mut self, s: Size) -> Self { self.slot().most[1] = Some(s); self }
    fn grow(self) -> Self { self.weight(1.0) }
    fn weight(mut self, share: f32) -> Self { self.slot().grow = Some(share.max(0.0)); self }
    fn shrink(mut self) -> Self { self.slot().shrink = true; self }
    fn hidden(mut self, hidden: bool) -> Self { self.slot().hidden = hidden; self }
    fn alpha(mut self, a: Alpha) -> Self { self.slot().alpha = Some(a); self }
    fn shift_x(mut self, by: Space) -> Self { self.slot().shift[0] = Some((by, 1.0)); self }
    fn shift_y(mut self, by: Space) -> Self { self.slot().shift[1] = Some((by, 1.0)); self }
    fn shift_up(mut self, by: Space) -> Self { self.slot().shift[1] = Some((by, -1.0)); self }
    fn enter(mut self, enter: Enter, motion: Motion) -> Self { self.slot().enter = Some((enter, motion)); self }
}

pub struct Node<S>(pub(crate) El, PhantomData<fn(&mut S)>);

impl<S> Node<S> {
    pub(crate) fn new(e: El) -> Self { Self(e, PhantomData) }
    pub fn empty() -> Self { Self::new(el()) }
}

impl<S> From<Node<S>> for El { fn from(n: Node<S>) -> El { n.0 } }

impl<S, T: Into<Node<S>>> From<Option<T>> for Node<S> {
    fn from(part: Option<T>) -> Self { part.map_or_else(|| Self::new(el().hidden(true)), Into::into) }
}

macro_rules! part {
    ($name:ident) => { impl crate::Part for $name { fn slot(&mut self) -> &mut crate::part::Slot { &mut self.slot } } };
    ($name:ident<S>) => { impl<S: 'static> crate::Part for $name<S> { fn slot(&mut self) -> &mut crate::part::Slot { &mut self.slot } } };
}
pub(crate) use part;
