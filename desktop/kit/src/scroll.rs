use crate::{Motion, Node, Size, Space, act::{Act, Held}, color, glide::{self, Moves, Slide}, motion, part::{Slot, part}, size};
use rune::{Color, Cursor, Drag, El, Live, Phase, ScrollPos, ScrollSpec, Tx};
use crate::part::{col, el, row};
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc, time::Duration};

type Near<S> = Box<dyn Fn(&mut S, &mut Act)>;
type Handler<S> = Box<dyn Fn(&mut S, f32, &mut Act)>;

pub struct Scroll<S> { slot: Slot, inside: Node<S>, across: bool, to_end: bool, fade: Option<Space>, thumb: bool, shows: Option<(Option<usize>, Size)>, scrolled: Option<Handler<S>>, notch: Option<Size>, near: Option<(f32, Near<S>)> }
part!(Scroll<S>);

impl<S> Scroll<S> {
    #[track_caller]
    pub fn down(inside: impl Into<Node<S>>) -> Self { Self { slot: Slot::new("Scroll"), inside: inside.into(), across: false, to_end: false, fade: None, thumb: false, shows: None, scrolled: None, notch: None, near: None } }
    #[track_caller]
    pub fn across(inside: impl Into<Node<S>>) -> Self { Self { across: true, ..Self::down(inside) } }
    pub fn stay_at_end(mut self) -> Self { self.to_end = true; self }
    pub fn fade(mut self, width: Space) -> Self { self.fade = Some(width); self }
    pub fn thumb(mut self) -> Self { self.thumb = true; self }
    pub fn on_scroll(mut self, f: impl Fn(&mut S, f32, &mut Act) + 'static) -> Self { self.scrolled = Some(Box::new(f)); self }
    pub fn by_notch(mut self, tall: Size) -> Self { self.notch = Some(tall); self }
    pub fn near_end(mut self, screens: f32, f: impl Fn(&mut S, &mut Act) + 'static) -> Self { self.near = Some((screens, Box::new(f))); self }
    pub fn shows(mut self, row: Option<usize>, tall: Size) -> Self { self.shows = Some((row, tall)); self }
}

pub struct Drawer<S> { slot: Slot, inside: Node<S>, open: bool, most: Option<Size>, motion: Motion }
part!(Drawer<S>);

impl<S: 'static> Drawer<S> {
    #[track_caller]
    pub fn new(open: bool, inside: impl Into<Node<S>>) -> Self { Self { slot: Slot::new("Drawer"), inside: inside.into(), open, most: None, motion: motion::QUICK } }
    pub fn most(mut self, height: Size) -> Self { self.most = Some(height); self }
    pub fn motion(mut self, m: Motion) -> Self { self.motion = m; self }
    pub fn shown(self) -> Option<Self> {
        let slide = glide::kept(&format!("{} drawer", self.slot.place()), Slide::new);
        glide::drawn(slide.clone());
        let long = slide.long.get();
        let tall = slide.to(if self.open { self.most.map_or(long, |m| m.px().min(long)) } else { 0.0 }, self.motion.plays());
        (self.open || tall > 0.0).then(|| Self { inside: Node::new(drawer::<S>(slide, tall, self.inside.0)), ..self })
    }
}

fn drawer<S: 'static>(slide: Rc<Slide>, tall: f32, inside: El) -> El {
    let own = slide.clone();
    let scroll = col().items_stretch().scroll(ScrollSpec { stick_bottom: false }).h_full().on_scroll_offset_state::<Held<S>>(move |_, pos: ScrollPos, tx| {
        let long = pos.max[1] + pos.viewport[1];
        if own.long.replace(long) == long { tx.live_only() }
    });
    glide::starts(col().items_stretch().h(tall).clip_corners([0.0; 4]).child(scroll.child(inside)))
}

impl<S: 'static> From<Drawer<S>> for Node<S> { fn from(d: Drawer<S>) -> Self { Node::new(d.slot.put(col().items_stretch()).child(d.inside.0)) } }

struct Roll { at: Cell<Option<(f32, f32, f32)>>, stirred: Cell<bool>, until: Cell<Option<f64>>, hot: Cell<bool>, held: Cell<f32>, ink: Live<Color> }

impl Roll {
    fn new() -> Self { Self { at: Cell::new(None), stirred: Cell::new(false), until: Cell::new(None), hot: Cell::new(false), held: Cell::new(0.0), ink: Live::new(color::DIM.paint().alpha(0.0)) } }
    fn light(&self, on: bool) { self.ink.set(color::DIM.paint().alpha(if on { 1.0 } else { 0.0 })); }
    fn bring(&self, row: usize, tall: f32, to: &str, tx: &mut Tx) {
        let Some(at) = self.at.get() else { return };
        let y = seen(row, tall, at);
        if y != at.0 { tx.scroll_to_instant(to, 0.0, y) }
    }
    fn thumb(&self) -> Option<(f32, f32, f32, f32)> {
        let (offset, most, view) = self.at.get().filter(|(_, most, _)| *most > 1.0)?;
        let long = (view * view / (view + most)).max(size::THUMB_LEAST.px()).min(view);
        Some(((offset / most).clamp(0.0, 1.0) * (view - long), long, view, most))
    }
}

impl Moves for Roll {
    fn wake(&self, clock: f64) -> Option<Duration> {
        if self.stirred.take() { self.until.set(Some(clock + f64::from(motion::THUMB_REST.spring().duration))) }
        let left = self.until.get()? - clock;
        if left > 0.0 { return Some(Duration::from_secs_f64(left)) }
        self.until.set(None);
        if !self.hot.get() { self.light(false) }
        None
    }
}

fn seen(row: usize, tall: f32, (offset, _, view): (f32, f32, f32)) -> f32 {
    let top = row as f32 * tall;
    if top < offset { top } else if top + tall > offset + view { top + tall - view } else { offset }
}

fn thumb<S: 'static>(roll: &Rc<Roll>, scroller: String) -> Option<rune::El> {
    let (top, long, view, most) = roll.thumb()?;
    let wide = if roll.hot.get() { size::THUMB_HOT } else { size::THUMB }.px();
    let (over, drag) = (roll.clone(), roll.clone());
    let bar = el().key("thumb").pin(None, Some(top), Some(0.0), None).w(wide).h(long).live_fill(roll.ink.smooth_with(motion::THUMB.plays()));
    Some(row().key("thumb-room").pin(None, Some(0.0), Some(0.0), Some(0.0)).w(size::THUMB_HOT.px()).cursor(Cursor::Default).child(bar)
        .on_hover_change(move |_: &mut Held<S>, on, _: &mut Tx| { over.hot.set(on); if on { over.light(true) } else { over.stirred.set(true) } })
        .on_drag(move |_: &mut Held<S>, d: &mut Drag, tx: &mut Tx| {
            if d.phase == Phase::Down { drag.held.set(if (top..=top + long).contains(&d.y) { d.y - top } else { long / 2.0 }) }
            tx.scroll_to_instant(scroller.as_str(), 0.0, ((d.y - drag.held.get()) / (view - long).max(1.0)).clamp(0.0, 1.0) * most);
        }))
}

thread_local! { static VIEWS: RefCell<HashMap<String, f32>> = RefCell::default(); }

pub(crate) fn page(name: &str, down: bool, keep: Size) -> Option<f32> {
    let view = VIEWS.with(|v| v.borrow().get(name).copied())?;
    Some((view - keep.px()).max(1.0) * if down { 1.0 } else { -1.0 })
}

pub(crate) fn by(name: &str, y: f32, tx: &mut Tx) { tx.scroll_by_f64(format!("{name} scroller"), None, Some(f64::from(y))) }

impl<S: 'static> From<Scroll<S>> for Node<S> {
    fn from(s: Scroll<S>) -> Self {
        let mut e = if s.across { row().items_stretch().scroll_x().scroll_x_wheel(true) } else { col().items_stretch().scroll(ScrollSpec { stick_bottom: s.to_end }) };
        if let Some(f) = s.fade { e = e.scroll_edge_fade(f.px()) }
        if !s.thumb && s.shows.is_none() && s.scrolled.is_none() && s.notch.is_none() && s.near.is_none() { return Node::new(s.slot.put(e.shrink()).child(s.inside.0)) }
        let place = s.slot.place();
        let (key, roll) = (format!("{place} scroller"), glide::kept(&format!("{place} roll"), Roll::new));
        glide::drawn(roll.clone());
        let (own, to, shows) = (roll.clone(), key.clone(), s.shows.and_then(|(row, tall)| Some((row?, tall.px()))));
        let bring = shows.map(|(row, tall)| { let (own, to) = (roll.clone(), key.clone()); el().key(format!("shows {row}")).pin(Some(0.0), Some(0.0), None, None).on_mount(move |_: &mut Held<S>, tx: &mut Tx| own.bring(row, tall, &to, tx)) });
        let own_name = place.clone();
        if let Some(tall) = s.notch { let (name, by_px) = (place.clone(), tall.px()); e = e.on_wheel(move |_: &mut Held<S>, w, tx: &mut Tx| { let n = crate::slider::rolled(&name, &w); if n != 0.0 { by(&name, n * by_px, tx) } true }) }
        let e = e.shrink().key(key.clone()).on_scroll_offset_state::<Held<S>>(move |h, pos: ScrollPos, tx| {
            let now = (pos.offset[1], pos.max[1], pos.viewport[1]);
            let before = own.at.replace(Some(now));
            if before.is_some_and(|b| b.0 != now.0) { own.stirred.set(true); own.light(true); tx.wake_after(Duration::ZERO) }
            if before.map_or(0.0, |b| b.0) != now.0 && let Some(f) = &s.scrolled { h.run(tx, |s, act| f(s, now.0, act)) }
            VIEWS.with(|v| v.borrow_mut().insert(own_name.clone(), now.2));
            if before != Some(now) && let Some((screens, f)) = &s.near && now.0 + now.2 * screens >= now.1 + now.2 { h.run(tx, |s, act| f(s, act)) }
            if before.is_none() && let Some((row, tall)) = shows { own.bring(row, tall, &to, tx) }
            if before == Some(now) { tx.live_only() }
        });
        let over = if s.thumb { thumb::<S>(&roll, key) } else { None };
        Node::new(s.slot.put(col().items_stretch().shrink()).child(e.child(s.inside.0)).children(over).children(bring))
    }
}

#[cfg(test)]
mod tests {
    use super::seen;

    #[test]
    fn a_row_is_brought_into_sight_by_the_shortest_way() {
        assert_eq!((seen(0, 48.0, (0.0, 96.0, 240.0)), seen(4, 48.0, (0.0, 96.0, 240.0))), (0.0, 0.0));
        assert_eq!((seen(5, 48.0, (0.0, 96.0, 240.0)), seen(1, 48.0, (96.0, 96.0, 240.0))), (48.0, 48.0));
    }
}
