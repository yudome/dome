mod agent;
mod bar;
mod calendar;
mod clips;
mod clock;
mod corner;
mod data;
mod github;
mod greetd;
mod launcher;
mod leave;
mod lock;
mod look;
mod lupa;
mod media;
mod net;
mod notes;
mod paper;
mod pages;
mod pam;
mod panel;
mod power;
mod rows;
mod sound;
mod sign;
mod speech;
mod switcher;
mod tail;
mod thumb;
mod system;
mod tray;
mod vmnotice;
mod wall;
mod weather;
mod widgets;

use data::Data;
use kit::{Act, Edges, FaceMotion, Mood, Picture, Remote, Shell};
use source::{Fake, Link, Live, Source, json};
use std::{cell::RefCell, collections::{BTreeMap, HashMap}, path::Path, time::{Duration, Instant}};

kit::theme!("theme.toml");

struct Seen { gaze: Option<data::Gaze>, bare: bool, verdicts: BTreeMap<String, String>, changed: Option<Instant> }

pub struct Dome { live: Live<Data>, link: Link, face: FaceMotion, seen: Seen, tray: tray::Tray, leave: usize, guard: lock::Guard, launch: launcher::Launch, switch: switcher::Switch, graph: Option<Picture>, far: Remote<Dome>, born: Instant, place: (i64, bool, String), mixer: sound::Mixer, cover: media::Cover, scale: power::Scale, page: calendar::Page, card: weather::Card, notes: notes::Notes, net: net::Net, tail: tail::Tail, agent: agent::Agent, wall: wall::Wall, paper: paper::Hung, thumb: thumb::Thumb, lupa: lupa::Lupa, vm: vmnotice::Drop, slot: Option<(&'static str, usize)>, waves: Option<Picture>, pictures: RefCell<HashMap<(String, u32), Option<Picture>>> }

const ICON_PIXELS: u32 = 64;
const PHOTO_PIXELS: u32 = 192;

impl Dome {
    fn new(remote: Remote<Dome>) -> Self {
        let from = Source::pick(Source::<Data>::runtime_socket("yudaemond.sock"), data::fake);
        let from = if source::pretends() { from.fill(data::session, data::SESSION) } else { from };
        remote.change(lock::start);
        let link = run::follow(remote.clone(), from, |s: &mut Dome| &mut s.live, Dome::changed);
        Self::with(remote, link)
    }

    fn greeter(remote: Remote<Self>) -> Self {
        remote.change(lock::greet);
        let far = remote.clone();
        greetd::watched(move |who| far.change(move |s: &mut Self, act: &mut Act| { s.live.data.remote.sign = who; sign::changed(s, act) }));
        let link = Source::Fake(Fake::new(Data::default())).open(|_| {});
        Self::with(remote, link)
    }

    fn with(remote: Remote<Self>, link: Link) -> Self {
        Self { live: Live::default(), link, face: FaceMotion::default(), seen: Seen { gaze: None, bare: false, verdicts: BTreeMap::new(), changed: None }, tray: tray::Tray::default(), leave: 0, guard: lock::Guard::default(), launch: launcher::Launch::new(), switch: switcher::Switch::default(), graph: None, far: remote, born: Instant::now(), place: Default::default(), mixer: sound::Mixer::default(), cover: media::Cover::default(), scale: power::Scale::default(), page: calendar::Page::default(), card: weather::Card::default(), notes: notes::Notes::default(), net: net::Net::default(), tail: tail::Tail::default(), agent: agent::Agent::default(), wall: wall::Wall::default(), paper: paper::Hung::default(), thumb: thumb::Thumb::default(), lupa: lupa::Lupa::default(), vm: vmnotice::Drop::default(), slot: None, waves: None, pictures: RefCell::default() }
    }

    fn changed(&mut self, act: &mut Act) {
        let d = &self.live.data;
        if !d.settled() { return }
        if self.seen.gaze != d.gaze { self.seen.gaze.clone_from(&d.gaze); return }
        if let Err(why) = act.dress(&look::theme(d)) { eprintln!("{why}") }
        if self.seen.bare != d.ink.bare || self.seen.verdicts != d.ink.verdicts { self.seen = Seen { gaze: d.gaze.clone(), bare: d.ink.bare, verdicts: d.ink.verdicts.clone(), changed: Some(Instant::now()) } }
        self.face.feel(mood(d.state()));
        self.graph = system::graph(&d.settings, &d.system.cpu);
        self.waves = net::waves(&d.settings, &d.network);
        let held = launcher::pictures(self);
        self.pictures.borrow_mut().retain(|(path, _), _| d.tray.iter().map(|t| &t.picture).chain(d.system.processes.iter().chain(&d.system.by_mem).map(|p| &p.picture)).chain(d.audio.nodes.iter().map(|n| &n.icon)).chain(d.notifications.list.iter().map(|n| &n.picture)).chain([&d.github.avatar]).chain(&held).chain(d.windows.list.iter().map(|w| &w.picture)).any(|p| p == path));
        sound::changed(self, act);
        media::changed(self, act);
        calendar::changed(self);
        weather::changed(self);
        net::changed(self);
        notes::changed(self, act);
        agent::changed(self);
        launcher::changed(self, act);
        wall::changed(self, act);
        paper::changed(self, act);
        lock::changed(self, act);
        speech::changed(self, act);
        sign::changed(self, act);
        thumb::changed(self, act);
        lupa::changed(self, act);
        corner::changed(self, act);
        self.moved(act);
    }

    fn moved(&mut self, act: &mut Act) {
        let d = &self.live.data;
        let now = (d.workspaces.focused_slot, !d.workspaces.fullscreen.is_empty(), d.window().unwrap_or(&self.place.2).to_string());
        let before = std::mem::replace(&mut self.place, now);
        if before != self.place && self.born.elapsed() > Duration::from_secs(1) { act.close_all() }
    }

    fn picture(&self, path: &str) -> Option<Picture> { self.sized(path, ICON_PIXELS) }

    fn photo(&self, path: &str) -> Option<Picture> { self.sized(path, PHOTO_PIXELS) }

    fn sized(&self, path: &str, pixels: u32) -> Option<Picture> {
        if path.is_empty() { return None }
        self.pictures.borrow_mut().entry((path.into(), pixels)).or_insert_with(|| Picture::file(Path::new(path), pixels).map_err(|why| eprintln!("{why}")).ok()).clone()
    }

    fn bare(&mut self) {
        let s = &self.live.data.settings;
        let band = s.icon_size.max(look::high(s.font_size)) + 2.0 * s.bar_inset;
        self.link.command("ink", json!({ "band": band as u32, "bare": !self.live.data.ink.bare }))
    }
}

fn mood(name: &str) -> Mood {
    match name {
        "listening" => Mood::Listening,
        "thinking" => Mood::Thinking,
        "working" => Mood::Working,
        "blocked" => Mood::Blocked,
        "error" => Mood::Error,
        "done" => Mood::Done,
        "controlling" => Mood::Controlling,
        _ => Mood::Idle,
    }
}

fn shell() -> Shell<Dome> {
    Shell::new("dome-shell", Dome::new).theme(&THEMES[0]).text_edges(Edges::Colored).bar(&bar::BAR).popup(&system::CPU).popup(&system::MEMORY).popup(&sound::VOLUME).popup(&sound::LEVEL).popup(&media::MEDIA).popup(&power::POWER).popup(&calendar::CALENDAR).popup(&weather::WEATHER).popup(&notes::NOTES).popup(&notes::TOAST).popup(&github::GITHUB).popup(&net::NETWORK).popup(&tail::TAILSCALE).popup(&agent::AGENT).popup(&tray::MENU).overlay(&leave::LEAVE).overlay(&launcher::LAUNCH).overlay(&switcher::SWITCH).overlay(&paper::PAPER).overlay(&wall::WALL).overlay(&speech::SPEECH).overlay(&sign::SIGN).overlay(&sign::COVER).overlay(&vmnotice::VM).overlay(&thumb::THUMB).overlay(&lupa::LUPA).overlay(&lupa::GUIDE).overlay(&corner::CORNERS).lock(&lock::LOCK).on_lock(lock::news).on_call(|s, name, act| match name {
        "lock" => { lock::lock(s, false, act); Ok(()) }
        "bareBar" => { s.bare(); Ok(()) }
        "killPopups" => { act.close_all(); Ok(()) }
        "closeBarPopups" => { act.close_popups(); Ok(()) }
        "launcher" => { launcher::call(s, "", act); Ok(()) }
        "clipboard" => { launcher::call(s, "clipboard", act); Ok(()) }
        "wallpaper" => { launcher::call(s, "appearance/wallpaper/images", act); Ok(()) }
        "windows" => { switcher::call(s, act); Ok(()) }
        "windowsLeft" | "windowsRight" | "windowsUp" | "windowsDown" => { switcher::walk(s, &name["windows".len()..]); Ok(()) }
        "closeLauncher" => { act.close(&launcher::LAUNCH); act.close(&switcher::SWITCH); Ok(()) }
        "speedtest" => { act.open(&net::NETWORK); if s.live.data.network.speed.stage.is_empty() { net::test(s) } Ok(()) }
        "powerMenu" => { act.open(&leave::LEAVE); Ok(()) }
        "lupa" => { lupa::toggle(s, act); Ok(()) }
        "tray" => { tray::turn(s, act); Ok(()) }
        "contributions" => { act.toggle(&github::GITHUB); Ok(()) }
        "mediaPlayPause" => { s.link.command("media", "playPause"); Ok(()) }
        "mediaNext" => { s.link.command("media", "next"); Ok(()) }
        "mediaPrevious" => { s.link.command("media", "previous"); Ok(()) }
        _ => Err(format!("nothing here is called {name}")),
    })
}

fn greeter() -> Shell<Dome> { Shell::new("dome-greeter", Dome::greeter).theme(&THEMES[0]).text_edges(Edges::Colored).overlay(&lock::GREETER).overlay(&sign::SIGN) }

fn main() {
    let mut words = std::env::args().skip(1).peekable();
    if words.next_if_eq("--version").is_some() {
        println!("dome-shell {}", option_env!("DOME_VERSION").unwrap_or("dev"));
        return;
    }
    let login = words.next_if_eq("greeter").is_some();
    run::start_with(if login { greeter() } else { shell() }, words)
}

#[cfg(test)]
pub(crate) fn stage(app: Shell<Dome>) -> kit::Stage<Dome> { kit::Stage::shell(app, kit::Room::default(), 1.0) }

#[cfg(test)]
pub(crate) fn ready(app: Shell<Dome>, ok: impl Fn(&Dome) -> bool) -> kit::Stage<Dome> {
    source::pretend();
    source::still();
    let mut made = stage(app);
    assert!(made.wait(Duration::from_secs(5), ok));
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_make_a_whole_theme() {
        stage(shell()).act(|s, act| act.dress(&look::theme(&data::sample())).map(|()| s.tray.open = true).expect("the theme is whole"));
    }

    #[test]
    fn a_right_click_on_a_tray_icon_opens_its_menu() {
        let mut stage = stage(shell());
        stage.act(|s, act| {
            data::SESSION.iter().for_each(|part| source::Parts::copy(&mut s.live.data, part, &data::session_data()));
            s.live.data.settings = data::sample().settings;
            s.live.data.bar = data::sample().bar;
            act.dress(&look::theme(&s.live.data)).expect("the theme is whole");
        });
        assert!(stage.middle("tray chat").is_none());
        stage.press("tray open");
        let (x, y) = stage.middle("tray chat").expect("the arrow shows the icons");
        stage.right(x, y);
        assert!(stage.is_open("tray-menu"));
        if let Some(to) = std::env::var_os("TRAY_SHOT") { stage.shot().unwrap().save(to.as_ref()).unwrap() }
        stage.press("menu 0 3");
        assert!(!stage.is_open("tray-menu"));
    }

    #[test]
    fn a_missing_setting_leaves_the_theme_whole() {
        let all = data::whole();
        let names: Vec<String> = all["settings"].as_object().unwrap().keys().cloned().collect();
        let (tell, told) = std::sync::mpsc::channel();
        stage(shell()).act(move |_, act| for name in names {
            let mut less = all.clone();
            less["settings"].as_object_mut().unwrap().remove(&name);
            if let Err(why) = act.dress(&look::theme(&data::read(&less))) { tell.send(format!("{name}: {why}")).unwrap() }
        });
        let broken: Vec<String> = told.into_iter().collect();
        assert!(broken.is_empty(), "{} settings break the theme:\n{}", broken.len(), broken.join("\n"));
    }
}
