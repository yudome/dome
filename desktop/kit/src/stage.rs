use crate::{Act, blame::{self, Cost}, level::{self, Askew, Leaf}, Key, Node, Room, Screen, Shell, Ui, sim::{self, Post}, act::{Held, Shared, Spot, typed}, surface::Body};
use std::{rc::Rc, sync::{Arc, OnceLock}, time::{Duration, Instant}};
use rune::{Env, KeyEvent, Mods, PointerButton, Runtime, render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer}};

pub struct Shot { pub width: u32, pub height: u32, pub scale: f32, pub rgba: Vec<u8> }

impl Shot {
    pub fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        self.rgba[i..i + 4].try_into().unwrap()
    }
    fn changed(&self, other: &Shot, [x, y, w, h]: [f32; 4]) -> Option<[f32; 4]> {
        const AROUND: f32 = 4.0;
        let edge = |v: f32, most: u32| (v * self.scale).round().clamp(0.0, most as f32) as u32;
        let (l, t, r, b) = (edge(x - AROUND, self.width), edge(y - AROUND, self.height), edge(x + w + AROUND, self.width), edge(y + h + AROUND, self.height));
        let by = |x, y| self.at(x, y).iter().zip(other.at(x, y)).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0);
        let rows: Vec<f32> = (t..b).map(|y| (l..r).map(|x| by(x, y)).max().unwrap_or(0).into()).collect();
        let columns: Vec<f32> = (l..r).map(|x| (t..b).map(|y| by(x, y)).max().unwrap_or(0).into()).collect();
        let most = rows.iter().copied().fold(0.0, f32::max);
        if most <= 8.0 { return None }
        let span = |all: &[f32], from: u32| {
            let (first, last) = (all.iter().position(|c| *c > most * 0.05)?, all.iter().rposition(|c| *c > most * 0.05)?);
            Some((from as f32 + first as f32 + 1.0 - all[first] / most, from as f32 + last as f32 + all[last] / most))
        };
        let ((left, right), (top, bottom)) = (span(&columns, l)?, span(&rows, t)?);
        Some([left, top, right, bottom])
    }
    pub fn save(&self, path: &std::path::Path) -> Result<(), String> {
        let png = rune::encode_png_rgba8(self.width, self.height, &self.rgba).map_err(|e| format!("{e:?}"))?;
        if let Some(dir) = path.parent() { std::fs::create_dir_all(dir).map_err(|e| e.to_string())? }
        std::fs::write(path, png).map_err(|e| e.to_string())
    }
}

pub struct Stage<S: 'static> { run: Runtime<Held<S>>, size: (f32, f32), scale: f32, gear: Option<Gear>, post: Option<Arc<Post<S>>> }

struct Gear { gpu: &'static Gpu, renderer: Renderer, target: Offscreen }

fn shared_gpu() -> Option<&'static Gpu> {
    static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
    GPU.get_or_init(Gpu::test_headless).as_ref()
}

impl<S: 'static> Stage<S> {
    pub fn new(state: S, size: (f32, f32), scale: f32, view: impl Fn(&S, &mut Ui<S>) -> Node<S> + 'static) -> Self {
        Self::with(Held { state: Shared::new(state), view: Rc::new(view), spot: Spot { name: "stage", screen: Screen { name: "stage".into(), x: 0.0, y: 0.0, width: size.0, height: size.1, scale } }, hub: None, body: Body::Plain, open: true, gone_at: None, measured: false, typing: Default::default(), tip: None }, None, size, scale)
    }
    pub fn shell(shell: Shell<S>, room: Room, scale: f32) -> Self {
        let size = room.size;
        let (held, post) = sim::build(shell, room, scale, false);
        Self::with(held, Some(post), size, scale)
    }
    fn with(held: Held<S>, post: Option<Arc<Post<S>>>, size: (f32, f32), scale: f32) -> Self {
        let mut run = Runtime::new(held, Held::draw, size, Env::new(true, scale));
        run.frame(0.0);
        run.update(|h, tx| h.focus_first(tx));
        let mut stage = Self { run, size, scale, gear: None, post };
        stage.settle();
        stage
    }
    pub fn state(&self) -> &S { self.run.state.state.get() }
    pub fn change_now(&mut self, f: impl FnOnce(&mut S)) { self.run.update(|s, _| f(s.state.get_mut())) }
    pub fn change(&mut self, f: impl FnOnce(&mut S)) { self.run.update(|s, _| f(s.state.get_mut())); self.settle() }
    pub fn act(&mut self, f: impl FnOnce(&mut S, &mut Act) + 'static) { self.run.update(|h, tx| h.run(tx, f)); self.redraw() }
    pub fn redraw(&mut self) { self.run.invalidate(); self.settle() }
    pub fn step(&mut self, seconds: f64) -> bool { self.run.frame(seconds) }
    pub fn wait(&mut self, most: Duration, done: impl Fn(&S) -> bool) -> bool {
        let end = Instant::now() + most;
        loop {
            self.settle();
            if done(self.state()) { return true }
            if Instant::now() >= end { return false }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    pub fn open_named(&mut self, name: &str) -> bool {
        let Some(ask) = self.run.state.hub.as_ref().and_then(|h| h.known(name)) else { return false };
        self.run.update(|h, tx| h.run(tx, |_, act| act.ask(ask)));
        self.settle();
        true
    }
    pub fn settle(&mut self) {
        self.read_post();
        self.rest();
        for _ in 0..8 {
            let mut swept = false;
            self.run.update(|h, tx| swept = h.sweep(f64::INFINITY, tx));
            if !swept { break }
            self.rest();
        }
    }
    fn read_post(&mut self) { if let Some(post) = self.post.clone().filter(|p| p.any()) { self.run.update(|h, tx| { post.drain(h, tx); }) } }
    fn rest(&mut self) {
        self.run.frame(0.0);
        self.run.settle_all();
        for _ in 0..240 { if !self.run.frame(1.0 / 60.0) && self.still() { break } }
    }
    pub fn still(&self) -> bool { !self.run.animating() }
    pub fn rect(&self, key: &str) -> Option<[f32; 4]> { self.run.presented(key).map(|(r, _)| r) }
    pub fn middle(&self, key: &str) -> Option<(f32, f32)> { self.run.find(key) }
    pub fn catches(&self, x: f32, y: f32) -> bool { self.run.hit_regions().iter().any(|[l, t, r, b]| (*l..*r).contains(&x) && (*t..*b).contains(&y)) }
    pub fn move_to(&mut self, x: f32, y: f32) { self.run.pointer_move(x, y); self.settle() }
    pub fn hold(&mut self, x: f32, y: f32) { self.run.pointer_down(x, y); self.settle() }
    pub fn release(&mut self, x: f32, y: f32) { self.run.pointer_up(x, y); self.settle() }
    pub fn right(&mut self, x: f32, y: f32) { self.run.secondary_down(x, y); self.run.secondary_up(x, y); self.settle() }
    pub fn middle_click(&mut self, x: f32, y: f32) { self.run.button_down(x, y, PointerButton::Middle); self.run.button_up(x, y, PointerButton::Middle); self.settle() }
    pub fn press(&mut self, key: &str) { self.run.click(key); self.settle() }
    pub fn press_name(&mut self, role: &str, name: &str) { self.run.click_by_role(role, name); self.settle() }
    pub fn wheel(&mut self, x: f32, y: f32, by: f32) { self.run.wheel_event(rune::WheelEvent::new(0.0, by).at(x, y).precise(true)); self.settle() }
    pub fn notch(&mut self, x: f32, y: f32, by: f32) {
        self.run.wheel_event(rune::WheelEvent::new(0.0, by).at(x, y).precise(false).notch(true));
        self.settle()
    }
    pub fn under(&self, x: f32, y: f32) -> Vec<String> { self.run.elements_at(x, y).iter().map(|p| p.path().to_string()).collect() }
    pub fn focused(&self) -> Option<&str> { self.run.presented_focus_key() }
    pub fn key(&mut self, key: Key) { self.key_only(key); self.settle() }
    pub fn key_only(&mut self, key: Key) { self.stroke(key, Mods::default()) }
    pub fn ctrl(&mut self, letter: char) { self.stroke(Key::Command(letter), Mods { ctrl: true, cmd: true, ..Mods::default() }); self.settle() }
    pub fn lift(&mut self, on: bool) { self.run.update(|h, tx| h.held(Mods { logo: on, ..Mods::default() }, tx)); self.redraw() }
    pub fn press_at(&mut self, x: f32, y: f32) { self.hold(x, y); self.release(x, y) }
    pub fn is_open(&self, name: &str) -> bool { self.run.state.hub.as_ref().is_some_and(|h| h.is_open(name)) }
    fn stroke(&mut self, key: Key, mods: Mods) {
        let event = KeyEvent { key, mods };
        let front = |h: &Held<S>| h.hub.as_ref().and_then(|hub| hub.front(h.state.get()));
        let before = front(&self.run.state);
        self.run.key(event.clone());
        if before.is_some() && front(&self.run.state) == before { self.run.update(|h, tx| { typed(h, &event, tx); }) }
    }
    pub fn type_text(&mut self, text: &str) { for c in text.chars() { self.key(Key::Text(c.to_string())) } }
    pub fn overflow(&self) -> Vec<String> { self.run.overflow_warnings().iter().map(|w| format!("{w:?}")).collect() }

    pub fn surfaces(&self) -> Vec<&'static str> { self.run.state.hub.as_ref().map_or_else(Vec::new, |h| h.names()) }
    pub fn idle_draws(&mut self, seconds: f64) -> u32 { (0..(seconds * 60.0) as u32).filter(|_| self.run.frame(1.0 / 60.0)).count() as u32 }
    pub fn frame_ms(&mut self) -> Option<f64> { self.frame_times(15) }
    pub fn software(&self) -> bool { self.gear.as_ref().is_some_and(|g| rune::gpu::fallback::is_software_adapter(&g.gpu.adapter.get_info())) }
    fn frame_times(&mut self, times: usize) -> Option<f64> {
        self.shot()?;
        let mut all: Vec<f64> = (0..times).map(|_| {
            let from = Instant::now();
            self.again();
            let Gear { gpu, renderer, target } = self.gear.as_mut().unwrap();
            renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, target, &mut self.run);
            target.read(&gpu.device);
            let drawn = from.elapsed();
            target.read(&gpu.device);
            drawn.saturating_sub(from.elapsed() - drawn).as_secs_f64() * 1000.0
        }).collect();
        all.sort_by(f64::total_cmp);
        Some(all[times / 2])
    }
    pub fn layers(&mut self) -> Option<f32> {
        self.shot()?;
        let kept = self.gear.as_ref()?.renderer.layer_surface_pools().total().allocated_bytes;
        Some(kept as f32 / (self.size.0 * self.size.1 * self.scale * self.scale * 4.0))
    }
    fn again(&mut self) { self.run.invalidate(); self.run.frame(0.0); }
    pub fn blame(&mut self, watch: Duration) -> Option<Vec<Cost>> {
        const BUILDS: usize = 20;
        const CYCLE: usize = 1000;
        blame::start();
        self.redraw();
        self.watch(watch);
        let (mut build, mut draw) = (vec![], vec![]);
        for name in std::iter::once(None).chain(self.surfaces().into_iter().map(Some)) {
            if let Some(name) = name { self.open_named(name); }
            self.again();
            blame::nest(&self.run.frame_damage().rebuilt);
            blame::clear_time();
            for _ in 0..BUILDS { self.again() }
            let times = blame::times();
            let whole = self.frame_times(9)?;
            self.settle();
            let moves = self.idle_draws(0.5);
            for row in build.len()..blame::rows() {
                build.push(times[row] / BUILDS as f64);
                if blame::is_merged(row) { draw.push(0.0); continue }
                blame::hide(Some(row));
                draw.push(whole - self.frame_times(5)?);
                let still = moves > 0 && { self.settle(); self.idle_draws(0.5) == 0 };
                blame::hide(None);
                if still { blame::moved(row, (f64::from(moves) * 2.0 * watch.as_secs_f64()) as u32) }
            }
        }
        blame::count_memory();
        let before = self.least_kept(CYCLE);
        let kept = self.least_kept(CYCLE);
        let grows: Vec<i64> = kept.iter().zip(&before).map(|(a, b)| (a - b) / CYCLE as i64).collect();
        let out = blame::costs(&build, &draw, &kept, &grows);
        blame::stop();
        Some(out)
    }
    pub fn askew(&mut self) -> Option<Vec<Askew>> {
        level::start();
        self.redraw();
        let mut out: Vec<Askew> = vec![];
        for name in std::iter::once(None).chain(self.surfaces().into_iter().map(Some)) {
            if let Some(name) = name { self.open_named(name); }
            self.again();
            let paths = self.run.frame_damage().rebuilt.to_vec();
            let whole = self.shot()?;
            let mut leaves = vec![];
            for key in level::leaves(&paths) {
                let Some(room) = self.rect(&key) else { continue };
                level::ghost(Some(key.clone()));
                self.again();
                let without = self.shot()?;
                if let Some(ink) = whole.changed(&without, room) { leaves.push(Leaf { key, ink }) }
            }
            level::ghost(None);
            self.again();
            for a in level::judge(&paths, &leaves, |k| self.rect(k), self.scale) { if out.iter().all(|o| o.part != a.part) { out.push(a) } }
        }
        level::stop();
        self.redraw();
        Some(out)
    }
    fn least_kept(&mut self, draws: usize) -> Vec<i64> {
        let mut least: Vec<i64> = vec![];
        for _ in 0..draws / 10 {
            for _ in 0..10 { self.again() }
            let now = blame::kept();
            least = if least.is_empty() { now } else { least.iter().zip(now).map(|(a, b)| *a.min(&b)).collect() };
        }
        least
    }
    fn watch(&mut self, time: Duration) {
        let end = Instant::now() + time;
        let mut seen = self.run.frame_damage().commit;
        while Instant::now() < end {
            self.read_post();
            self.run.frame(1.0 / 60.0);
            let now = self.run.frame_damage();
            if now.commit != seen { seen = now.commit; blame::painted(&now.repainted) }
            std::thread::sleep(Duration::from_millis(16));
        }
    }
    pub fn shot(&mut self) -> Option<Shot> {
        let (width, height) = ((self.size.0 * self.scale).round() as u32, (self.size.1 * self.scale).round() as u32);
        if self.gear.is_none() {
            let gpu = shared_gpu()?;
            self.gear = Some(Gear { renderer: Renderer::new(&gpu.device, OFFSCREEN_FORMAT), target: Offscreen::new(&gpu.device, width, height), gpu });
        }
        let Gear { gpu, renderer, target } = self.gear.as_mut()?;
        renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, target, &mut self.run);
        Some(Shot { width, height, scale: self.scale, rgba: target.read(&gpu.device) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_on_its_own_surface_follows_a_drag_with_super() {
        let mut s = Stage::with(Held { state: Shared::new(()), view: Rc::new(|_: &(), _: &mut crate::Ui<()>| Node::new(rune::el().w(100.0).h(40.0))), spot: Spot { name: "stage", screen: Screen { name: "stage".into(), x: 0.0, y: 0.0, width: 800.0, height: 600.0, scale: 1.0 } }, hub: None, body: Body::Seated { motion: crate::motion::NONE, framed: false }, open: true, gone_at: None, measured: false, typing: Default::default(), tip: None }, None, (800.0, 600.0), 1.0);
        let [x, y, ..] = s.rect("surface-frame").unwrap();
        s.lift(true);
        s.hold(x + 30.0, y + 10.0);
        s.lift(false);
        s.lift(true);
        s.move_to(x + 130.0, y + 60.0);
        s.lift(false);
        assert_eq!(s.rect("surface-frame").map(|r| (r[0], r[1])), Some((x + 100.0, y + 50.0)));
        s.release(x + 130.0, y + 60.0);
    }
}
