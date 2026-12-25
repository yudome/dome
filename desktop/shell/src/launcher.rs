use crate::{Dome, clips, data, leave::LEAVE, look, motion, pages, rows, size, space, text};
use kit::{Act, Box, Field, Input, Key, Node, Overlay, Part, Picture, Seat, Stroke, Ui};
use source::json;
use std::time::Duration;

pub const LAUNCH: Overlay<Dome> = Overlay::new("search", card).known_as("launcher").motion(motion::POPUP).seat(place).on_show(shown).on_move(|s, (x, y), _| {
    if s.live.data.settings.launcher_move != "forget" { s.link.command("launcher", json!({ "place": { "x": x.round(), "y": y.round() } })) }
});

const PATIENCE: Duration = Duration::from_millis(150);
const GONE: Duration = Duration::from_millis(400);

pub struct Launch {
    pub now: data::Launcher, pub at: usize, pub first: usize, pub picked: String, pub backdrop: Option<Picture>, pub behind: String,
    field: Field, turn: i64, open: bool, waits: bool, recalls: bool, pointer: Option<((f32, f32), bool)>, files: i64, clip: String, more: usize,
}

impl Launch {
    pub fn new() -> Self {
        let turn = std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(1, |t| t.as_millis() as i64);
        Self { now: data::Launcher::default(), at: 0, first: 0, picked: String::new(), backdrop: None, behind: String::new(), field: Field::new(""), turn, open: false, waits: false, recalls: false, pointer: None, files: -1, clip: String::new(), more: 0 }
    }
    pub fn carousel(&self) -> bool { matches!(self.now.page.as_str(), "appearance/wallpaper/images" | "appearance/wallpaper/live" | "appearance/theme") }
    pub fn row(&self) -> Option<&data::Row> { self.now.results.get(self.at) }
}

pub fn shows(s: &Dome) -> usize { s.live.data.settings.launcher_rows.max(1) }

fn place(s: &Dome) -> Seat {
    let set = &s.live.data.settings;
    match &s.live.data.launcher.place { Some(at) if set.launcher_move != "forget" => Seat::At(at.x, at.y), _ => Seat::Down(set.launcher_spotlight_top) }
}

fn ask(s: &mut Dome, mut what: source::Value) {
    s.launch.turn += 1;
    what["turn"] = s.launch.turn.into();
    s.link.command("launcher", what);
}

pub fn open(s: &mut Dome, what: &str, act: &mut Act) {
    let l = &mut s.launch;
    l.field.clear();
    (l.at, l.first, l.pointer, l.recalls, l.waits) = (0, 0, None, false, true);
    (l.files, l.more) = (-1, 0);
    l.clip.clear();
    l.picked.clear();
    ask(s, json!({ "open": what }));
    let turn = s.launch.turn;
    s.far.after(PATIENCE, move |s, act| if s.launch.turn == turn { show(s, act) });
    changed(s, act);
}

fn show(s: &mut Dome, act: &mut Act) { if std::mem::take(&mut s.launch.waits) { s.launch.open = true; act.open(&LAUNCH) } }

pub fn call(s: &mut Dome, what: &str, act: &mut Act) {
    let l = &s.launch;
    let there = l.open && (what.is_empty() || l.now.intent.forced == what || l.now.intent.group == what);
    if there { act.close(&LAUNCH) } else { open(s, what, act) }
}

fn shown(s: &mut Dome, on: bool, act: &mut Act) {
    if on {
        if !s.launch.open { s.launch.open = true; s.launch.now = s.live.data.launcher.clone(); follow(s, act) }
        return
    }
    s.launch.open = false;
    s.link.command("launcher", json!({ "shut": true }));
    let turn = s.launch.turn;
    s.far.after(GONE, move |s, _| if s.launch.turn == turn && !s.launch.open { s.launch.now = data::Launcher::default(); s.launch.backdrop = None; s.launch.behind.clear() });
}

pub fn changed(s: &mut Dome, act: &mut Act) {
    let (l, now) = (&mut s.launch, &s.live.data.launcher);
    if !(l.open || l.waits) || now.turn != l.turn || l.now == *now { return }
    let fresh = l.now.turn != now.turn;
    if !fresh && now.mode == "procs" && l.now.mode == "procs" { return }
    let was = std::mem::replace(&mut l.now, now.clone());
    let same = was.mode == now.mode && was.results.iter().map(|r| &r.id).eq(now.results.iter().map(|r| &r.id));
    if was.mode != now.mode { (l.at, l.first) = (0, 0) }
    if !now.page.is_empty() && !same {
        l.at = now.results.iter().position(|r| r.active).unwrap_or(0);
        l.first = l.at.saturating_sub(s.live.data.settings.launcher_rows / 2);
    }
    if std::mem::take(&mut l.recalls) { l.field.set(&now.intent.query); l.field.select_all() }
    if !now.heard.is_empty() && now.heard != was.heard { l.field.set(&now.heard); l.at = 0 }
    show(s, act);
    follow(s, act);
}

fn follow(s: &mut Dome, _: &mut Act) {
    let shows = shows(s);
    let l = &mut s.launch;
    let count = l.now.results.len();
    l.at = l.at.min(count.saturating_sub(1));
    if !l.now.grid { l.first = l.first.min(count.saturating_sub(shows)) }
    if l.now.last_file >= 0 && l.files != l.now.last_file && (l.first + 2 * shows) as i64 >= l.now.last_file {
        l.files = l.now.last_file;
        s.link.command("launcher", json!({ "filesMore": true }));
    }
    let clip = if l.now.mode == "clipboard" { l.now.results.get(l.at).map_or("", |r| &r.clip_id) } else { "" };
    if l.clip != clip {
        l.clip = clip.into();
        l.more = 0;
        l.picked.clear();
        s.link.command("launcher", json!({ "clip": clip }));
    }
    pages::load(s);
}

pub fn pictures(s: &Dome) -> Vec<String> {
    let now = &s.launch.now;
    now.results.iter().map(|r| &r.picture).chain([&now.clip.path]).filter(|p| !p.is_empty()).cloned().chain(pages::near(s)).collect()
}

pub fn more(s: &mut Dome) {
    let l = &mut s.launch;
    if !l.now.clip.more || l.more == l.now.clip.pages.len() { return }
    l.more = l.now.clip.pages.len();
    s.link.command("launcher", json!({ "clipMore": true }));
}

pub fn choose(s: &mut Dome, at: usize, act: &mut Act) {
    let (shows, set) = (shows(s), &s.live.data.settings);
    let l = &mut s.launch;
    l.at = at;
    let (at, shows, wide) = if l.now.grid { (at / set.launcher_grid_columns.max(1), set.launcher_grid_rows, set.launcher_grid_columns.max(1)) } else { (at, shows, 1) };
    let first = l.first / wide;
    l.first = wide * if at < first { at } else if at >= first + shows { at + 1 - shows } else { first };
    follow(s, act);
}

pub fn roll(s: &mut Dome, by: f32, act: &mut Act) {
    let (shows, set) = (shows(s), &s.live.data.settings);
    let l = &mut s.launch;
    let (shows, wide) = if l.now.grid { (set.launcher_grid_rows, set.launcher_grid_columns.max(1)) } else { (shows, 1) };
    let most = l.now.results.len().div_ceil(wide).saturating_sub(shows);
    l.first = wide * (l.first / wide).saturating_add_signed(by as isize).min(most);
    follow(s, act);
}

pub fn hover(s: &mut Dome, at: usize, (x, y): (f32, f32), act: &mut Act) {
    let far = look::launch_row(&s.live.data.settings);
    let Some(((px, py), moves)) = s.launch.pointer else { s.launch.pointer = Some(((x, y), false)); return };
    if !moves && (x - px).hypot(y - py) < far { return }
    s.launch.pointer = Some(((x, y), true));
    if (x, y) != (px, py) && s.launch.at != at { s.launch.at = at; follow(s, act) }
}

pub fn pick(s: &mut Dome, at: usize, act: &mut Act) {
    let Some(row) = s.launch.now.results.get(at) else { return };
    if row.group == "power" { act.close(&LAUNCH); act.open(&LEAVE); return }
    let (id, kind) = (row.id.clone(), row.kind.clone());
    if kind == "mode" || kind == "group" {
        s.launch.field.clear();
        (s.launch.at, s.launch.first) = (0, 0);
        return ask(s, json!({ "pick": id }))
    }
    let (turn, stays) = (s.launch.turn, row.stays);
    s.link.command("launcher", json!({ "pick": id, "turn": turn }));
    if !stays { act.close(&LAUNCH) }
}

pub fn kill(s: &Dome, at: usize) {
    if let Some(row) = s.launch.now.results.get(at).filter(|r| r.kind == "proc") { s.link.command("launcher", json!({ "kill": row.pid })) }
}

fn typed(s: &mut Dome) {
    (s.launch.at, s.launch.first, s.launch.recalls) = (0, 0, false);
    let words = s.launch.field.text().to_string();
    ask(s, json!({ "typed": words }));
}

fn step(s: &mut Dome, x: isize, y: isize, act: &mut Act) -> bool {
    let (l, wide) = (&s.launch, s.live.data.settings.launcher_grid_columns as isize);
    let count = l.now.results.len() as isize;
    let by = if l.now.grid { x + y * wide } else if l.carousel() { x + y } else { y };
    if by == 0 || count == 0 { return by != 0 }
    let at = l.at as isize + by;
    choose(s, if l.now.grid { at.clamp(0, count - 1) } else { at.rem_euclid(count) } as usize, act);
    true
}

fn keys(s: &mut Dome, k: &Stroke, act: &mut Act) -> bool {
    let shows = shows(s);
    let l = &s.launch;
    let empty = l.field.text().is_empty();
    let slot = match &k.key { Key::Text(t) if k.alt => t.parse::<usize>().ok().filter(|n| (1..=shows.min(9)).contains(n)), _ => None };
    if let Some(n) = slot.filter(|_| l.now.page.is_empty()) {
        if l.first + n <= l.now.results.len() { pick(s, l.first + n - 1, act) }
        return true
    }
    if k.with_ctrl(' ') { s.link.call("speech", "listen", json!({ "for": "launcher", "mode": "toggle" }), |_| {}); return true }
    if k.with_ctrl('s') {
        if !empty { s.link.command("launcher", json!({ "save": l.field.text() })) }
        return true
    }
    if k.with_ctrl('c') && l.now.mode == "clipboard" && !l.picked.is_empty() { s.link.command("launcher", json!({ "copyText": l.picked })); return true }
    match k.key {
        Key::Tab => {
            let whole = l.now.results.first().map(|r| if r.complete.is_empty() { &r.name } else { &r.complete }).cloned();
            if let Some(whole) = whole.filter(|_| l.field.at_end() && !l.now.ghost.is_empty()) { s.launch.field.set(&whole); typed(s) }
            true
        }
        Key::Backspace if empty && !l.now.intent.group.is_empty() => { (s.launch.at, s.launch.first) = (0, 0); ask(s, json!({ "back": true })); true }
        Key::Delete if l.now.mode == "procs" => { kill(s, l.at); true }
        Key::PageUp | Key::PageDown if l.now.mode == "clipboard" => { act.page(&clips::name(s), k.key == Key::PageDown, size::LAUNCH_ROW); true }
        Key::Up | Key::Down if l.now.recalls => {
            s.launch.recalls = true;
            ask(s, json!({ "recall": if k.key == Key::Up { -1 } else { 1 } }));
            true
        }
        Key::Up => step(s, 0, -1, act),
        Key::Down => step(s, 0, 1, act),
        Key::Left if l.now.grid || l.carousel() => step(s, -1, 0, act),
        Key::Right if l.now.grid || l.carousel() => step(s, 1, 0, act),
        _ => false,
    }
}

fn card(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let l = &s.launch;
    let blank = l.now.results.is_empty() && l.now.empty.is_empty();
    let field = Input::new("Search", &l.field, |s: &mut Dome| &mut s.launch.field).bare().style(text::LAUNCH_QUERY).ghost(if l.field.at_end() { l.now.ghost.as_str() } else { "" }).focused()
        .on_change(|s, _| typed(s)).on_submit(|s, act| pick(s, s.launch.at, act)).on_stroke(keys);
    let field = Box::row().height(size::LAUNCH_FIELD).child(field.grow());
    let top = Box::column().pad_x(space::LAUNCH_PAD).pad_top(space::LAUNCH_PAD).child(field);
    let wide = if l.now.grid { size::LAUNCH_GRID } else if l.carousel() { size::LAUNCH_WIDE } else { size::LAUNCH };
    let all = Box::column().width(wide);
    if !l.now.revealed || blank { return all.child(top.pad_bottom(space::LAUNCH_PAD)).into() }
    let body: Node<Dome> = if l.now.grid { rows::apps(s) } else if l.carousel() { pages::carousel(s, ui) } else if l.now.mode == "clipboard" { clips::pane(s) } else { rows::list(s) };
    all.gap(space::LAUNCH_GAP).child(top).child(body).into()
}
