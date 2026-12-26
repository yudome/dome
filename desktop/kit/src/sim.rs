use crate::{Bar, Box, Color, Frame, Image, Layer, LockNews, Node, Part, Picture, Remote, Screen, Seat, Shader, Shell, Text, Ui, act::{Ask, Change, Held, Hub, Shared, Spot}, color, effect, place::{self, Mark, Rect}, press::mark, reload, size, space, surface::{Away, Body, FRAME, Keys, Moved, Set, Spare, Stirred, Turned, flaps, spare}, text, theme, tip};
use rune::{AppHandle, AppSpec, El, KeyEvent, Tx};
use crate::part::el;
use std::{cell::{Cell, RefCell}, rc::Rc, sync::{Arc, Mutex, OnceLock}, time::Duration};

pub struct Room { pub(crate) size: (f32, f32), pub(crate) wallpaper: Option<Picture>, pub(crate) windows: bool }

impl Default for Room { fn default() -> Self { Self { size: (1280.0, 800.0), wallpaper: None, windows: true } } }

impl Room {
    pub fn size(mut self, width: f32, height: f32) -> Self { self.size = (width, height); self }
    pub fn wallpaper(mut self, p: Picture) -> Self { self.wallpaper = Some(p); self }
    pub fn empty(mut self) -> Self { self.windows = false; self }
}

struct Shown { name: &'static str, open: bool, gone_at: Option<f64> }

pub(crate) struct Sim<S: 'static> { set: Set<S>, room: Room, shown: RefCell<Vec<Shown>>, locked: Cell<bool>, turned: RefCell<Vec<(&'static str, bool)>> }

pub(crate) struct Post<S: 'static> { waiting: Mutex<Vec<Change<S>>>, poke: OnceLock<AppHandle<Held<S>>> }

impl<S: 'static> Post<S> {
    pub(crate) fn drain(&self, h: &mut Held<S>, tx: &mut Tx) -> bool {
        let waiting = std::mem::take(&mut *self.waiting.lock().unwrap());
        let any = !waiting.is_empty();
        for f in waiting { h.run(tx, f) }
        any
    }
    pub(crate) fn any(&self) -> bool { !self.waiting.lock().unwrap().is_empty() }
    fn poke(self: &Arc<Self>) {
        let post = self.clone();
        if let Some(app) = self.poke.get() { app.update_if(move |h, tx| post.drain(h, tx)) }
    }
}

const NAME: &str = "simulator";

fn scope(name: &str) -> String { format!("surface-{name}") }

pub(crate) fn build<S: 'static>(shell: Shell<S>, room: Room, scale: f32, live: bool) -> (Held<S>, Arc<Post<S>>) {
    if let Some(own) = shell.theme && let Err(e) = theme::set(own) { eprintln!("{e}") }
    let post = Arc::new(Post { waiting: Mutex::default(), poke: OnceLock::new() });
    let far = post.clone();
    let remote = Remote(Arc::new(move |f| { far.waiting.lock().unwrap().push(f); far.poke() }));
    if live { reload::watch(remote.clone(), shell.theme) }
    let state = (shell.init)(remote.clone());
    if live && let Some(f) = shell.ready { f(remote) }
    let screen = Screen { name: NAME.into(), x: 0.0, y: 0.0, width: room.size.0, height: room.size.1, scale };
    let shown = shell.set.overlays.iter().filter(|o| o.from_start).map(|o| Shown { name: o.name, open: false, gone_at: None }).collect();
    let sim = Rc::new(Sim { set: shell.set, room, shown: RefCell::new(shown), locked: Cell::new(false), turned: RefCell::default() });
    let view = sim.clone();
    let held = Held { state: Shared::new(state), view: Rc::new(move |s, ui| view.draw(s, ui)), spot: Spot { name: NAME, screen }, hub: Some(sim), body: Body::Plain, open: true, gone_at: None, measured: false, typing: RefCell::default(), tip: None };
    (held, post)
}

pub fn simulate<S: 'static>(shell: Shell<S>, room: Room) {
    let (title, size) = (shell.name, room.size);
    let (held, post) = build(shell, room, 1.0, true);
    let mut spec = AppSpec::without_init(title, size, Held::draw);
    spec.poll = Some(|h: &mut Held<S>, clock, tx| h.sweep(clock, tx));
    spec.on_key = Some(typed);
    let app = spec.with_state(held).on_modifiers(|h: &mut Held<S>, m, tx| h.held(m, tx));
    let _ = post.poke.set(app.handle());
    post.poke();
    app.run()
}

pub(crate) fn typed<S>(h: &mut Held<S>, k: &KeyEvent, tx: &mut Tx) -> bool { h.typed(k, tx) }

impl<S: 'static> Sim<S> {
    fn whole(&self) -> Screen { Screen { name: NAME.into(), x: 0.0, y: 0.0, width: self.room.size.0, height: self.room.size.1, scale: 1.0 } }

    fn grabs(&self, name: &str) -> bool { self.set.grabs(name) }

    fn hide(&self, tx: &mut Tx, which: impl Fn(&str) -> bool) {
        for s in self.shown.borrow_mut().iter_mut().filter(|s| s.gone_at.is_none() && which(s.name)) {
            let ms = self.set.popup(s.name).map(|p| p.motion.spring().duration).or_else(|| self.set.overlay(s.name).map(|o| o.body().lasts())).unwrap_or(0.0);
            s.open = false;
            self.turned.borrow_mut().push((s.name, false));
            s.gone_at = Some(tx.clock() + f64::from(ms));
            tx.wake_after(Duration::from_secs_f32(ms));
        }
    }

    fn show(&self, tx: &mut Tx, name: &'static str) -> bool {
        if !self.set.popups.iter().any(|p| p.name == name) && !self.set.overlays.iter().any(|o| o.name == name) { return false }
        self.hide(tx, |n| n != name && self.set.yields(n, name));
        let mut shown = self.shown.borrow_mut();
        let old = shown.iter().position(|s| s.name == name).map(|i| shown.remove(i));
        let back = old.is_some();
        if !old.is_some_and(|s| s.gone_at.is_none()) { self.turned.borrow_mut().push((name, true)) }
        shown.push(Shown { name, open: back, gone_at: None });
        back
    }

    fn lock(&self, on: bool, state: &Shared<S>, tx: &mut Tx) {
        if self.set.lock.is_none() || self.locked.replace(on) == on { return }
        let Some(f) = self.set.news else { return };
        let ((), asks) = state.clone().act(tx, |s, act| f(s, if on { LockNews::Locked } else { LockNews::Unlocked }, act));
        self.after(&Spot { name: NAME, screen: Screen { name: NAME.into(), x: 0.0, y: 0.0, width: 0.0, height: 0.0, scale: 1.0 } }, asks, state, tx);
    }

    fn bar(&self, b: &'static Bar<S>, r: Rect, s: &S, ui: &mut Ui<S>) -> El {
        tip::drawing(&ui.1.spot, self.set.side(b).upright());
        let inside = (b.view)(s, ui).0;
        tip::drawing(&ui.1.spot, false);
        el().absolute(r.x, r.y).w(r.w).h(r.h).key(scope(b.name)).child(inside)
    }

    fn float(&self, name: &'static str, body: Body, inside: Node<S>, free: Rect, spot: impl FnOnce((f32, f32)) -> place::Spot, spare: Spare, far: impl FnOnce((f32, f32)) -> Option<Away>, ui: &Ui<S>) -> El {
        let (open, leaves) = self.shown.borrow().iter().find(|s| s.name == name).map_or((false, false), |s| (s.open, s.gone_at.is_some()));
        let [w, h] = ui.0.layout_size_in(&scope(name), FRAME).unwrap_or_default();
        let (x, y) = free.put(&spot((w, h)), place::around(spare, (w, h)));
        let most = place::around(spare, (free.w, free.h));
        let far = far((w, h)).map(|a| if open || leaves { a } else { a.at_once() });
        self.mounted(name, el().absolute(x, y).max_w(most.0).max_h(most.1).clip_corners([0.0; 4]).child(body.wrap(inside, open, far, 0.0, (Seat::Middle, &ui.1.spot, None), self.set.through(name, ui.1.state.get())).0))
    }

    fn mounted(&self, name: &'static str, e: El) -> El {
        e.key(scope(name)).on_mount(move |h: &mut Held<S>, tx: &mut Tx| { if let Some(hub) = &h.hub { hub.mounted(name) } h.focus_first(tx) })
    }

    fn draw(&self, s: &S, ui: &mut Ui<S>) -> Node<S> {
        let (w, h) = ui.0.window_size();
        let here = ui.1;
        let scale = ui.0.env().scale;
        let screen = Screen { name: NAME.into(), x: 0.0, y: 0.0, width: w, height: h, scale };
        let local = Held { state: here.state.clone(), view: here.view.clone(), spot: Spot { name: NAME, screen: screen.clone() }, hub: here.hub.clone(), body: Body::Plain, open: true, gone_at: None, measured: false, typing: RefCell::default(), tip: None };
        let ui = &mut Ui(&mut *ui.0, &local);
        self.set.turn(s);
        let whole = Rect { x: 0.0, y: 0.0, w, h };
        let mut layers: [Vec<El>; 4] = Default::default();
        let mut marks: Vec<(&'static str, Mark)> = vec![];
        let (bars, free) = place::bars(&self.set, &screen);
        for (b, at) in bars {
            layers[b.layer as usize].push(self.bar(b, at, s, ui));
            for p in &self.set.popups {
                if let Some([x, y, w, h]) = ui.0.layout_in(&scope(b.name), &mark(p.beside)) { marks.push((p.name, Some((self.set.side(b), if self.set.side(b).upright() { (y - at.y, h) } else { (x - at.x, w) })))) }
            }
        }
        let shown: Vec<(&'static str, bool)> = self.shown.borrow().iter().map(|s| (s.name, s.gone_at.is_none())).collect();
        for (name, stays) in shown {
            let (layer, made) = if let Some(p) = self.set.popups.iter().find(|p| p.name == name) {
                let from = marks.iter().rev().find(|(n, _)| *n == name).and_then(|m| m.1);
                let side = from.map_or_else(|| self.set.bars.first().map_or(crate::Side::Top, |b| self.set.side(b)), |m| m.0);
                let under = self.set.stand(name, s, &screen).under(side, p.gap);
                let body = Body::Float { width: p.width, framed: p.framed, line: p.line, motion: p.motion, from: (!p.still).then_some(side), under, room: None };
                let inside = (p.view)(s, ui);
                (Layer::Overlay, self.float(name, body, inside, free, |own| place::popup(&self.set, p, &screen, from, self.set.stand(name, s, &screen), own), spare(p.framed, under), |own| self.set.far(name, s, &screen, Some(own)), ui))
            } else if let Some(o) = self.set.overlays.iter().find(|o| o.name == name) {
                let inside = (o.view)(s, ui);
                let made = if o.full {
                    let open = self.shown.borrow().iter().any(|s| s.name == name && s.open);
                    let size = ui.0.layout_size_in(&scope(name), FRAME).map(|[w, h]| (w, h));
                    self.mounted(name, el().absolute(0.0, 0.0).w(w).h(h).child(o.body().wrap(inside, open, None, 0.0, (self.set.seat(name, s), &Spot { name, screen: screen.clone() }, size), false).0))
                } else {
                    self.float(name, o.body(), inside, free, |own| place::overlay(&self.set, o, &screen, own), spare(o.framed, None), |_| None, ui)
                };
                (o.layer, made)
            } else { continue };
            if stays && self.grabs(name) {
                layers[layer as usize].push(el().absolute(0.0, 0.0).w(w).h(h).key("outside").label("Outside").on_press(|h: &mut Held<S>, tx: &mut Tx| { h.shut(tx); }));
            }
            layers[layer as usize].push(made);
            if let Some(p) = self.set.popup(name) { layers[layer as usize].extend(flaps::<S>(p.line, p.motion, stays)) }
        }
        let [back, low, top, over] = layers;
        let mut root = el().w(w).h(h).clip_corners([0.0; 4]).child(self.wallpaper(whole)).children(back).children(low);
        if self.room.windows { root = root.children(windows::<S>(free)) }
        root = root.children(top).children(over);
        if self.locked.get() && let Some(l) = self.set.lock { root = root.child(self.mounted(l.name, el().absolute(0.0, 0.0).w(w).h(h).child(Body::Lock.wrap((l.view)(s, ui), true, None, 0.0, (Seat::Middle, &local.spot, None), false).0))) }
        Node::new(root)
    }

    fn wallpaper(&self, r: Rect) -> El {
        let node: Node<S> = match &self.room.wallpaper {
            Some(p) => Image::new(p).cover().fill().into(),
            None => Shader::new(effect::DUSK).color(color::BACKGROUND).color(color::ACCENT).fill().into(),
        };
        el().absolute(0.0, 0.0).w(r.w).h(r.h).fill(color::BACKGROUND.paint()).key("wallpaper").child(node.0)
    }
}

fn windows<S: 'static>(free: Rect) -> Vec<El> {
    let gap = space::SMALL.px();
    let edge = space::HUGE.px();
    let free = Rect { x: free.x + edge, y: free.y + edge, w: free.w - 2.0 * edge, h: free.h - 2.0 * edge };
    let half = ((free.w - gap) / 2.0).max(0.0);
    let low = ((free.h - gap) / 2.0).max(0.0);
    let (x, y) = (free.x, free.y);
    let far = x + half + gap;
    [("Terminal", Rect { x, y, w: half, h: 2.0 * low + gap }), ("Files", Rect { x: far, y, w: half, h: low }), ("Notes", Rect { x: far, y: y + low + gap, w: half, h: low })].into_iter().map(|(name, r)| {
        let line = |c: Color, share: f32| Box::<S>::row().height(size::DOT).width_share(share).color(c).radius(crate::radius::SMALL);
        let page = Box::column().fill().gap(space::MEDIUM).child(Text::new(name).style(text::HEADING)).child(line(color::RULE, 0.7)).child(line(color::RULE, 0.45)).child(line(color::RULE, 0.6));
        let node: Node<S> = Frame::new(page).no_shadow().fill().into();
        el().absolute(r.x, r.y).w(r.w).h(r.h).key(format!("window-{name}")).child(node.0)
    }).collect()
}

impl<S: 'static> Hub<S> for Sim<S> {
    fn after(&self, from: &Spot, asks: Vec<Ask>, state: &Shared<S>, tx: &mut Tx) -> bool {
        let mut back = false;
        for ask in asks {
            match ask {
                Ask::Redraw => {}
                Ask::Open(n) => back |= self.show(tx, n),
                Ask::Close(n) => self.hide(tx, |name| name == n),
                Ask::Toggle(n) if self.is_open(n) => self.hide(tx, |name| name == n),
                Ask::Toggle(n) => back |= self.show(tx, n),
                Ask::ClosePopups => self.hide(tx, |name| self.set.popups.iter().any(|p| p.name == name)),
                Ask::CloseAll => self.hide(tx, |name| self.set.passes(name)),
                Ask::Lock => self.lock(true, state, tx),
                Ask::Unlock => self.lock(false, state, tx),
                Ask::Quit => tx.quit(),
            }
        }
        let turned = std::mem::take(&mut *self.turned.borrow_mut());
        for (name, on) in turned {
            if let Some(f) = self.set.shown(name) {
                let ((), asks) = state.clone().act(tx, |s, act| f(s, on, act));
                back |= self.after(from, asks, state, tx);
            }
        }
        back
    }
    fn gone(&self, _: &Spot) {}
    fn stays(&self, name: &str) -> bool { self.set.stays(name) }
    fn stir(&self, name: &str) -> Option<Stirred<S>> { self.set.stir(name) }
    fn keys(&self, name: &str) -> Option<Keys<S>> { self.set.keys(name) }
    fn shift(&self, name: &str) -> Option<Turned<S>> { self.set.shift(name) }
    fn lifted(&self, name: &str) -> Option<Turned<S>> { self.set.lifted(name) }
    fn through(&self, name: &str, s: &S) -> bool { self.set.through(name, s) }
    fn seat(&self, name: &str, s: &S) -> Seat { self.set.seat(name, s) }
    fn moved(&self, name: &str) -> Option<Moved<S>> { self.set.moved(name) }
    fn is_open(&self, name: &str) -> bool { self.shown.borrow().iter().any(|s| s.name == name && s.gone_at.is_none()) }
    fn front(&self, state: &S) -> Option<&'static str> {
        if self.locked.get() { return self.set.lock.map(|l| l.name) }
        self.shown.borrow().iter().rev().find(|s| s.gone_at.is_none() && (self.grabs(s.name) || self.set.holds(s.name, state, &self.whole()))).map(|s| s.name)
    }
    fn known(&self, name: &str) -> Option<Ask> {
        self.set.known(name).map(|a| if let Ask::Toggle(n) = a { Ask::Open(n) } else { a })
    }
    fn names(&self) -> Vec<&'static str> { self.set.names() }
    fn mounted(&self, name: &str) { if let Some(s) = self.shown.borrow_mut().iter_mut().find(|s| s.name == name && s.gone_at.is_none()) { s.open = true } }
    fn sweep(&self, clock: f64) -> bool {
        let mut shown = self.shown.borrow_mut();
        let before = shown.len();
        shown.retain(|s| s.gone_at.is_none_or(|at| clock < at));
        shown.len() != before
    }
}
