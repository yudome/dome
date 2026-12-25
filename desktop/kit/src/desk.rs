use crate::{At, Bar, Edges, glide, Layer, LockNews, Overlay, Popup, Remote, Screen, Screens, Seat, Shell, Side, Stand, act::{self, Act, Ask, Held, Hub, Shared, Spot}, line, motion, press::mark, surface::{Away, Body, FRAME, Keys, Moved, Set, Spare, Stirred, Turned, grip, flap, spare}, place::{self, Rect}, reload, space, theme, tip::{self, Tip}};
use rune::{Align, App, AppHandle, AppSpec, ContentSizing, Display, DisplayEvent, DisplayTarget, ExclusiveZone, KeyEvent, KeyPolicy, OutsideArea, OutsideHoleFrame, OverlayHandle, OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec, ScreenEdge, SessionLockEvent, SessionLockHandle, Tx, WaylandLayer, WaylandSurface, WindowSpec, el};
use std::{any::Any, cell::{Cell, RefCell}, collections::HashMap, rc::Rc, sync::Arc};

pub type Focused = fn() -> Option<String>;

thread_local! { static HERE: RefCell<Option<Rc<dyn Any>>> = const { RefCell::new(None) }; }

fn here<S: 'static>() -> Option<Rc<Desk<S>>> { HERE.with(|h| h.borrow().clone()).and_then(|d| d.downcast().ok()) }

#[derive(Clone, Copy, PartialEq)]
enum Kind { Bar, Popup, Overlay, Lock, Tip }

struct Live<S: 'static> { kind: Kind, spot: Spot, handle: OverlayHandle<Held<S>>, open: bool, size: (f32, f32), spare: Spare, flaps: Vec<[f32; 4]>, drew: Cell<Option<u64>>, holds: Cell<bool> }

struct Desk<S: 'static> {
    app: AppHandle<()>,
    state: RefCell<Shared<S>>,
    set: Set<S>,
    focused: Focused,
    live: RefCell<Vec<Live<S>>>,
    screens: RefCell<Vec<(Screen, DisplayTarget)>>,
    marks: RefCell<HashMap<(&'static str, String), (Side, (f32, f32))>>,
    held: RefCell<Option<SessionLockHandle>>,
    stood: RefCell<Vec<(Side, f32)>>,
    tip: RefCell<Option<(Spot, String, Rect, bool)>>,
    turned: RefCell<Vec<(&'static str, bool)>>,
}

struct Link<S: 'static>(Rc<Desk<S>>);

impl<S> Hub<S> for Link<S> {
    fn after(&self, from: &Spot, asks: Vec<Ask>, _: &Shared<S>, tx: &mut Tx) -> bool { self.0.settle(Some(from), asks, tx); false }
    fn shift(&self, name: &str) -> Option<Turned<S>> { self.0.set.shift(name) }
    fn lifted(&self, name: &str) -> Option<Turned<S>> { self.0.set.lifted(name) }
    fn seat(&self, name: &str, s: &S) -> Seat { self.0.set.seat(name, s) }
    fn moved(&self, name: &str) -> Option<Moved<S>> { self.0.set.moved(name) }
    fn far(&self, spot: &Spot, s: &S, size: Option<(f32, f32)>) -> Option<Away> { self.0.set.far(spot.name, s, &spot.screen, size) }
    fn stays(&self, name: &str) -> bool { self.0.set.stays(name) }
    fn stir(&self, name: &str) -> Option<Stirred<S>> { self.0.set.stir(name) }
    fn keys(&self, name: &str) -> Option<Keys<S>> { self.0.set.keys(name) }
    fn gone(&self, spot: &Spot) {
        self.0.live.borrow_mut().retain(|l| { let done = !l.open && l.spot == *spot; if done { l.handle.close() } !done });
    }
    fn through(&self, name: &str, s: &S) -> bool { self.0.set.through(name, s) }
    fn inset(&self, spot: &Spot, size: (f32, f32)) -> f32 { self.0.inset(spot, size) }
    fn corner(&self, spot: &Spot) -> Option<(f32, f32)> { self.0.corner(spot) }
    fn tip(&self, spot: &Spot, tip: Option<(&Tip, Option<[f32; 4]>)>) -> bool { self.0.tip(spot, tip) }
    fn is_open(&self, name: &str) -> bool { self.0.live.borrow().iter().any(|l| l.open && l.spot.name == name) }
}

fn screen(d: &Display) -> (Screen, DisplayTarget) {
    let scale = d.scale as f32;
    let name = d.name.clone().unwrap_or_else(|| format!("{:?}", d.id));
    let [x, y, ..] = d.native_bounds().map(|v| v as f32);
    (Screen { name, x, y, width: d.size.0 as f32 / scale, height: d.size.1 as f32 / scale, scale }, d.id.clone().map_or(DisplayTarget::Primary, DisplayTarget::Id))
}

fn edge(side: Side) -> ScreenEdge { match side { Side::Top => ScreenEdge::Top, Side::Bottom => ScreenEdge::Bottom, Side::Left => ScreenEdge::Left, Side::Right => ScreenEdge::Right } }
fn align(at: At) -> Align { match at { At::Start => Align::Start, At::Middle => Align::Center, At::End => Align::End } }
fn at_edge(p: place::Spot) -> OverlayPlacement { OverlayPlacement::Edge { edge: edge(p.side), margin: p.margin, align: align(p.at), inset: p.inset } }
fn layer(l: Layer) -> WaylandLayer { match l { Layer::Background => WaylandLayer::Background, Layer::Bottom => WaylandLayer::Bottom, Layer::Top => WaylandLayer::Top, Layer::Overlay => WaylandLayer::Overlay } }

impl<S: 'static> Desk<S> {
    fn change(self: &Rc<Self>, tx: &mut Tx, f: impl FnOnce(&mut S, &mut Act)) {
        let ((), asks) = self.state.borrow_mut().act(tx, f);
        self.settle(None, asks, tx);
    }

    fn stands(&self) -> Vec<(Side, f32)> { self.set.bars.iter().map(|b| (self.set.side(b), b.thick.px())).collect() }

    fn stand(self: &Rc<Self>) {
        self.set.turn(self.state.borrow().get());
        theme::set_scale(1.0);
        let now = self.stands();
        if self.stood.replace(now.clone()) == now { return }
        self.live.borrow_mut().retain(|l| { if l.kind == Kind::Bar { l.handle.close() } l.kind != Kind::Bar });
        for at in self.screens.borrow().clone() { for b in &self.set.bars { self.show_bar(b, at.clone()) } }
    }

    fn settle(self: &Rc<Self>, from: Option<&Spot>, asks: Vec<Ask>, tx: &mut Tx) {
        let near = from.map(|s| s.screen.name.as_str());
        let (moved, dressed) = (!asks.is_empty(), asks.iter().any(|a| matches!(a, Ask::Redraw)));
        for ask in asks {
            match ask {
                Ask::Redraw => {}
                Ask::Open(name) => self.open(name, near),
                Ask::Close(name) => self.close(|l| l.spot.name == name),
                Ask::Toggle(name) if self.live.borrow().iter().any(|l| l.open && l.spot.name == name) => self.close(|l| l.spot.name == name),
                Ask::Toggle(name) => self.open(name, near),
                Ask::ClosePopups => self.close(|l| l.kind == Kind::Popup),
                Ask::CloseAll => self.close(|l| l.kind == Kind::Popup || self.grabs(l)),
                Ask::Lock => self.lock(),
                Ask::Unlock => self.app.unlock_session(),
                Ask::Quit => self.app.quit(),
            }
        }
        for l in self.live.borrow().iter().filter(|l| moved || Some(&l.spot) != from) {
            let now = self.set.when(l.spot.name).map(|f| f(self.state.borrow().get()));
            if l.drew.replace(now) == now && now.is_some() && !dressed { continue }
            l.handle.update(|h, tx| glide::nudge(&h.spot, tx));
        }
        for l in self.live.borrow().iter().filter(|l| l.open) {
            let now = self.set.holds(l.spot.name, self.state.borrow().get(), &l.spot.screen);
            if l.holds.replace(now) == now { continue }
            if now { l.handle.request_keys(); l.handle.update(|h, tx| h.focus_first(tx)) } else { l.handle.release_keys() }
        }
        self.stand();
        let turned = std::mem::take(&mut *self.turned.borrow_mut());
        for (name, on) in turned {
            let Some(f) = self.set.shown(name) else { continue };
            let ((), asks) = self.state.borrow_mut().act(tx, |s, act| f(s, on, act));
            self.settle(from, asks, tx);
        }
    }

    fn focused_screen(&self, near: Option<&str>) -> Option<(Screen, DisplayTarget)> {
        let screens = self.screens.borrow();
        let find = |name: &str| screens.iter().find(|(s, _)| s.name == name).cloned();
        near.and_then(find).or_else(|| (self.focused)().as_deref().and_then(find)).or_else(|| screens.first().cloned())
    }

    fn open(self: &Rc<Self>, name: &'static str, near: Option<&str>) {
        grip::hold(false);
        if let Some(p) = self.set.popups.iter().find(|p| p.name == name).copied() {
            self.close(|l| l.spot.name != name && self.floats(l) && self.set.yields(l.spot.name, name));
            if !self.live.borrow().iter().any(|l| l.open && l.spot.name == name) { self.turned.borrow_mut().push((name, true)) }
            if let Some(at) = self.focused_screen(near) { self.show_popup(p, at) }
        }
        if let Some(o) = self.set.overlays.iter().find(|o| o.name == name).copied() {
            self.close(|l| l.spot.name != name && self.floats(l) && self.set.yields(l.spot.name, name));
            if !self.live.borrow().iter().any(|l| l.open && l.spot.name == name) { self.turned.borrow_mut().push((name, true)) }
            let own = o.stands.and_then(|f| f(self.state.borrow().get()));
            let on: Vec<_> = match o.screens { Screens::All => self.screens.borrow().clone(), Screens::Focused => self.focused_screen(own.as_deref().or(near)).into_iter().collect() };
            if own.is_some() { self.live.borrow_mut().retain(|l| { let old = l.spot.name == name && on.iter().all(|(s, _)| *s != l.spot.screen); if old { l.handle.close() } !old }) }
            for at in on { self.show_overlay(o, at) }
        }
    }

    fn floats(&self, l: &Live<S>) -> bool { matches!(l.kind, Kind::Popup | Kind::Overlay) }
    fn grabs(&self, l: &Live<S>) -> bool { self.floats(l) && self.set.grabs(l.spot.name) }

    fn close(&self, which: impl Fn(&Live<S>) -> bool) {
        for l in self.live.borrow_mut().iter_mut().filter(|l| l.open && which(l)) {
            l.open = false;
            l.holds.set(false);
            let (name, mut turned) = (l.spot.name, self.turned.borrow_mut());
            if self.floats(l) && !turned.contains(&(name, false)) { turned.push((name, false)) }
            drop(turned);
            l.handle.release_keys();
            l.handle.set_outside(None);
            l.handle.set_input(OverlayInput::None);
            l.handle.update(move |h, tx| {
                h.open = false;
                let ms = h.body.lasts();
                h.gone_at = Some(tx.clock() + f64::from(ms));
                tx.wake_after(std::time::Duration::from_secs_f32(ms));
            });
        }
    }

    fn revive(&self, name: &str, screen: &str) -> bool {
        let mut live = self.live.borrow_mut();
        let Some(l) = live.iter_mut().find(|l| l.spot.name == name && l.spot.screen.name == screen) else { return false };
        if !l.open {
            l.open = true;
            l.handle.set_input(OverlayInput::Regions);
            l.handle.update(|h, tx| { h.open = true; h.gone_at = None; h.focus_first(tx) });
            if self.grabs(l) { grab(l) }
        }
        true
    }

    fn put(self: &Rc<Self>, kind: Kind, spot: Spot, body: Body, view: Option<fn(&S, &mut crate::Ui<S>) -> crate::Node<S>>, dress: impl FnOnce(OverlaySpec<Held<S>>) -> OverlaySpec<Held<S>> + Send + 'static) {
        let floats = matches!(kind, Kind::Popup | Kind::Overlay | Kind::Tip);
        let name = self.set.popup(spot.name).map(|p| p.layer).or_else(|| self.set.overlay(spot.name).map(|o| o.space)).unwrap_or(spot.name);
        let made = spot.clone();
        let draw = move |desk: &Rc<Desk<S>>| -> act::View<S> { match view { Some(view) => Rc::new(view), None => { let desk = Rc::downgrade(desk); Rc::new(move |_, _| tip::bubble(&desk.upgrade().and_then(|d| d.tip.borrow().as_ref().map(|t| t.1.clone())).unwrap_or_default())) } } };
        let handle = self.app.overlay(move || {
            let desk = here::<S>().expect("the desk outlives its surfaces");
            glide::forget(&made);
            let held = Held { state: desk.state.borrow().clone(), view: draw(&desk), spot: made.clone(), hub: Some(Rc::new(Link(desk.clone()))), body, open: !floats, gone_at: None, measured: false, typing: RefCell::default(), tip: None };
            let watch = Rc::downgrade(&desk);
            let spec = OverlaySpec::new(name, (made.screen.width, made.screen.height), Held::draw).poll(leave).on_frame_drawn(move |run| if let Some(d) = watch.upgrade() { d.drawn(kind, &made, run) });
            (dress(spec), held)
        });
        handle.show();
        self.live.borrow_mut().push(Live { kind, spot, handle, open: true, size: (0.0, 0.0), spare: [0.0; 4], flaps: vec![], drew: Cell::default(), holds: Cell::default() });
    }

    fn drawn(&self, kind: Kind, spot: &Spot, run: &rune::Runtime<Held<S>>) {
        if kind == Kind::Bar {
            let Some(bar) = self.set.bars.iter().find(|b| b.name == spot.name) else { return };
            for p in &self.set.popups {
                let Some(([x, y, w, h], _)) = run.presented(&mark(p.beside)) else { continue };
                let new = (self.set.side(bar), if self.set.side(bar).upright() { (y, h) } else { (x, w) });
                let old = self.marks.borrow_mut().insert((p.name, spot.screen.name.clone()), new);
                if old != Some(new) { self.place(&spot.screen.name, p.name) }
            }
        }
        if kind == Kind::Lock && let Some(l) = self.live.borrow_mut().iter_mut().find(|l| l.spot == *spot && l.size == (0.0, 0.0)) {
            l.size = (spot.screen.width, spot.screen.height);
            l.handle.update(|h, tx| h.focus_first(tx));
        }
        if matches!(kind, Kind::Popup | Kind::Overlay | Kind::Tip) {
            let Some(([_, _, w, h], _)) = run.presented(FRAME) else { return };
            let spare = if let Body::Float { framed, under, room, .. } = run.state.body {
                let mut all = spare(framed, under);
                all[if room.is_some_and(|(side, _)| side.upright()) { 1 } else { 0 }] += self.inset(spot, (w, h));
                if let Some((Side::Bottom, (_, tall))) = room { all[1] = tall - all[3] - h }
                if let Some((Side::Right, (wide, _))) = room { all[0] = wide - all[2] - w }
                all
            } else { [0.0; 4] };
            let flaps: Vec<[f32; 4]> = (0..).map_while(|n| run.presented(&flap(n)).map(|(r, _)| r)).collect();
            let fresh = {
                let mut live = self.live.borrow_mut();
                let Some(l) = live.iter_mut().find(|l| l.spot == *spot) else { return };
                let fresh = std::mem::replace(&mut l.size, (w, h)) != (w, h);
                let turned = std::mem::replace(&mut l.spare, spare) != spare || l.flaps != flaps;
                l.flaps = flaps;
                if (fresh || turned) && l.open && self.grabs(l) { grab(l) }
                fresh
            };
            if fresh { self.place(&spot.screen.name, spot.name) }
            if let Some(l) = self.live.borrow().iter().find(|l| l.spot == *spot && l.open) { l.handle.update_if(|h, tx| {
                let waits = !h.open && !std::mem::replace(&mut h.measured, true) && h.hub.as_ref().is_some_and(|hub| hub.far(&h.spot, h.state.get(), None).is_some());
                if waits { return true }
                let opens = h.gone_at.is_none() && !std::mem::replace(&mut h.open, true); if opens { h.focus_first(tx) }
                opens
            }) }
        }
    }

    fn place(&self, screen: &str, name: &'static str) {
        let live = self.live.borrow();
        let Some(l) = live.iter().find(|l| l.spot.name == name && l.spot.screen.name == screen) else { return };
        if l.kind == Kind::Tip { l.handle.set_placement(Some(self.tip_place(&l.spot.screen, l.size))) }
        if let Some(p) = self.set.popups.iter().find(|p| p.name == name) { l.handle.set_placement(Some(self.popup_place(p, &l.spot.screen, l.size))); if p.spread { l.handle.update(|_, _| {}) } }
        if let Some(o) = self.set.overlays.iter().find(|o| o.name == name) && !o.full { l.handle.set_placement(Some(self.overlay_place(o, &l.spot.screen, l.size))) }
    }

    fn popup_place(&self, p: &Popup<S>, s: &Screen, size: (f32, f32)) -> OverlayPlacement {
        let spot = self.popup_spot(p, s, size);
        at_edge(place::Spot { inset: if p.spread { 0.0 } else { spot.inset }, ..spot })
    }

    fn popup_spot(&self, p: &Popup<S>, s: &Screen, size: (f32, f32)) -> place::Spot {
        let mark = self.marks.borrow().get(&(p.name, s.name.clone())).copied();
        place::popup(&self.set, p, s, mark, self.seat(p, s), size)
    }

    fn inset(&self, spot: &Spot, size: (f32, f32)) -> f32 { self.set.popup(spot.name).filter(|p| p.spread).map_or(0.0, |p| self.popup_spot(p, &spot.screen, size).inset) }

    fn seat(&self, p: &Popup<S>, s: &Screen) -> Stand { self.set.stand(p.name, self.state.borrow().get(), s) }

    fn overlay_place(&self, o: &Overlay<S>, s: &Screen, size: (f32, f32)) -> OverlayPlacement { at_edge(place::overlay(&self.set, o, s, size)) }

    fn show_bar(self: &Rc<Self>, b: &'static Bar<S>, (s, display): (Screen, DisplayTarget)) {
        theme::set_scale(s.scale);
        let thick = b.thick.px();
        let side = self.set.side(b);
        let size = if side.upright() { (thick, s.height) } else { (s.width, thick) };
        let zone = if b.reserve { ExclusiveZone::Reserve(thick.round() as u32) } else { ExclusiveZone::Ignore };
        self.put(Kind::Bar, Spot { name: b.name, screen: s }, Body::Plain, Some(b.view), move |mut spec| {
            spec.size = size;
            spec.options(OverlayOptions { display, input: OverlayInput::All, placement: Some(OverlayPlacement::Edge { edge: edge(side), margin: 0.0, align: Align::Start, inset: 0.0 }), ..Default::default() })
                .wayland_layer(layer(b.layer)).exclusive_zone(zone).span_edge(true)
        });
    }

    fn show_popup(self: &Rc<Self>, p: &'static Popup<S>, (s, display): (Screen, DisplayTarget)) {
        if self.revive(p.name, &s.name) { return }
        let side = self.marks.borrow().get(&(p.name, s.name.clone())).map_or(Side::Top, |m| m.0);
        let placement = Some(self.popup_place(p, &s, (0.0, 0.0)));
        let most = (s.width, s.height);
        let seat = self.seat(p, &s);
        let under = seat.under(side, p.gap);
        let room = place::most(&self.set, p, &s, self.marks.borrow().get(&(p.name, s.name.clone())).copied(), seat);
        self.put(Kind::Popup, Spot { name: p.name, screen: s }, Body::Float { width: p.width, framed: p.framed, line: p.line, motion: p.motion, from: (!p.still).then_some(side), under, room }, Some(p.view), move |spec| {
            let options = OverlayOptions { display, input: OverlayInput::Regions, keys: if p.quiet { KeyPolicy::None } else { KeyPolicy::Exclusive }, placement, ..Default::default() };
            let mut spec = spec;
            spec.runtime.on_mods = Some(|h: &mut Held<S>, m, tx| h.held(m, tx));
            if p.quiet { fitted(spec.options(options), most) } else { floating(spec, options, most) }.wayland_layer(WaylandLayer::Overlay)
        });
        if !p.quiet { self.take_keys(p.name) }
    }

    fn show_overlay(self: &Rc<Self>, o: &'static Overlay<S>, (s, display): (Screen, DisplayTarget)) {
        if self.revive(o.name, &s.name) { return }
        let placement = Some(if o.full { OverlayPlacement::FullScreen } else { self.overlay_place(o, &s, (0.0, 0.0)) });
        let most = (s.width, s.height);
        self.put(Kind::Overlay, Spot { name: o.name, screen: s }, o.body(), Some(o.view), move |spec| {
            let options = OverlayOptions { display, input: OverlayInput::Regions, keys: if o.quiet && o.holds.is_none() { KeyPolicy::None } else { KeyPolicy::Exclusive }, placement, ..Default::default() };
            let mut spec = spec;
            spec.runtime.on_mods = Some(|h: &mut Held<S>, m, tx| h.held(m, tx));
            let spec = if o.full { spec.options(options) } else if o.quiet { fitted(spec.options(options), most) } else { floating(spec, options, most) };
            spec.wayland_layer(layer(o.layer)).on_key(typed)
        });
        if !o.quiet { self.take_keys(o.name) }
    }

    fn corner(&self, spot: &Spot) -> Option<(f32, f32)> {
        let live = self.live.borrow();
        let l = live.iter().find(|l| l.open && l.spot == *spot)?;
        let s = &spot.screen;
        let (bars, free) = place::bars(&self.set, s);
        let whole = place::around(l.spare, l.size);
        match l.kind {
            Kind::Bar => bars.into_iter().find(|(b, _)| b.name == spot.name).map(|(_, r)| (r.x, r.y)),
            Kind::Popup => {
                let p = self.set.popups.iter().find(|p| p.name == spot.name)?;
                Some(free.put(&self.popup_spot(p, s, l.size), whole))
            }
            Kind::Overlay => self.set.overlays.iter().find(|o| o.name == spot.name && !o.full).map(|o| free.put(&place::overlay(&self.set, o, s, l.size), whole)),
            Kind::Lock | Kind::Tip => None,
        }
    }

    fn tip(self: &Rc<Self>, spot: &Spot, tip: Option<(&Tip, Option<[f32; 4]>)>) -> bool {
        let Some((t, place)) = tip else {
            if self.tip.borrow().as_ref().is_some_and(|t| t.0 == *spot) { self.tip.borrow_mut().take(); self.close(|l| l.kind == Kind::Tip) }
            return true;
        };
        let (Some((x, y)), Some([left, top, w, h])) = (self.corner(spot), place) else { return false };
        let next = (spot.clone(), t.text.clone(), Rect { x: x + left, y: y + top, w, h }, t.beside);
        if self.tip.borrow().as_ref() == Some(&next) { return true }
        self.live.borrow_mut().retain(|l| { let old = l.kind == Kind::Tip; if old { l.handle.close() } !old });
        *self.tip.borrow_mut() = Some(next);
        let Some(display) = self.screens.borrow().iter().find(|(s, _)| *s == spot.screen).map(|(_, d)| d.clone()) else { return true };
        let (placement, most) = (Some(self.tip_place(&spot.screen, (0.0, 0.0))), (spot.screen.width, spot.screen.height));
        self.put(Kind::Tip, Spot { name: "kit-tip", screen: spot.screen.clone() }, Body::Float { width: None, framed: false, line: line::FRAME, motion: motion::QUICK, from: None, under: None, room: None }, None, move |spec| {
            fitted(spec.options(OverlayOptions { display, input: OverlayInput::None, keys: KeyPolicy::None, placement, ..Default::default() }), most).wayland_layer(WaylandLayer::Overlay).exclusive_zone(ExclusiveZone::Ignore)
        });
        true
    }

    fn tip_place(&self, s: &Screen, size: (f32, f32)) -> OverlayPlacement {
        theme::set_scale(s.scale);
        let (x, y) = self.tip.borrow().as_ref().map_or((0.0, 0.0), |(_, _, on, beside)| place::tip(*on, *beside, size, s, space::TINY.px()));
        at_edge(place::Spot { side: Side::Top, margin: y, at: At::Start, inset: x })
    }

    fn take_keys(&self, name: &str) { if let Some(l) = self.live.borrow().iter().rev().find(|l| l.spot.name == name) { grab(l) } }

    fn lock(self: &Rc<Self>) {
        let Some(lock) = self.set.lock else { return };
        if self.held.borrow().is_some() { return }
        let app = self.app.clone();
        *self.held.borrow_mut() = Some(self.app.lock_session(move |news| app.update(move |_, tx| if let Some(d) = here::<S>() { d.lock_news(news, tx) })));
        for at in self.screens.borrow().clone() { self.show_lock(lock, at) }
    }

    fn show_lock(self: &Rc<Self>, l: &'static crate::Lock<S>, (s, display): (Screen, DisplayTarget)) {
        let main = !self.live.borrow().iter().any(|l| l.kind == Kind::Lock);
        self.put(Kind::Lock, Spot { name: l.name, screen: s }, Body::Lock, Some(l.view), move |spec| {
            spec.options(OverlayOptions { display, input: OverlayInput::All, keys: KeyPolicy::Exclusive, placement: Some(OverlayPlacement::FullScreen), release_keys_on_stall: false, ..Default::default() }).wayland(WaylandSurface::SessionLock).on_key(typed)
        });
        if main { self.take_keys(l.name) }
    }

    fn lock_news(self: &Rc<Self>, news: SessionLockEvent, tx: &mut Tx) {
        let news = match news {
            SessionLockEvent::Locked => LockNews::Locked,
            SessionLockEvent::Unlocked => LockNews::Unlocked,
            SessionLockEvent::Finished => LockNews::Refused("the compositor ended the lock".into()),
            SessionLockEvent::Unsupported(why) => LockNews::Refused(why),
            SessionLockEvent::ConnectionLost => LockNews::Lost,
            other => LockNews::Refused(format!("{other:?}")),
        };
        if matches!(news, LockNews::Unlocked | LockNews::Refused(_)) {
            self.held.borrow_mut().take();
            self.live.borrow_mut().retain(|l| { if l.kind == Kind::Lock { l.handle.close() } l.kind != Kind::Lock });
        }
        if let Some(f) = self.set.news { self.change(tx, |s, act| f(s, news, act)) }
    }

    fn plug(self: &Rc<Self>, at: (Screen, DisplayTarget)) {
        let first = self.screens.borrow().is_empty();
        self.screens.borrow_mut().push(at.clone());
        for b in &self.set.bars { self.show_bar(b, at.clone()) }
        for o in self.set.overlays.iter().filter(|o| o.from_start && (first || o.screens == Screens::All)) { self.show_overlay(o, at.clone()) }
        if self.held.borrow().is_some() && let Some(l) = self.set.lock { self.show_lock(l, at) }
    }

    fn unplug(&self, (screen, display): &(Screen, DisplayTarget)) {
        let mut names = Vec::new();
        self.screens.borrow_mut().retain(|(s, d)| { let gone = d == display || s.name == screen.name; if gone { names.push(s.name.clone()) } !gone });
        self.marks.borrow_mut().retain(|(_, s), _| !names.contains(s));
        self.live.borrow_mut().retain(|l| { let gone = names.contains(&l.spot.screen.name); if gone { l.handle.close() } !gone });
    }

    fn screens_changed(self: &Rc<Self>, event: &DisplayEvent) {
        match event {
            DisplayEvent::Removed(d) => self.unplug(&screen(d)),
            DisplayEvent::Added(d) | DisplayEvent::Changed(d) => {
                let at = screen(d);
                let known = self.screens.borrow().contains(&at);
                if d.name.is_some() && !known { self.unplug(&at); self.plug(at) }
            }
        }
    }
}

fn grab<S>(l: &Live<S>) {
    l.handle.request_keys();
    l.handle.set_outside(Some(OutsideArea { holes: std::iter::once([l.spare[0], l.spare[1], l.size.0, l.size.1]).chain(l.flaps.iter().copied()).collect(), ..Default::default() }));
}

fn fitted<S>(spec: OverlaySpec<Held<S>>, most: (f32, f32)) -> OverlaySpec<Held<S>> { spec.sizing(ContentSizing::Fit).max_size(most) }

fn floating<S>(spec: OverlaySpec<Held<S>>, options: OverlayOptions, most: (f32, f32)) -> OverlaySpec<Held<S>> {
    fitted(spec.options(options), most).on_key(typed).outside_all_outputs(true).outside_hole_frame(OutsideHoleFrame::Overlay).outside("kit-outside", |h: &mut Held<S>, _, tx| { h.shut(tx); })
}

fn leave<S>(h: &mut Held<S>, clock: f64, tx: &mut Tx) -> bool {
    let moves = glide::wake(&h.spot, clock, tx);
    if h.gone_at.is_some_and(|at| clock >= at) && let Some(hub) = &h.hub { hub.gone(&h.spot) }
    tip::news(&h.spot, &mut h.tip) | moves
}

fn typed<S>(h: &mut Held<S>, k: &KeyEvent, tx: &mut Tx) -> bool { h.typed(k, tx) }

pub fn start<S: 'static>(shell: Shell<S>, focused: Focused, live: bool) {
    rune::run_windows(move |displays| {
        let Shell { name, init, set, theme: own, edges, ready, call: _ } = shell;
        if let Some(own) = own && let Err(e) = theme::set(own) { eprintln!("{e}") }
        let app = App::new(AppSpec::new(name, (1.0, 1.0), || (), |_, _| el())).windowless();
        let app = if edges == Edges::Colored { app.font_smoothing(rune::FontSmoothing::WindfoilRgb) } else { app };
        let handle = app.handle();
        let far = handle.clone();
        let remote = Remote(Arc::new(move |f| far.update(move |_, tx| if let Some(d) = here::<S>() { d.change(tx, f) })));
        if live { reload::watch(remote.clone(), own) }
        let state = init(remote.clone());
        if let Some(f) = ready { f(remote) }
        let desk = Rc::new(Desk { app: handle, state: RefCell::new(Shared::new(state)), set, focused, live: RefCell::default(), screens: RefCell::default(), marks: RefCell::default(), held: RefCell::default(), stood: RefCell::default(), tip: RefCell::default(), turned: RefCell::default() });
        desk.stand();
        HERE.with(|h| *h.borrow_mut() = Some(desk.clone()));
        for d in displays { desk.plug(screen(d)) }
        let app = app.keep_running().on_displays(move |event, _| desk.screens_changed(event));
        [WindowSpec::from_app(name, app)]
    });
}
