mod bar;
mod data;
mod look;
mod panel;
mod system;
mod widgets;

use data::Data;
use kit::{Act, Edges, FaceMotion, Mood, Picture, Remote, Shell};
use source::{Link, Live, Source, json};
use std::{cell::RefCell, collections::{BTreeMap, HashMap}, path::Path, time::Instant};

kit::theme!("theme.toml");

struct Seen { bare: bool, verdicts: BTreeMap<String, String>, changed: Option<Instant> }

pub struct Dome { live: Live<Data>, link: Link, face: FaceMotion, seen: Seen, tray_open: bool, graph: Option<Picture>, pictures: RefCell<HashMap<String, Option<Picture>>> }

const TRAY_PIXELS: u32 = 64;

impl Dome {
    fn new(remote: Remote<Dome>) -> Self {
        let from = Source::pick(Source::<Data>::runtime_socket("yudaemond.sock"), data::fake);
        let link = run::follow(remote, from, |s: &mut Dome| &mut s.live, Dome::changed);
        Self { live: Live::default(), link, face: FaceMotion::default(), seen: Seen { bare: false, verdicts: BTreeMap::new(), changed: None }, tray_open: false, graph: None, pictures: RefCell::default() }
    }

    fn changed(&mut self, act: &mut Act) {
        let d = &self.live.data;
        if !d.settled() { return }
        if let Err(why) = act.dress(&look::theme(d)) { eprintln!("{why}") }
        if self.seen.bare != d.ink.bare || self.seen.verdicts != d.ink.verdicts { self.seen = Seen { bare: d.ink.bare, verdicts: d.ink.verdicts.clone(), changed: Some(Instant::now()) } }
        self.face.feel(mood(if d.lupa.bar.is_empty() { &d.opencode.state } else { &d.lupa.bar }));
        self.graph = system::graph(&d.settings, &d.system.cpu);
        self.pictures.borrow_mut().retain(|path, _| d.tray.iter().map(|t| &t.picture).chain(d.system.processes.iter().chain(&d.system.by_mem).map(|p| &p.picture)).any(|p| p == path));
    }

    fn picture(&self, path: &str) -> Option<Picture> {
        if path.is_empty() { return None }
        self.pictures.borrow_mut().entry(path.into()).or_insert_with(|| Picture::file(Path::new(path), TRAY_PIXELS).map_err(|why| eprintln!("{why}")).ok()).clone()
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
    Shell::new("dome-shell", Dome::new).theme(&THEMES[0]).text_edges(Edges::Colored).bar(&bar::BAR).popup(&system::CPU).popup(&system::MEMORY).on_call(|s, name, act| match name {
        "bareBar" => { s.bare(); Ok(()) }
        "killPopups" | "closeBarPopups" => { act.close_all(); Ok(()) }
        "tray" => { s.tray_open = !s.tray_open; Ok(()) }
        _ => Err(format!("nothing here is called {name}")),
    })
}

fn main() { run::start(shell()) }
