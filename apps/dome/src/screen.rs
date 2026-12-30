use crate::{Dome, Lupa, hands::{Hands, hold}, look::*, view::{BAR, segments}};
#[cfg(target_os = "macos")]
use crate::decode::Decoder;
#[cfg(not(target_os = "macos"))]
use crate::see::Decoder;
use dome_remote::{clip::Clip, net::Inbox, rights::Right};
use iroh::endpoint::{Connection, RecvStream};
use rune::{El, Tx, NativeSurface, SurfaceFit, col, el, row};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering}}, time::{Duration, Instant}};
use tokio::sync::mpsc::unbounded_channel;

const HEAD: usize = 4 << 10;
const WAITING: usize = 64;
const LONGEST_WAIT: f64 = 150_000.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seen { pub pictures: u64, pub bytes: u64, pub delay: f64, pub good: u64, pub broken: bool }

#[derive(Clone, Default)]
pub struct Eye { pub surface: NativeSurface, pub run: Arc<AtomicU64>, pub seen: Arc<Mutex<Seen>>, pub sound: Arc<AtomicU32>, pub calm: Arc<AtomicBool>, pub ear: Arc<Mutex<crate::sound::Ear>>, pub clip: Arc<Mutex<Option<Clip>>> }

#[derive(Clone, Debug, Deserialize)]
pub struct Head { pub n: u64, pub key: bool, pub len: usize, #[serde(default)] pub run: u64, #[serde(default)] pub took: u64, #[serde(default)] pub at: i64, #[serde(default)] pub h264: bool }

pub struct Order<T> { last: u64, waiting: BTreeMap<u64, (bool, T)> }

impl<T> Default for Order<T> { fn default() -> Self { Order { last: 0, waiting: BTreeMap::new() } } }

impl<T> Order<T> {
    pub fn take(&mut self, n: u64, key: bool, what: T) -> Vec<T> {
        if n <= self.last { return vec![] }
        self.waiting.insert(n, (key, what));
        if let Some(k) = self.waiting.iter().rev().find(|w| w.1.0).map(|w| *w.0).filter(|k| *k > self.last + 1) { self.waiting.retain(|n, _| *n >= k); self.last = k - 1 }
        while self.waiting.len() > WAITING { self.waiting.pop_first(); }
        let mut out = vec![];
        while let Some((_, w)) = self.waiting.remove(&(self.last + 1)) { self.last += 1; out.push(w) }
        out
    }
}

async fn read(r: RecvStream, eye: &Eye) -> anyhow::Result<Option<(Head, Vec<u8>)>> {
    let mut inbox = Inbox::new(r, HEAD);
    let v = inbox.next().await?.unwrap_or_default();
    if let Some(c) = v.get("clip") {
        let new = Clip::read(c, &mut inbox).await?;
        *eye.clip.lock().unwrap_or_else(|e| e.into_inner()) = Some(new);
        return Ok(None);
    }
    let head: Head = serde_json::from_value(v)?;
    anyhow::ensure!(head.len <= dome_remote::screen::BIGGEST, "too big");
    let body = inbox.bytes(head.len).await?;
    Ok(Some((head, body)))
}

pub async fn watch(line: Connection, eye: Eye, wake: Arc<dyn Fn() + Send + Sync>) {
    let (tx, mut rx) = unbounded_channel();
    let (from, mine, up) = (line.clone(), eye.clone(), wake.clone());
    let hear = async move { while let Ok(r) = from.accept_uni().await { let (tx, eye, up) = (tx.clone(), mine.clone(), up.clone()); tokio::spawn(async move { match read(r, &eye).await { Ok(Some(p)) => { let _ = tx.send((p, Instant::now())); } Ok(None) => up(), Err(_) => {} } }); } };
    let show = async {
        let (mut run, mut order, mut decoder) = (0, Order::default(), Decoder::new(eye.surface.clone()));
        while let Some(((head, body), at)) = rx.recv().await {
            let now = eye.run.load(Ordering::Relaxed);
            if head.run != now { continue }
            if run != now { (run, order, decoder) = (now, Order::default(), Decoder::new(eye.surface.clone())) }
            let trip = line.paths().iter().find(|p| p.is_selected()).map_or(Duration::ZERO, |p| p.rtt());
            for (body, took, made, at, h264) in order.take(head.n, head.key, (body, head.took, head.at, at, head.h264)) {
                { let mut ear = eye.ear.lock().unwrap_or_else(|e| e.into_inner()); let lag = crate::sound::now() - made as f64 - at.elapsed().as_secs_f64() * 1e6; ear.ready = Some(ear.ready.filter(|p| (p - lag).abs() < 1e6).map_or(lag, |p| p * 0.95 + lag * 0.05)); }
                let sound = eye.calm.load(Ordering::Relaxed).then(|| eye.ear.lock().unwrap_or_else(|e| e.into_inner()).earliest()).flatten();
                if let Some(late) = sound { let wait = made as f64 + late - crate::sound::now(); if wait > 1000.0 { tokio::time::sleep(Duration::from_micros(wait.min(LONGEST_WAIT) as u64)).await } }
                let bad = decoder.show(&body, h264).is_err();
                { let mut ear = eye.ear.lock().unwrap_or_else(|e| e.into_inner()); let lag = crate::sound::now() - made as f64; ear.picture = Some(ear.picture.filter(|p| (p - lag).abs() < 1e6).map_or(lag, |p| p * 0.95 + lag * 0.05)); }
                let mut seen = eye.seen.lock().unwrap_or_else(|e| e.into_inner());
                seen.pictures += 1;
                seen.bytes += body.len() as u64;
                let delay = took as f64 / 1000.0 + trip.as_secs_f64() * 500.0 + at.elapsed().as_secs_f64() * 1000.0;
                seen.delay = if seen.delay == 0.0 { delay } else { seen.delay * 0.9 + delay * 0.1 };
                seen.good += u64::from(!bad);
                seen.broken = bad;
                drop(seen);
                if bad { wake() }
            }
        }
    };
    tokio::join!(hear, show);
}

pub const MODES: [(&str, u64, u64, u64, bool); 3] = [("Sharp", 2560, 1440, 60, true), ("Fast", 1920, 1080, 120, false), ("Smooth", 1280, 720, 240, false)];

#[derive(Default)]
pub struct Screen { pub older: bool, pub pointer: Option<[f32; 2]>, pub hidden: bool, pub hide_want: u64, pub hands: Hands, pub eye: Eye, pub mode: Option<usize>, pub on: bool, pub size: [u32; 2], pub names: Vec<String>, pub output: String, pub trouble: String, pub mute: bool, pub speaker: Option<rune::AudioOutput>, pub sound_trouble: String, pub clip: bool, pub clip_on: bool, pub clip_mark: u64, top: bool, pub exact: bool, look: [f32; 2], room: [f32; 2], scale: f32, last: Seen, looked: f64, pub rate: [f64; 2] }

impl Lupa {
    pub fn show_screen(&mut self) {
        let (_, mut w, mut h, fps, sharp) = MODES[self.screen.mode.unwrap_or(1)];
        if self.screen.exact { (w, h) = (0, 0) }
        let run = self.screen.eye.run.fetch_add(1, Ordering::Relaxed) + 1;
        *self.screen.eye.seen.lock().unwrap_or_else(|e| e.into_inner()) = Seen::default();
        (self.screen.on, self.screen.last, self.screen.rate) = (true, Seen::default(), [0.0; 2]);
        self.screen.trouble.clear();
        self.screen.pointer = None;
        let window = self.window();
        self.say(json!({"screen": {"run": run, "window": window, "output": self.screen.output, "width": w, "height": h, "fps": fps, "sharp": sharp, "h264": self.screen.older}}));
    }

    pub fn hide_screen(&mut self) { if std::mem::take(&mut self.screen.on) { self.control(false); self.screen.eye.run.fetch_add(1, Ordering::Relaxed); self.say(json!({"screen": null})) } }

    fn window(&self) -> [u64; 2] { self.screen.room.map(|side| (side * self.screen.scale) as u64) }

    pub fn cover(&mut self, on: bool) {
        let [w, h] = self.window();
        self.screen.hide_want = self.call("hide", json!({"on": on, "width": w, "height": h}));
    }

    pub fn told_cover(&mut self, n: u64, a: &Value) -> bool {
        if n != self.screen.hide_want || n == 0 { return false }
        match a["error"].as_str() {
            Some(why) => self.screen.hands.trouble = if why.contains("NoSeat") { "To hide its screen, that computer needs dome-seat installed once.".into() } else { format!("The screen can't be hidden: {why}") },
            None => match a["ok"]["output"].as_str() { Some(name) => { self.screen.hidden = true; self.watch_other(name) } None => self.uncovered() },
        }
        true
    }

    pub fn uncovered(&mut self) { self.screen.hidden = false; self.watch_other("") }

    fn watch_other(&mut self, output: &str) {
        let hands = self.screen.hands.on;
        self.control(false);
        self.screen.output = output.into();
        if self.screen.on { self.show_screen() }
        self.control(hands);
    }

    pub fn told_screen(&mut self, v: &Value) {
        if let Some(why) = v["trouble"].as_str() { self.screen.trouble = why.into(); return }
        self.screen.trouble.clear();
        self.screen.size = ["w", "h"].map(|k| v[k].as_u64().unwrap_or(0) as u32);
        if let Some(name) = v["output"].as_str() { self.screen.output = name.into() }
        self.screen.names = serde_json::from_value(v["names"].clone()).unwrap_or_default();
    }

    fn near_top(&mut self, y: f32) -> bool { let top = y < if self.screen.top { BAR } else { 3.0 }; std::mem::replace(&mut self.screen.top, top) != top }

    pub fn moved(&mut self, e: [f32; 4]) -> bool {
        let top = if self.screen.exact { slide(self.screen.room[1], e[3], self.screen.look[1]) } else { 0.0 };
        self.near_top(e[1] + top) | self.pan(e)
    }

    fn pan(&mut self, e: [f32; 4]) -> bool {
        let s = &mut self.screen;
        if !s.exact { return false }
        let at = |i: usize| ((e[i] + slide(s.room[i], e[i + 2], s.look[i])) / s.room[i].max(1.0)).clamp(0.0, 1.0);
        let look = [at(0), at(1)];
        let moves = (0..2).any(|i| slide(s.room[i], e[i + 2], look[i]) != slide(s.room[i], e[i + 2], s.look[i]));
        s.look = look;
        moves
    }

    pub fn look_screen(&mut self, time: f64) -> bool {
        self.screen.eye.calm.store(!self.screen.hands.on && self.screen.speaker.is_some(), Ordering::Relaxed);
        let now = *self.screen.eye.seen.lock().unwrap_or_else(|e| e.into_inner());
        if now.broken {
            if now.good == 0 && self.screen.older {
                self.screen.eye.seen.lock().unwrap_or_else(|e| e.into_inner()).broken = false;
                self.screen.trouble = "This computer can't show the picture.".into();
                return true;
            }
            self.screen.older |= now.good == 0;
            self.show_screen();
            return true;
        }
        let s = &mut self.screen;
        let past = time - s.looked;
        if past < 0.98 { return false }
        let rate = [(now.pictures - s.last.pictures.min(now.pictures)) as f64 / past, (now.bytes - s.last.bytes.min(now.bytes)) as f64 * 8e-6 / past];
        (s.last, s.looked) = (now, time);
        std::mem::replace(&mut s.rate, rate) != rate
    }
}

fn picture(v: &Screen) -> El {
    let measured = |e: El| e.on_layout_tx(|s: &mut Dome, [_, _, w, h]: [f32; 4], tx: &mut Tx| (s.screen.room, s.screen.scale) = ([w, h], tx.scale()));
    let seen = el().key("picture").role("img").label("Screen of the other computer").native_surface(&v.eye.surface, SurfaceFit::Fit);
    if !v.exact || v.size[0] == 0 {
        let all = measured(col().key("window").w_full().h(0.0).grow(1.0).clip_rounded(0.0)).child(hold(seen.w_full().h_full(), v));
        let [x, y, w, h] = fitted(v.room, v.size);
        return pointed(all, v, [x, y, w, h]);
    }
    let [w, h] = v.size.map(|n| n as f32 / v.scale.max(1.0));
    let [x, y] = v.look;
    let seen = hold(seen.w(w).h(h).absolute(slide(v.room[0], w, x), slide(v.room[1], h, y)), v);
    let all = measured(col().key("window").w_full().h(0.0).grow(1.0).clip_rounded(0.0)).child(seen);
    pointed(all, v, [slide(v.room[0], w, x), slide(v.room[1], h, y), w, h])
}

fn fitted(room: [f32; 2], size: [u32; 2]) -> [f32; 4] {
    let [w, h] = size.map(|n| n.max(1) as f32);
    let by = (room[0] / w).min(room[1] / h);
    [(room[0] - w * by) / 2.0, (room[1] - h * by) / 2.0, w * by, h * by]
}

/// The other computer's pointer, while only watching. With the controls it is this one's own.
fn pointed(all: El, v: &Screen, [x, y, w, h]: [f32; 4]) -> El {
    match v.pointer.filter(|_| !v.hands.on && v.size[0] > 0) {
        Some([at, down]) => all.child(crate::look::pointer().absolute(x + at * w, y + down * h)),
        None => all,
    }
}

/// Where a side of the picture starts, so that moving over the window shows all of it.
fn slide(room: f32, side: f32, at: f32) -> f32 { if side <= room { ((room - side) / 2.0).floor() } else { ((room - side) * at.clamp(0.0, 1.0)).round() } }

pub fn whole(s: &Dome, k: &Look) -> Option<El> {
    let v = &s.screen;
    if s.page() != crate::Page::Screen || !v.trouble.is_empty() || s.slow { return None }
    let all = col().key("whole").w_full().h_full().fill(rune::Color::srgb(0)).child(picture(v));
    let leave = full("leave-full", "Leave full screen", k.field, k.on, k).on_press(|s: &mut Dome, tx: &mut Tx| { s.screen.top = false; tx.set_full_screen(false) });
    Some(if v.top { all.child(row().w_full().h(BAR).absolute(0.0, 0.0).center().child(leave)) } else { all })
}

pub fn screen(s: &Dome, k: &Look) -> El {
    let v = &s.screen;
    let delay = v.eye.seen.lock().unwrap_or_else(|e| e.into_inner()).delay;
    let note = if s.slow { String::new() } else if v.rate[0] > 0.0 { format!("{:.0} ms, {:.0} pictures a second, {:.1} Mbit/s, direct", delay, v.rate[0], v.rate[1]) } else { "Nothing moves".into() };
    let mut bar = row().key("screen-bar").w_full().gap(PAD).flex_wrap().center_y().px(PAD)
        .child(row().radius(PAD).fill(k.field).child(segments("mode", "Picture", MODES.iter().map(|m| m.0).collect(), v.mode.unwrap_or(1), k, Dome::choose_mode)));
    if v.names.len() > 1 {
        for name in &v.names {
            let (one, on) = (name.clone(), *name == v.output);
            bar = bar.child(if on { full(name, name, k.field, k.on, k) } else { quiet(name, name, k.ink, k) }.on_press(move |s: &mut Dome| { s.control(false); s.screen.output = one.clone(); s.show_screen() }));
        }
    }
    if s.rights.has(Right::Input) && !s.slow && v.trouble.is_empty() {
        let on = v.hands.on;
        bar = bar.child(if on { full("control", "Stop control", k.field, k.on, k) } else { quiet("control", "Control", k.ink, k) }.on_press(move |s: &mut Dome, tx: &mut Tx| { s.control(!on); if !on { tx.focus_when_shown("picture", false) } }));
        if on && cfg!(target_os = "macos") { bar = bar.child(row().radius(PAD).fill(k.field).child(segments("command", "The Command key is", vec!["⌘ is Ctrl", "⌘ is Super"], v.hands.command as usize, k, Dome::choose_command))) }
    }
    if s.rights.has(Right::Hide) && !s.slow && v.trouble.is_empty() {
        let on = v.hidden;
        bar = bar.child(if on { full("hide", "Show its screen", k.field, k.on, k) } else { quiet("hide", "Hide its screen", k.ink, k) }.on_press(move |s: &mut Dome| s.cover(!on)));
    }
    if s.rights.has(Right::Sound) && !s.slow {
        let on = !v.mute && v.sound_trouble.is_empty();
        bar = bar.child(quiet("sound", if on { "Mute" } else { "Turn sound on" }, k.ink, k).on_press(move |s: &mut Dome| s.choose_sound(!on)));
    }
    if s.rights.has(Right::Clipboard) {
        let on = v.clip;
        bar = bar.child(if on { full("clipboard", "Stop sharing the clipboard", k.field, k.on, k) } else { quiet("clipboard", "Share the clipboard", k.ink, k) }.on_press(move |s: &mut Dome| s.choose_clip(!on)));
    }
    if !v.sound_trouble.is_empty() { bar = bar.child(words(v.sound_trouble.as_str(), SMALL, k.ink).truncate()) }
    if !v.hands.trouble.is_empty() { bar = bar.child(words(v.hands.trouble.as_str(), SMALL, k.ink).truncate()) }
    if v.trouble.is_empty() && !s.slow {
        let on = v.exact;
        bar = bar.child(if on { full("exact", "Fit to the window", k.field, k.on, k) } else { quiet("exact", "Real size", k.ink, k) }.on_press(move |s: &mut Dome| { s.screen.exact = !on; s.show_screen() }));
    }
    if v.trouble.is_empty() && !s.slow { bar = bar.child(quiet("full", "Full screen", k.ink, k).on_press(|_: &mut Dome, tx: &mut Tx| tx.set_full_screen(true))) }
    bar = bar.child(el().grow(1.0)).child(words(note, SMALL, k.ink.alpha(0.74)).truncate());
    let picture = if s.slow { col().w_full().grow(1.0).center().child(words("Slow connection. The picture is paused until both computers reach each other directly.", BODY, k.ink).wrap()) }
        else if v.trouble.is_empty() { picture(v) }
        else { col().w_full().grow(1.0).center().gap(PAD).child(words(v.trouble.as_str(), BODY, k.ink).wrap()).child(quiet("again", "Try again", k.ink, k).on_press(|s: &mut Dome| s.show_screen())) };
    col().key("screen").w_full().h_full().pt(BAR + GAP).gap(GAP).child(bar).child(picture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_figures_are_drawn_when_they_change() {
        let mut l = Lupa::default();
        l.screen.looked = 5.0;
        let mut look = |pictures, time| { *l.screen.eye.seen.lock().unwrap() = Seen { pictures, good: pictures, ..Seen::default() }; (l.look_screen(time), l.screen.rate[0]) };
        assert_eq!([look(0, 6.0), look(60, 7.0), look(120, 8.0), look(120, 8.99), look(120, 9.99)], [(false, 0.0), (true, 60.0), (false, 60.0), (true, 0.0), (false, 0.0)]);
    }

    #[test]
    fn a_picture_that_cannot_be_read_is_asked_for_in_the_older_form_once() {
        let mut s = crate::Lupa::default();
        let broken = |s: &crate::Lupa, good| *s.screen.eye.seen.lock().unwrap() = Seen { broken: true, good, ..Default::default() };
        s.screen.on = true;
        broken(&s, 9);
        s.look_screen(1.0);
        assert!(!s.screen.older && s.screen.trouble.is_empty(), "one bad picture among good ones is only asked for again");
        broken(&s, 0);
        s.look_screen(2.0);
        assert!(s.screen.older && s.screen.trouble.is_empty());
        broken(&s, 0);
        s.look_screen(3.0);
        assert!(!s.screen.trouble.is_empty() && !s.screen.eye.seen.lock().unwrap().broken);
    }

    #[cfg(target_os = "linux")]
    fn clock() -> f64 {
        #[repr(C)] struct Time { s: i64, n: i64 }
        unsafe extern "C" { fn clock_gettime(id: i32, t: *mut Time) -> i32; }
        let mut t = Time { s: 0, n: 0 };
        unsafe { clock_gettime(1, &mut t) };
        t.s as f64 * 1e3 + t.n as f64 / 1e6
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "needs DOME_LINK and DOME_AT, a link and the address of a Dome on this computer"]
    async fn a_slow_line_never_falls_behind() {
        use dome_remote::net::{self, Reach, put};
        let env = |k: &str, usual: &str| std::env::var(k).unwrap_or(usual.into());
        let (pc, code) = net::read_link(&env("DOME_LINK", "")).unwrap();
        let end = net::bind(iroh::SecretKey::generate(), &Reach::Near).await.unwrap();
        let line = end.connect(iroh::EndpointAddr::new(pc).with_ip_addr(env("DOME_AT", "").parse().unwrap()), net::ALPN).await.unwrap();
        let (mut w, r) = line.open_bi().await.unwrap();
        put(&mut w, &json!({"v": net::VERSION, "pair": {"code": code, "name": "slow line test"}})).await.unwrap();
        let mut inbox = Inbox::new(r, 16 << 20);
        let (tx, mut rx) = unbounded_channel();
        let (from, eye) = (line.clone(), Eye::default());
        let seen = eye.clone();
        tokio::spawn(async move { while let Ok(r) = from.accept_uni().await { let (tx, eye) = (tx.clone(), seen.clone()); tokio::spawn(async move { if let Ok(Some(p)) = read(r, &eye).await { let _ = tx.send(p); } }); } });
        let (mode, keys) = (MODES[env("DOME_MODE", "1").parse::<usize>().unwrap()], env("DOME_KEYS", "") == "1");
        let begun = clock();
        while keys && clock() - begun < 20e3 { if inbox.next().await.unwrap().is_some_and(|v| v["rights"]["preset"] == "full") { break } }
        put(&mut w, &json!({"screen": {"run": 1, "output": "", "width": mode.1, "height": mode.2, "fps": mode.3, "sharp": mode.4, "h264": env("DOME_OLDER", "") == "1"}})).await.unwrap();
        if keys { put(&mut w, &json!({"input": {"take": ""}})).await.unwrap() }
        let (mut order, mut decoder) = (Order::default(), Decoder::new(eye.surface.clone()));
        let (mut lags, mut bytes, mut took, mut echoes, mut pressed) = (vec![], 0, vec![], vec![], None::<f64>);
        let (length, begun) = (env("DOME_SECONDS", "60").parse::<f64>().unwrap() * 1e3, clock());
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        while clock() - begun < length {
            tokio::select! {
                Some((head, body)) = rx.recv() => for (made, spent, body) in order.take(head.n, head.key, (head.at, head.took, body)) {
                    decoder.show(&body, head.h264).unwrap();
                    if clock() - begun < 10e3 { continue }
                    bytes += body.len();
                    took.push(spent as f64 / 1e3);
                    lags.push(clock() - made as f64 / 1e3);
                    if pressed.is_some_and(|p| made as f64 / 1e3 > p) { echoes.push(clock() - pressed.take().unwrap()) }
                },
                v = inbox.next() => { let v = v.unwrap().unwrap(); if let Some(s) = v.get("screen").or(v.get("input")) { println!("{s}") } },
                _ = tick.tick() => {
                    put(&mut w, &json!({"ping": true})).await.unwrap();
                    if keys && clock() - begun > 10e3 { pressed = Some(clock()); for down in [true, false] { put(&mut w, &json!({"input": {"key": [30, down]}})).await.unwrap() } }
                }
            }
        }
        let at = |v: &mut Vec<f64>, part: f64| { v.sort_by(f64::total_cmp); v.get((v.len() as f64 * part) as usize).or(v.last()).copied().unwrap_or(f64::NAN) };
        println!("{} pictures, {:.1} a second, {:.2} Mbit/s", lags.len(), lags.len() as f64 * 1e3 / (length - 10e3), bytes as f64 * 8e-3 / (length - 10e3));
        for (what, v) in [("behind", &mut lags), ("made in", &mut took), ("key to picture", &mut echoes)] { println!("{what} ms: half {:.1}, 99% {:.1}, 99.9% {:.1}, most {:.1}, of {}", at(v, 0.5), at(v, 0.99), at(v, 0.999), at(v, 1.0), v.len()) }
        line.close(0u32.into(), b"");
        end.close().await;
    }

    #[test]
    fn hiding_moves_the_picture_to_the_other_monitor_and_back() {
        let mut s = crate::Lupa::default();
        s.screen.on = true;
        s.cover(true);
        let n = s.screen.hide_want;
        assert!(s.told_cover(n, &json!({"n": n, "ok": {"output": "DOME"}})));
        assert!(s.screen.hidden && s.screen.output == "DOME");
        s.uncovered();
        assert!(!s.screen.hidden && s.screen.output.is_empty());
        s.cover(true);
        let n = s.screen.hide_want;
        assert!(s.told_cover(n, &json!({"n": n, "error": "NoSeat"})));
        assert!(!s.screen.hidden && s.screen.hands.trouble.contains("dome-seat"));
        assert!(!s.told_cover(n + 1, &json!({"n": n + 1})));
    }

    #[test]
    fn the_other_pointer_lies_on_the_picture_and_not_on_its_borders() {
        assert_eq!(fitted([1000.0, 1000.0], [1920, 960]).map(f32::round), [0.0, 250.0, 1000.0, 500.0]);
        assert_eq!(fitted([1000.0, 250.0], [1920, 960]).map(f32::round), [250.0, 0.0, 500.0, 250.0]);
    }

    #[test]
    fn the_monitor_on_show_is_the_one_that_is_controlled() {
        let mut s = crate::Lupa::default();
        s.told_screen(&json!({"w": 4, "h": 4, "output": "DP-2", "names": ["DP-1", "DP-2"]}));
        assert_eq!(s.screen.output, "DP-2");
    }

    #[test]
    fn at_real_size_the_edges_of_the_window_show_the_edges_of_the_picture() {
        assert_eq!([0.0, 0.5, 1.0].map(|at| slide(1000.0, 2560.0, at)), [0.0, -780.0, -1560.0]);
        assert_eq!(slide(1000.0, 800.0, 0.9), 100.0);
    }

    #[test]
    fn pictures_are_shown_in_order_and_a_key_skips_what_was_lost() {
        let mut o = Order::default();
        assert_eq!(o.take(1, true, 1), [1]);
        assert!(o.take(3, false, 3).is_empty());
        assert_eq!(o.take(2, false, 2), [2, 3]);
        assert!(o.take(2, false, 2).is_empty());
        assert!(o.take(5, false, 5).is_empty());
        assert!(o.take(8, false, 8).is_empty());
        assert_eq!(o.take(7, true, 7), [7, 8]);
        assert!(o.take(4, false, 4).is_empty());
    }
}
