use crate::{Dome, alpha, clock, color, data::{Backdrop, Border, Edges, Person, Session, Settings, Shade, Strip}, greetd::{Door, Said}, leave::{Cell, cell}, look::rgb, motion, pam, size, space, text, wall};
use kit::{Act, Box, Clip, Still, Remote, Video, Layer, Overlay, Cells, Dots, Frame, Icon, Image, Key, Lock, LockNews, Node, Part, Picture, Place, Press, Stroke, Text, Ui};
use source::json;
use std::{path::{Path, PathBuf}, time::{Duration, Instant}};
use zeroize::{Zeroize, Zeroizing};

pub const LOCK: Lock<Dome> = Lock::new("guard", view).on_key(key).on_stir(wake);

pub const GREETER: Overlay<Dome> = Overlay::new("greeter", view).full().layer(Layer::Overlay).on_every_screen().known_as("yudae-greeter").motion(motion::NONE).from_start().stays().on_key(key).on_stir(wake);

const LONGEST: usize = 256;
const ROOM: usize = LONGEST * 4;
const FAR: f32 = 8.0;
const AGAIN: Duration = Duration::from_secs(1);
const LOOK: Duration = Duration::from_millis(4);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode { #[default] Idle, Checking, Open, Wrong }

#[derive(Default)]
enum Back { #[default] Plain, Picture(Picture), Video(Picture, Clip), Letters(Cells), Live }

#[derive(Default)]
pub struct Greets { pub users: Vec<Person>, pub sessions: Vec<Session>, user: usize, session: usize, door: Option<Door> }

impl Greets {
    fn user(&self) -> &str { self.users.get(self.user).map_or("", |u| u.name.as_str()) }
    fn session(&self) -> &str { self.sessions.get(self.session).map_or("", |s| s.name.as_str()) }
    fn step(&mut self, what: Choice, by: isize) {
        let (at, all) = match what { Choice::User => (&mut self.user, self.users.len()), Choice::Session => (&mut self.session, self.sessions.len()) };
        if all > 0 { *at = (*at as isize + by).rem_euclid(all as isize) as usize }
    }
    fn command(&self) -> Vec<String> {
        let home = self.users.get(self.user).map(|u| u.home.clone()).filter(|h| !h.is_empty()).unwrap_or_else(|| format!("/home/{}", self.user()));
        let exec = self.sessions.get(self.session).or(self.sessions.first()).map(|s| s.exec.clone()).unwrap_or_default();
        [wrapper(), format!("{home}/.local/state/session.log")].into_iter().chain(exec).collect()
    }
    pub fn know(&mut self, first: &str, users: &[Person], sessions: &[Session]) {
        let was = (self.user().to_string(), self.session().to_string());
        let own = Session { name: "Hyprland".into(), exec: vec![HYPRLAND.into()] };
        let home = users.iter().find(|u| u.name == first).map(|u| u.home.clone()).unwrap_or_default();
        let me = (!first.is_empty()).then(|| Person { name: first.into(), home, ..Person::default() });
        self.users = me.into_iter().chain(users.iter().filter(|u| u.name != first).cloned()).collect();
        self.sessions = [own].into_iter().chain(sessions.iter().filter(|s| !s.exec.is_empty() && !hyprland(&s.exec)).cloned()).collect();
        self.user = self.users.iter().position(|u| u.name == was.0).unwrap_or(0);
        self.session = self.sessions.iter().position(|s| s.name == was.1).unwrap_or(0);
    }
}


const HYPRLAND: &str = "start-hyprland";

fn hyprland(exec: &[String]) -> bool { matches!(exec, [only] if only.rsplit('/').next() == Some(HYPRLAND)) }

fn wrapper() -> String {
    let repo = std::env::var("DOTFILES_REPO").unwrap_or_else(|_| format!("{}/dotfiles", std::env::var("HOME").unwrap_or_default()));
    format!("{repo}/system/lockscreen/session")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice { User, Session }

pub struct Guard {
    pub on: bool, seen: bool, word: Zeroizing<String>, pub mode: Mode, note: String, cooling: bool, queued: bool, readable: bool, picked: bool, awake: bool, choosing: bool,
    touched: bool, alert: bool, shakes: u64, turn: u64, moved: Instant, resting: bool, over: Option<usize>, eye: bool, back: Back, behind: Backdrop, face: clock::Face, pub greets: Option<Greets>,
}

impl Default for Guard {
    fn default() -> Self {
        Self {
            on: false, seen: false, word: Zeroizing::new(String::with_capacity(ROOM)), mode: Mode::Idle, note: String::new(), cooling: false, queued: false, readable: false, picked: false, awake: true, choosing: false,
            touched: false, alert: false, shakes: 0, turn: 0, moved: Instant::now(), resting: false, over: None, eye: false, back: Back::Plain, behind: Backdrop::default(), face: clock::Face::default(), greets: None,
        }
    }
}

impl Guard {
    fn busy(&self) -> bool { matches!(self.mode, Mode::Checking | Mode::Open) }
    fn wipe(&mut self) { self.word.zeroize(); self.word.reserve(ROOM) }
    fn reset(&mut self, awake: bool) {
        self.wipe();
        (self.mode, self.awake, self.moved) = (Mode::Idle, awake, Instant::now());
        self.note.clear();
        (self.cooling, self.queued, self.readable, self.picked, self.choosing, self.touched, self.alert) = (false, false, false, false, false, false, false);
        (self.over, self.eye) = (None, false);
        self.turn += 1;
    }
    fn typed(&mut self, more: &str) {
        if more.is_empty() || self.busy() { return }
        if self.picked { self.wipe(); self.picked = false } else if self.word.chars().count() >= LONGEST { return }
        self.word.push_str(more);
        self.queued = false;
        self.note.clear();
        if self.mode == Mode::Wrong { self.mode = Mode::Idle }
    }
    fn back(&mut self) {
        if self.busy() { return }
        if self.picked { self.wipe(); self.picked = false; return }
        self.word.pop();
        self.queued = false;
    }
    fn pick(&mut self) { if !self.busy() && !self.word.is_empty() { self.picked = true } }
    fn clear(&mut self) {
        if self.busy() { return }
        if self.picked { self.picked = false; return }
        self.wipe();
        self.queued = false;
        self.note.clear();
        self.mode = Mode::Idle;
    }
}

fn wake(s: &mut Dome, _: &mut Act) {
    s.guard.moved = Instant::now();
    s.guard.awake = true;
    s.guard.face = clock::face(&s.live.data.settings);
    rest(s);
}

fn idle(s: &Dome) -> Duration { Duration::from_secs(s.live.data.settings.lock_idle_seconds) }

fn rest(s: &mut Dome) {
    if s.guard.resting || idle(s).is_zero() { return }
    s.guard.resting = true;
    let wait = idle(s).saturating_sub(s.guard.moved.elapsed()).max(LOOK);
    s.far.after(wait, |s, _| {
        s.guard.resting = false;
        if !s.guard.on || !s.guard.awake { return }
        if s.guard.moved.elapsed() < idle(s) { return rest(s) }
        if s.guard.word.is_empty() && !s.guard.busy() { s.guard.awake = false }
    });
}

fn tick(s: &mut Dome, turn: u64) {
    if !s.guard.on || s.guard.turn != turn { return }
    s.guard.face = clock::face(&s.live.data.settings);
    s.far.after(clock::rest(&s.live.data.settings), move |s, _| tick(s, turn));
}

pub fn marker() -> Option<PathBuf> { named("locked") }

fn named(what: &str) -> Option<PathBuf> {
    let session = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_else(|_| "session".into());
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(format!("yudae-{what}-{session}")))
}

fn mark(on: bool) {
    let Some(file) = marker().filter(|_| !source::pretends()) else { return };
    let done = if on { std::fs::write(&file, "locked\n") } else { std::fs::remove_file(&file).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) };
    if let Err(why) = done { eprintln!("{}: {why}", file.display()) }
}

pub fn folder() -> PathBuf {
    let all = Path::new("/var/tmp/yudae-lockscreen");
    let own = std::fs::read_to_string("/etc/machine-id").map(|id| all.join(id.trim())).unwrap_or_default();
    if own.join("profile.json").exists() { own } else { all.join("local") }
}

pub fn cache() -> PathBuf {
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache");
    std::env::var_os("XDG_CACHE_HOME").map_or_else(home, PathBuf::from).join("yudae")
}

fn kept<T: source::serde::de::DeserializeOwned>(file: &Path) -> Option<T> {
    let text = std::fs::read_to_string(file).ok()?;
    text.parse::<source::Value>().and_then(source::from_value).map_err(|why| eprintln!("{}: {why}", file.display())).ok()
}

fn alone(s: &Settings) -> Edges {
    let border = Border { colors: vec![s.border_fallback_color.clone()], width: s.border_fallback_width, strip: Strip::default() };
    Edges { border, shadow: Shade { enabled: true, range: 48.0, color: s.surface_translucent.clone(), offset_y: 14.0, alpha: 1.0 } }
}

pub fn remember(s: &mut Dome, settings: &Path, act: &mut Act) {
    if source::pretends() || s.live.up { return }
    if let Some(kept) = kept(&settings.join("settings.json")) { s.live.data.settings = kept }
    s.live.data.screen = alone(&s.live.data.settings);
    s.live.data.lockscreen.profile = kept(&folder().join("profile.json"));
    if let Err(why) = act.dress(&crate::look::theme(&s.live.data)) { eprintln!("{why}") }
}

pub fn start(s: &mut Dome, act: &mut Act) {
    remember(s, &cache(), act);
    if wanted_at_start() { lock(s, false, act) }
}

pub fn greet(s: &mut Dome, act: &mut Act) {
    if source::pretends() { s.live.data = crate::data::sample() }
    remember(s, &folder(), act);
    let mut greets = Greets::default();
    let first = std::env::var("QS_GREETER_USER").unwrap_or_default();
    let (users, sessions) = s.live.data.lockscreen.profile.as_ref().map_or((&[][..], &[][..]), |p| (&p.users, &p.sessions));
    greets.know(&first, users, sessions);
    s.guard.greets = Some(greets);
    begin(s, true, act);
}

fn wanted_at_start() -> bool {
    if source::pretends() { return false }
    if marker().is_some_and(|f| f.exists()) { return true }
    if std::env::var("YUDAE_LOCK_AT_START").as_deref() != Ok("1") { return false }
    let Some(started) = named("started") else { return true };
    !started.exists() && { let _ = std::fs::write(started, "started\n"); true }
}

pub fn changed(s: &mut Dome, act: &mut Act) {
    let l = &s.live.data.lockscreen;
    let (locked, idle) = (l.locked, l.idle);
    if locked && !std::mem::replace(&mut s.guard.seen, locked) { lock(s, idle, act) }
    s.guard.seen = locked;
    if s.guard.on { behind(s, act) }
}

pub fn lock(s: &mut Dome, idle: bool, act: &mut Act) {
    if s.guard.on {
        if s.guard.mode == Mode::Open { begin(s, !idle, act); s.wall.hide(true) }
        return;
    }
    act.close_all();
    begin(s, !idle, act);
    mark(true);
    s.link.command("lockscreen", json!({ "lock": true }));
    act.lock();
}

pub fn begin(s: &mut Dome, awake: bool, act: &mut Act) {
    s.guard.reset(awake);
    s.guard.on = true;
    behind(s, act);
    let turn = s.guard.turn;
    tick(s, turn);
    rest(s);
}

fn behind(s: &mut Dome, _: &mut Act) {
    let Some(p) = &s.live.data.lockscreen.profile else { return };
    let now = if s.guard.greets.is_some() { &p.greeter } else { &p.lock };
    if s.guard.behind == *now && !matches!(s.guard.back, Back::Plain) { return }
    s.guard.behind.clone_from(now);
    let tint = rgb(&s.live.data.settings.wallpaper_scene_tint);
    let back = if !now.grid.is_empty() {
        if now.live && s.wall.cells().is_some() { Ok(Back::Live) } else { wall::still(Path::new(&now.grid), tint).map(Back::Letters) }
    } else if now.source.is_empty() { Ok(Back::Plain) } else if now.video && !source::pretends() { Ok(Back::Video(read(&now.first), video(now, s.far.clone()))) } else { Ok(Back::Picture(read(if now.video { &now.first } else { &now.source }))) };
    s.guard.back = back.unwrap_or_else(|why| { eprintln!("lock: {why}"); Back::Plain });
}

const WIDEST: u32 = 3840;

fn read(path: &str) -> Picture {
    Picture::file(Path::new(path), WIDEST).unwrap_or_else(|why| { eprintln!("lock: {why}"); Picture::from_rgba(1, 1, vec![0, 0, 0, 255]).expect("one dot") })
}

fn video(of: &Backdrop, far: Remote<Dome>) -> Clip {
    let rest = of.rest.clone();
    let still = (!of.again).then(|| Still { at: of.still, settle_ms: of.settle_ms, curve: of.curve });
    Clip::play(Path::new(&of.source), still, 0.0, move || far.change(move |s, _| if s.guard.behind.rest == rest { s.guard.back = Back::Picture(read(&rest)) }))
}

pub fn news(s: &mut Dome, news: LockNews, act: &mut Act) {
    match news {
        LockNews::Locked => {
            if !s.guard.on { begin(s, true, act) } else if s.guard.mode == Mode::Open { return act.unlock() }
            s.wall.hide(true);
        }
        LockNews::Unlocked => gone(s),
        LockNews::Refused(why) => {
            eprintln!("lock: {why}");
            if s.guard.on { s.far.after(AGAIN, |s, act| if s.guard.on { act.lock() }) }
        }
        LockNews::Lost => eprintln!("lock: the connection is gone"),
    }
}

fn gone(s: &mut Dome) {
    mark(false);
    s.link.command("lockscreen", json!({ "unlock": true }));
    s.guard.reset(true);
    s.guard.on = false;
    s.guard.back = Back::Plain;
    s.wall.hide(false);
}

fn submit(s: &mut Dome) {
    let g = &mut s.guard;
    g.queued = g.cooling && !g.word.is_empty();
    if g.word.is_empty() || g.busy() || g.cooling { return }
    (g.picked, g.mode) = (false, Mode::Checking);
    let (word, far, turn) = (g.word.clone(), s.far.clone(), g.turn);
    let user = g.greets.as_ref().map(|g| g.user().to_string());
    std::thread::spawn(move || {
        let said = answer(user.as_deref(), &word);
        far.change(move |s, act| if s.guard.turn == turn { heard(s, said, act) });
    });
}

fn answer(user: Option<&str>, word: &str) -> Result<Option<Door>, Said> {
    if source::pretends() { return if word == "wrong" { Err(Said::Wrong) } else { Ok(None) } }
    match user {
        Some(user) => Door::knock(user, word).map(Some),
        None => match pam::check(word) { Ok(true) => Ok(None), Ok(false) => Err(Said::Wrong), Err(why) => Err(Said::Trouble(why)) },
    }
}

fn heard(s: &mut Dome, said: Result<Option<Door>, Said>, _: &mut Act) {
    let set = &s.live.data.settings;
    let (fade, cool, half) = (Duration::from_millis(set.lock_fade_ms), Duration::from_millis(set.lock_cooldown_ms), Duration::from_millis(set.toggle_ms as u64 / 2));
    let turn = s.guard.turn;
    let g = &mut s.guard;
    let why = match said {
        Ok(door) => {
            g.wipe();
            g.note.clear();
            (g.picked, g.mode) = (false, Mode::Open);
            s.wall.hide(false);
            if let Some(greets) = &mut g.greets { greets.door = door }
            return s.far.after(fade, move |s, act| if s.guard.turn == turn { open(s, act) });
        }
        Err(Said::Wrong) => set.lock_wrong_text.clone(),
        Err(Said::Trouble(why)) => { eprintln!("lock: {why}"); set.lock_pam_error.clone() }
    };
    (g.mode, g.note, g.cooling, g.alert) = (Mode::Wrong, why, true, true);
    g.shakes += 1;
    s.far.after(half, |s, _| s.guard.alert = false);
    s.far.after(cool, move |s, _| if s.guard.turn == turn { s.guard.cooling = false; if s.guard.queued { submit(s) } });
}

fn open(s: &mut Dome, act: &mut Act) {
    if let Some(greets) = &mut s.guard.greets {
        let command = greets.command();
        let Some(door) = greets.door.take() else { return };
        if let Err(why) = door.enter(&command) { eprintln!("greeter: {why}"); s.guard.reset(true); s.guard.note.clone_from(&s.live.data.settings.lock_pam_error); return rest(s) }
        return act.quit();
    }
    if s.live.data.wallpaper.plugin.is_none() { return act.unlock() }
    let turn = s.guard.turn;
    let (drew, far, most) = (s.wall.next_frame(), s.far.clone(), Duration::from_millis(s.live.data.settings.lock_handoff_ms));
    std::thread::spawn(move || {
        let from = Instant::now();
        while !drew() && from.elapsed() < most { std::thread::sleep(LOOK) }
        far.change(move |s, act| if s.guard.turn == turn { act.unlock() });
    });
}

fn power(s: &Dome, verb: &'static str) {
    if s.live.up || source::pretends() { return s.link.command("lockscreen", json!({ "power": verb })) }
    std::thread::spawn(move || if let Err(why) = std::process::Command::new("systemctl").arg(verb).status() { eprintln!("systemctl: {why}") });
}

pub fn key(s: &mut Dome, k: &Stroke, act: &mut Act) -> bool {
    wake(s, act);
    let g = &mut s.guard;
    match &k.key {
        Key::Escape if g.choosing => g.choosing = false,
        Key::Escape => g.clear(),
        Key::Enter => submit(s),
        Key::Backspace => g.back(),
        Key::Delete if g.picked => g.back(),
        Key::Tab if let Some(greets) = &mut g.greets => greets.step(Choice::Session, if k.shift { -1 } else { 1 }),
        Key::Up | Key::Down if let Some(greets) = &mut g.greets => greets.step(Choice::User, if k.key == Key::Down { 1 } else { -1 }),
        _ if k.with_ctrl('a') => g.pick(),
        _ if k.ctrl || k.alt || k.logo => return false,
        Key::Text(t) if t.chars().next().is_some_and(|c| c >= ' ') => g.typed(t),
        _ => return false,
    }
    true
}

pub fn view(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let g = &s.guard;
    let shown = g.awake && g.mode != Mode::Open;
    let seen = if shown { alpha::LIT } else { alpha::UNLIT };
    let set = &s.live.data.settings;
    let back: Option<Node<Dome>> = match &g.back {
        Back::Plain => None,
        Back::Picture(p) => Some(Image::new(p).cover().fill().into()),
        Back::Video(first, clip) => Some(Box::layers().fill().child(Image::new(first).cover().fill()).child(Video::new(clip).fill()).into()),
        Back::Letters(c) => Some(wall::scene(c).into()),
        Back::Live => s.wall.cells().map(|c| wall::scene(c).into()),
    };
    let inside = Box::layers().width(size::LOCK_CARD).child(card(s, set)).children(g.greets.as_ref().filter(|_| g.choosing).map(choices));
    let frame = Box::row().fill().center().alpha(seen).motion(motion::LOCK).child(Frame::new(inside).pad(space::LOCK_PAD));
    let cover = (!shown).then(|| Press::bare("Wake", Box::row().fill()).fill().on_press(wake));
    Box::layers().fill().color(color::SURFACE).child(Box::row().fill()).children(back)
        .child(Box::row().fill().color(color::LOCK_SCRIM).alpha(seen).motion(motion::LOCK)).child(frame).children(cover).into()
}

fn card(s: &Dome, set: &Settings) -> Box<Dome> {
    let g = &s.guard;
    let figure = |t: &str| Text::new(t).style(text::LOCK_CLOCK).tight();
    let dial = Box::column().across(Place::Middle).gap(space::LOCK_DIAL).child(figure(&g.face.hour)).child(figure(&g.face.minute));
    let line = |high, words: Text| Box::row().center().height(high).child(words);
    Box::column().fill_width().gap(space::LAUNCH_GAP).key("lock card").alpha(if g.choosing { alpha::UNLIT } else { alpha::LIT })
        .child(dial)
        .child(line(size::LOCK_DATE, Text::new(g.face.day.as_str()).style(text::LOCK_DATE)))
        .child(line(size::LOCK_NOTE, Text::new(g.note.as_str()).style(text::LOCK).color(color::LOCK_RED)))
        .child(field(g, set))
        .child(Box::row().center().child(buttons(g, set)))
}

fn field(g: &Guard, set: &Settings) -> Node<Dome> {
    let touched = !g.word.is_empty() || g.touched;
    let mut dots = Dots::new(g.word.chars().count(), size::LOCK_DOT, space::LOCK_GAP, size::LOCK_CARD).high(size::LOCK_HIGH)
        .color(if g.alert { color::LOCK_RED } else { color::TEXT }).pops(motion::POP, motion::POP_OUT).motion(motion::SETTLE_ON, motion::HALF).key("dots");
    if g.readable { dots = dots.readable(g.word.as_str(), text::LOCK) }
    if g.picked { dots = dots.picked(color::SELECTION, color::SELECTED) }
    if touched { dots = dots.caret(size::LOCK_CARET, motion::BLINK) }
    let hint = (!touched && g.mode != Mode::Checking && set.hints).then(|| Text::new(set.lock_unlock_hint.as_str()).style(text::LOCK).color(color::MUTED));
    let press = Press::bare("Password", Box::row().fill().center().child(dots)).fill().pointer_only()
        .on_press(|s: &mut Dome, act| { wake(s, act); s.guard.touched = true })
        .on_double(|s: &mut Dome, _| s.guard.pick())
        .on_drag(|s: &mut Dome, (x, y), _| if x.abs() > FAR || y.abs() > FAR { s.guard.pick() } else if (x, y) == (0.0, 0.0) { s.guard.picked = false });
    let sign = Icon::glyph(if g.readable { set.icon_eye_off.as_str() } else { set.icon_eye.as_str() }).size(size::LOCK_EYE).color(if g.eye { color::TEXT } else { color::MUTED });
    let eye = Press::new(if g.readable { "Hide" } else { "Show" }, Box::row().center().square(size::LOCK_EYE_BOX).child(sign)).key("eye").pointer_only().motion(motion::TOGGLE).hover_color(color::PICKED).held_color(color::PICKED)
        .on_hover(|s: &mut Dome, on, _| s.guard.eye = on).on_press(|s: &mut Dome, _| s.guard.readable = !s.guard.readable);
    let ends = |n: Node<Dome>, along| Box::row().fill().along(along).pad_x(space::LOCK_INSET).child(n);
    Box::layers().fill_width().height(size::LOCK_FIELD).color(color::RAISED).key("field").shake(g.shakes, space::LOCK_SHAKE, motion::SHAKE)
        .child(ends(Icon::glyph(set.icon_lock.as_str()).size(size::LOCK_SIGN).into(), Place::Start))
        .children(hint.map(|h| Box::row().center().child(h)))
        .child(press)
        .child(Box::row().fill().along(Place::End).pad_x(space::LOCK_INSET).child(eye)).into()
}

const CELL: Cell = Cell { room: size::LOCK_CELL, icon: size::LOCK_ICON, lit: size::LOCK_LIT, high: size::LOCK_NAME, gap: space::SWITCH_GAP };

fn buttons(g: &Guard, set: &Settings) -> Box<Dome> {
    let switch = g.greets.is_some().then_some(("Switch", set.icon_user.as_str(), None));
    let all = switch.into_iter().chain([("Reboot", set.icon_reboot.as_str(), Some("reboot")), ("Shut down", set.icon_power_off.as_str(), Some("poweroff"))]);
    Box::row().children(all.enumerate().map(|(n, (name, glyph, verb))| {
        cell(name, glyph, format!("lock {name}"), g.over == Some(n), &CELL)
            .on_hover(move |s: &mut Dome, on, _| if on { s.guard.over = Some(n) } else if s.guard.over == Some(n) { s.guard.over = None })
            .on_press(move |s: &mut Dome, _| match verb { Some(verb) => power(s, verb), None => s.guard.choosing = true })
    }))
}

fn choices(g: &Greets) -> Box<Dome> {
    let sign = |glyph: &str| Icon::glyph(glyph).size(size::LOCK_MARK);
    let button = |name: &str, glyph: &str| Press::new(name, Box::row().center().square(size::LOCK_MENU).child(sign(glyph))).pointer_only().motion(motion::TOGGLE).hover_color(color::PICKED).held_color(color::PICKED);
    let row = |what: Choice, glyph: &'static str, words: &str, many: bool| {
        let arrow = |name: String, glyph, by| if many { Node::from(button(&name, glyph).key(name.clone()).on_press(move |s: &mut Dome, _| if let Some(g) = &mut s.guard.greets { g.step(what, by) })) } else { Box::row().square(size::LOCK_MENU).into() };
        let name = Box::row().grow().center().gap(space::LAUNCH_GAP).child(sign(glyph)).child(Text::new(words).style(text::LOCK_MENU).most_width(size::LOCK_CHOICE));
        Box::row().fill_width().height(size::LOCK_MENU).child(arrow(format!("Before {what:?}"), LEFT, -1)).child(name).child(arrow(format!("Next {what:?}"), RIGHT, 1))
    };
    let back = button("Back", BACK).key("back").on_press(|s: &mut Dome, _| s.guard.choosing = false);
    let list = Box::column().fill_width().child(row(Choice::User, USER, g.user(), g.users.len() > 1)).child(row(Choice::Session, SCREEN, g.session(), g.sessions.len() > 1));
    let cover = Press::bare("Menu", Box::row().fill()).fill().pointer_only().on_press(wake);
    Box::layers().fill().child(Box::row().fill()).child(cover).child(Box::column().fill().along(Place::Middle).child(list)).child(Box::column().fill().across(Place::Start).child(back))
}

const LEFT: &str = "\u{f053}";
const RIGHT: &str = "\u{f054}";
const BACK: &str = "\u{f0311}";
const USER: &str = "\u{f007}";
const SCREEN: &str = "\u{f108}";

#[cfg(test)]
mod tests {
    use super::*;
    use kit::{Room, Stage};

    const LONG: Duration = Duration::from_secs(5);

    fn stage(shell: kit::Shell<Dome>) -> Stage<Dome> {
        source::pretend();
        source::still();
        let mut s = Stage::shell(shell, Room::default(), 1.0);
        assert!(s.wait(LONG, |s| s.live.data.settings.lock_card_width > 0.0));
        at(&mut s, "09", "41");
        s
    }

    fn at(s: &mut Stage<Dome>, hour: &str, minute: &str) {
        s.act({
            let (hour, minute) = (format!("'{hour}'"), format!("'{minute}'"));
            move |s, act| { (s.live.data.settings.lock_hour_format, s.live.data.settings.lock_minute_format) = (hour, minute); wake(s, act) }
        });
    }

    fn locked() -> Stage<Dome> {
        let mut s = stage(crate::shell());
        s.act(|s, act| lock(s, false, act));
        assert!(s.wait(LONG, |s| s.guard.on));
        s
    }

    #[test]
    fn a_wrong_word_stays_and_the_right_one_opens() {
        let mut s = locked();
        s.type_text("wrong");
        s.key(Key::Enter);
        assert!(s.wait(LONG, |s| s.guard.mode == Mode::Wrong));
        assert_eq!((s.state().guard.word.as_str(), s.state().guard.note.as_str(), s.state().guard.shakes), ("wrong", "Wrong password", 1));
        s.ctrl('a');
        s.type_text("right");
        assert_eq!((s.state().guard.word.as_str(), s.state().guard.mode), ("right", Mode::Idle), "typing over what is picked replaces it");
        s.key(Key::Enter);
        assert!(s.state().guard.queued, "a try while it cools down waits");
        assert!(s.wait(LONG, |s| s.guard.mode == Mode::Open));
        assert!(s.wait(LONG, |s| !s.guard.on));
        assert!(s.state().guard.word.is_empty());
    }

    #[test]
    fn asking_to_lock_while_it_opens_keeps_it_locked() {
        let mut s = locked();
        s.type_text("right");
        s.key(Key::Enter);
        assert!(s.wait(LONG, |s| s.guard.mode == Mode::Open));
        s.act(|s, act| lock(s, false, act));
        assert!(!s.wait(Duration::from_secs(1), |s| !s.guard.on));
        assert!(s.state().guard.mode == Mode::Idle);
    }

    #[test]
    fn escape_drops_the_pick_first_and_then_the_word() {
        let mut s = locked();
        s.type_text("abc");
        s.ctrl('a');
        s.key(Key::Escape);
        assert_eq!((s.state().guard.word.as_str(), s.state().guard.picked), ("abc", false));
        s.key(Key::Escape);
        assert!(s.state().guard.word.is_empty() && s.state().guard.on);
    }

    #[test]
    fn the_greeter_walks_users_and_sessions() {
        let mut s = stage(crate::greeter());
        let now = |s: &Stage<Dome>| { let g = s.state().guard.greets.as_ref().unwrap(); (g.user().to_string(), g.session().to_string()) };
        let first = now(&s);
        assert_eq!(first.1, "Hyprland");
        s.key(Key::Tab);
        assert_eq!(now(&s).1, "Plasma");
        s.key(Key::Tab);
        assert_eq!(now(&s), first);
        s.key(Key::Down);
        assert_ne!(now(&s).0, first.0);
        let card = s.rect("lock card");
        s.press("lock Switch");
        assert_eq!(s.rect("lock card"), card, "the menu keeps the size of the card");
        assert!(s.state().guard.choosing);
        s.press("Next Session");
        assert_eq!(now(&s).1, "Plasma");
        s.key(Key::Escape);
        assert!(!s.state().guard.choosing && s.is_open("greeter"), "escape leaves the menu, not the login");
    }

    #[test]
    fn a_command_starts_in_the_users_home() {
        let mut g = Greets::default();
        g.know("ana", &[Person { name: "ana".into(), home: "/srv/ana".into(), ..Person::default() }], &[]);
        assert_eq!(g.command()[1..], ["/srv/ana/.local/state/session.log", HYPRLAND]);
        let session = |name: &str, exec: &str| Session { name: name.into(), exec: vec![exec.into()] };
        g.know("ana", &[], &[session("Hyprland", "/usr/bin/start-hyprland"), session("Plasma", "/usr/bin/startplasma-wayland")]);
        assert_eq!(g.sessions.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Hyprland", "Plasma"], "Hyprland is offered once, wherever it is installed");
        g.know("bo", &[], &[]);
        assert_eq!(g.command()[1], "/home/bo/.local/state/session.log");
    }
}
