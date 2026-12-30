use crate::{Dome, Lupa, look::*, pages::{RED, card, scrolled}, view::{faint, segments}};
use dome_remote::rights::Right;
use rune::{Color, El, LineCap, Shape, TextEdit, canvas_with, col, el, row, text_input};
use serde::Deserialize;
use serde_json::{Value, json};

pub const SORTS: [(&str, &str); 4] = [("cpu", "Processor"), ("memory", "Memory"), ("gpu", "Graphics"), ("disk", "Disk")];
const GRACE: f64 = 4.0;

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Point { pub cpu: f64, pub memory: f64, pub gpu: f64, pub disk: f64, pub down: f64, pub up: f64 }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Task { pub pid: u64, pub started: u64, pub name: String, pub cpu: f64, pub memory: u64, pub gpu: u64, pub disk: f64, pub count: u32 }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Card { pub name: String, pub pct: f64, pub used: u64, pub total: u64, pub celsius: Option<f64>, pub watts: Option<f64> }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Disk { pub path: String, pub used: u64, pub total: u64 }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Load { pub top: String, pub now: Point, pub celsius: Option<f64>, pub used: u64, pub total: u64, pub card: Option<Card>, pub disks: Vec<Disk>, pub history: Vec<Point>, pub count: usize, pub apps: Vec<Task>, pub inside: Vec<Task> }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ending { Sure, Asked(f64), Stuck }

#[derive(Default)]
pub struct Home { pub load: Option<Load>, pub said: String, pub sort: usize, pub query: TextEdit, pub open: u64, pub ending: Option<(u64, u64, Ending)>, want: u64, end: u64 }

impl Lupa {
    pub fn look_home(&mut self, time: f64) {
        let h = &self.home;
        let args = json!({"sort": SORTS[h.sort].0, "query": h.query.text.trim(), "open": h.open});
        self.home.want = self.call("resources", args);
        if let Some((pid, started, Ending::Asked(at))) = self.home.ending {
            let there = self.home.load.iter().flat_map(|l| l.apps.iter().chain(&l.inside)).any(|t| (t.pid, t.started) == (pid, started));
            if !there { self.home.ending = None } else if time - at > GRACE { self.home.ending = Some((pid, started, Ending::Stuck)) }
        }
    }

    pub fn end(&mut self, t: &Task, time: f64) {
        let force = match self.home.ending {
            Some((p, s, Ending::Sure)) if (p, s) == (t.pid, t.started) => false,
            Some((p, s, Ending::Stuck)) if (p, s) == (t.pid, t.started) => true,
            _ => { self.home.ending = Some((t.pid, t.started, Ending::Sure)); return }
        };
        self.home.end = self.call("end", json!({"pid": t.pid, "started": t.started, "force": force}));
        self.home.ending = Some((t.pid, t.started, Ending::Asked(time)));
    }

    pub fn told_home(&mut self, n: u64, a: &Value) -> bool {
        let why = a["error"].as_str().unwrap_or("");
        if n == self.home.want {
            self.home.said = why.into();
            if let Ok(l) = serde_json::from_value(a["ok"].clone()) { self.home.load = Some(l) }
        } else if n == self.home.end && n > 0 {
            if !why.is_empty() { self.home.ending = None; self.home.said = if why.contains("NotYours") { "That process belongs to the system, so it can't be ended from here.".into() } else { "That process is already gone.".into() } }
        } else { return false }
        true
    }
}

pub fn size(n: f64) -> String {
    let (by, unit) = match n { n if n < 1e6 => (1e3, "KB"), n if n < 1e9 => (1e6, "MB"), n if n < 1e12 => (1e9, "GB"), _ => (1e12, "TB") };
    let v = n / by;
    if v < 10.0 && by > 1e3 { format!("{v:.1} {unit}") } else { format!("{v:.0} {unit}") }
}

fn spark(all: Vec<f64>, most: f64, ink: Color) -> El {
    canvas_with(move |[w, h], _| {
        if all.len() < 2 { return Shape::new() }
        let first = 60 - all.len().min(60);
        let line: Vec<[f32; 2]> = all.iter().enumerate().map(|(i, v)| [1.0 + (w - 2.0) * (first + i) as f32 / 59.0, 1.0 + (h - 2.0) * (1.0 - (v / most.max(1.0)).clamp(0.0, 1.0) as f32)]).collect();
        let mut under = line.clone();
        under.extend([[w - 1.0, h], [line[0][0], h]]);
        Shape::new().fill(under, ink.alpha(0.16)).stroke_with(line, false, 2.0, LineCap::Round, ink)
    }).w_full().h(48.0)
}

fn tile(key: &str, k: &Look, name: &str, big: String, note: String, art: El) -> El {
    card(key, k).w(0.0).min_w(280.0).grow(1.0).gap(GAP).label(format!("{name}, {big}, {note}"))
        .child(row().w_full().gap(GAP).items_baseline().child(words(name, TITLE, k.on).truncate().grow(1.0).min_w(0.0)).child(words(big, TITLE, k.on)))
        .child(art).child(words(note, SMALL, k.on.alpha(0.74)).truncate())
}

fn full_bar(part: f64, k: &Look) -> El {
    row().w_full().h(4.0).radius(2.0).fill(k.on.alpha(0.10)).child(el().h(4.0).w_frac(part.clamp(0.01, 1.0) as f32).radius(2.0).fill(if part > 0.9 { Color::srgb(RED) } else { k.spot }))
}

fn value(t: &Task, sort: usize) -> String {
    match sort { 0 => format!("{:.1}%", t.cpu), 1 => size(t.memory as f64), 2 => if t.gpu == 0 { "0".into() } else { size(t.gpu as f64) }, _ => format!("{}/s", size(t.disk)) }
}

fn stop(s: &Dome, k: &Look, t: &Task) -> El {
    let now = s.home.ending.filter(|e| (e.0, e.1) == (t.pid, t.started)).map(|e| e.2);
    let (key, one) = (format!("end-{}", t.pid), t.clone());
    let b = match now {
        None => quiet(&key, "End", k.on, k),
        Some(Ending::Sure) => button(&key, "End it?", Color::srgb(RED), Color::WHITE, k),
        Some(Ending::Asked(_)) => return row().h(32.0).center_y().child(words("Ending", SMALL, k.on.alpha(0.74))),
        Some(Ending::Stuck) => button(&key, "Force it to end?", Color::srgb(RED), Color::WHITE, k),
    };
    b.on_press(move |s: &mut Dome| { let time = s.time; s.end(&one, time) })
}

fn task(s: &Dome, k: &Look, t: &Task, inside: bool) -> El {
    let (open, pid) = (s.home.open == t.pid && !inside, t.pid);
    let name = if t.count > 1 { format!("{}, {} processes", t.name, t.count) } else { t.name.clone() };
    let mut r = row().w_full().h(40.0).gap(PAD).center_y()
        .child(words(name, if inside { SMALL } else { BODY }, k.on).truncate().grow(1.0).min_w(0.0))
        .child(words(value(t, s.home.sort), SMALL, k.on));
    if inside { r = r.pl(PAD) }
    if t.count > 1 && !inside { r = r.child(quiet(&format!("open-{pid}"), if open { "Close" } else { "Show" }, k.on, k).on_press(move |s: &mut Dome| { s.home.open = if open { 0 } else { pid }; s.hurry() })) }
    if s.rights.has(Right::EndProcesses) && t.pid > 1 { r = r.child(stop(s, k, t)) }
    r.key(format!("{}-{pid}", if inside { "task" } else { "app" }))
}

const POWER: [(&str, &str, &str); 5] = [("lock", "Lock", ""), ("logout", "Log out", "Open windows are closed."), ("sleep", "Sleep", "It can't be woken from here."), ("restart", "Restart", "Open windows are closed."), ("shutdown", "Shut down", "It can't be woken from here.")];

fn power(s: &Dome, k: &Look) -> El {
    let asked = POWER.iter().find(|p| s.power == Some(p.0));
    let mut keys = row().gap(GAP).flex_wrap();
    for (what, name, why) in POWER {
        let sure = s.power == Some(what);
        let b = if sure { button(what, &format!("{name}?"), Color::srgb(RED), Color::WHITE, k) } else { quiet(what, name, k.on, k) };
        keys = keys.child(b.on_press(move |s: &mut Dome| if sure || why.is_empty() { s.power = None; s.act("power", json!({"do": what})) } else { s.power = Some(what) }));
    }
    card("power", k).child(crate::view::line("Power", asked.map_or("", |p| p.2), k, None)).child(keys)
}

pub fn home(s: &Dome, k: &Look) -> El {
    let Some(l) = &s.home.load else { return scrolled("home", vec![words(if s.home.said.is_empty() { "Looking" } else { s.home.said.as_str() }, BODY, k.ink)]) };
    let line = |f: fn(&Point) -> f64| l.history.iter().map(f).collect::<Vec<_>>();
    let warm = |c: Option<f64>| c.map_or(String::new(), |c| format!("{c:.0} °C"));
    let mut tiles = row().w_full().gap(PAD).flex_wrap()
        .child(tile("cpu", k, "Processor", format!("{:.0}%", l.now.cpu), warm(l.celsius), spark(line(|p| p.cpu), 100.0, k.spot)))
        .child(tile("memory", k, "Memory", format!("{:.0}%", l.now.memory), format!("{} of {}", size(l.used as f64), size(l.total as f64)), spark(line(|p| p.memory), 100.0, k.spot)));
    if let Some(c) = &l.card {
        let mut note = format!("{} of {}", size(c.used as f64), size(c.total as f64));
        for more in [warm(c.celsius), c.watts.map_or(String::new(), |w| format!("{w:.0} W"))] { if !more.is_empty() { note += &format!(", {more}") } }
        tiles = tiles.child(tile("gpu", k, &c.name, format!("{:.0}%", c.pct), note, spark(line(|p| p.gpu), 100.0, k.spot)));
    }
    let most = l.history.iter().map(|p| p.down + p.up).fold(100_000.0, f64::max);
    tiles = tiles.child(tile("network", k, "Network", format!("{}/s", size(l.now.down + l.now.up)), format!("{}/s down, {}/s up", size(l.now.down), size(l.now.up)), spark(l.history.iter().map(|p| p.down + p.up).collect(), most, k.spot)));

    let mut disks = card("disks", k).child(row().w_full().child(words("Disk", TITLE, k.on).grow(1.0)).child(words(format!("{}/s", size(l.now.disk)), TITLE, k.on)));
    for d in &l.disks {
        let part = d.used as f64 / d.total.max(1) as f64;
        disks = disks.child(col().w_full().gap(GAP).child(row().w_full().gap(GAP).child(words(d.path.as_str(), SMALL, k.on).truncate().grow(1.0).min_w(0.0)).child(words(format!("{} free of {}", size((d.total - d.used) as f64), size(d.total as f64)), SMALL, k.on))).child(full_bar(part, k)));
    }

    let find = row().h(32.0).px(PAD).radius(PAD).fill(k.on.alpha(0.10)).center_y().grow(1.0).min_w(120.0)
        .child(text_input(&s.home.query, SMALL).key("find").label("Find an app").placeholder("Find an app", k.on.alpha(0.72)).color(k.on).grow(1.0).min_w(0.0).on_edit(|s: &mut Dome| { s.looked = 0.0; &mut s.home.query }));
    let sort = segments("sort", "Sort by", SORTS.iter().map(|s| s.1).collect(), s.home.sort, k, |s, i| { s.home.sort = i; s.hurry() });
    let mut apps = card("apps", k).gap(0.0).child(row().w_full().gap(PAD).flex_wrap().pb(GAP).child(find).child(sort));
    for t in &l.apps {
        apps = apps.child(task(s, k, t, false));
        if s.home.open == t.pid { for i in &l.inside { apps = apps.child(task(s, k, i, true)) } }
    }
    if l.apps.is_empty() { apps = apps.child(faint("Nothing found.", k)) }
    if l.count > l.apps.len() { apps = apps.child(faint(format!("{} more use less. Type to find them.", l.count - l.apps.len()), k)) }
    let mut all = vec![words(l.top.as_str(), TITLE, k.ink).wrap().key("top")];
    if !s.home.said.is_empty() { all.push(words(s.home.said.as_str(), SMALL, k.ink).wrap()) }
    all.extend([tiles, disks, apps]);
    if s.rights.has(Right::Power) && !s.own { all.push(power(s, k)) }
    if !s.chat.error.is_empty() { all.push(words(s.chat.error.as_str(), SMALL, k.ink).wrap()) }
    scrolled("home", all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_ended_after_a_yes_and_forced_only_when_it_stays() {
        let mut s = Lupa::default();
        let t = Task { pid: 5, started: 9, ..Default::default() };
        let load = |apps: Vec<Value>| json!({"ok": {"apps": apps}});
        let now = |s: &Lupa| s.home.ending.map(|e| e.2);
        let there = load(vec![json!({"pid": 5, "started": 9})]);
        s.look_home(0.0);
        s.told_home(s.home.want, &there);
        s.end(&t, 1.0);
        assert_eq!((now(&s), s.home.end), (Some(Ending::Sure), 0), "the first press only asks");
        s.end(&t, 1.0);
        assert_eq!(now(&s), Some(Ending::Asked(1.0)));
        s.look_home(2.0);
        assert_eq!(now(&s), Some(Ending::Asked(1.0)));
        s.look_home(6.0);
        assert_eq!(now(&s), Some(Ending::Stuck));
        s.end(&t, 6.0);
        s.told_home(s.home.want, &load(vec![json!({"pid": 5, "started": 10})]));
        s.look_home(7.0);
        assert_eq!(now(&s), None, "another process with the same number is not this one");
        s.end(&t, 8.0);
        s.end(&t, 8.0);
        s.told_home(s.home.end, &json!({"error": "NotYours"}));
        assert!(now(&s).is_none() && s.home.said.contains("belongs to the system"));
    }

    #[test]
    fn sizes_read_plainly() {
        for (n, text) in [(0.0, "0 KB"), (512e3, "512 KB"), (1.5e6, "1.5 MB"), (42e6, "42 MB"), (16.7e9, "17 GB"), (1.02e12, "1.0 TB")] { assert_eq!(super::size(n), text) }
    }
}
