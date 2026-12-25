use crate::{Dome, alpha, look::rgb, motion};
use kit::{Act, Box, Cell, Cells, Layer, Letters, Node, Overlay, Part, Picture, Scene, Ui};
use source::{Source, json};
use std::{collections::HashSet, io::Read, os::unix::net::UnixStream, path::Path, sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}}, time::Duration};

pub const WALL: Overlay<Dome> = Overlay::new("wall", draw).full().quiet().layer(Layer::Bottom).on_every_screen().known_as("yudae-wallpaper-plugin").motion(motion::WALL).draws_when(|s| s.wall.turn);

const HEADER: usize = 22;
const CELL: usize = 12;
const MAGIC: u32 = 0x4452_4759;
const PLAIN: u32 = 0xffff_ffff;
const RETRY: Duration = Duration::from_secs(1);
const SHEETS: [(&[u8], &str); 2] = [(include_bytes!("../assets/glyphs/ascii8.png"), include_str!("../assets/glyphs/ascii8.map")), (include_bytes!("../assets/glyphs/mono.png"), include_str!("../assets/glyphs/mono.map"))];

#[derive(Default)]
pub struct Wall { stop: Option<Arc<AtomicBool>>, tint: String, cells: Option<Cells>, kept: String, turn: u64, hidden: bool, frames: Arc<AtomicU64> }

struct Sheet { atlas: usize, letters: Letters, known: HashSet<char>, other: char }

impl Sheet {
    fn new(atlas: usize) -> Result<Self, String> {
        let (png, map) = SHEETS[atlas];
        let mut words = map.split_whitespace();
        let across = words.next().and_then(|w| w.parse().ok()).ok_or("no letters across")?;
        let all: String = words.skip(3).filter_map(|w| char::from_u32(u32::from_str_radix(w, 16).ok()?)).collect();
        let known: HashSet<char> = all.chars().collect();
        let other = ['□', '■', '?'].into_iter().find(|c| known.contains(c)).unwrap_or(' ');
        Ok(Self { atlas, letters: Letters::picture(Picture::decode(png, u32::MAX)?, across, &all)?, known, other })
    }
    fn letter(&self, code: u32) -> char { char::from_u32(code).map_or(self.other, |c| if c == '\0' { ' ' } else if self.known.contains(&c) { c } else { self.other }) }
}

struct Head { wide: usize, high: usize, atlas: usize, back: [u8; 3] }

fn four(b: &[u8], at: usize) -> u32 { u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) }
fn two(b: &[u8], at: usize) -> usize { usize::from(u16::from_le_bytes([b[at], b[at + 1]])) }
fn ink(v: u32) -> [u8; 3] { let [b, g, r, _] = v.to_le_bytes(); [r, g, b] }

fn head(b: &[u8; HEADER]) -> Option<Head> {
    let (wide, high) = (two(b, 9), two(b, 11));
    (four(b, 0) == MAGIC && b[4] == 1 && (1..=512).contains(&wide) && (1..=256).contains(&high)).then(|| Head { wide, high, atlas: usize::from(b[13]).min(SHEETS.len() - 1) * usize::from(b[13] < 2), back: ink(four(b, 18)) })
}

fn cells(body: &[u8], sheet: &Sheet, tint: Option<[u8; 3]>) -> Vec<Cell> {
    body.chunks_exact(CELL).map(|c| {
        let own = ink(four(c, 4));
        let light = u16::from(own.into_iter().max().unwrap_or(0));
        Cell { letter: sheet.letter(four(c, 0)), ink: tint.map_or(own, |t| t.map(|v| (u16::from(v) * light / 255) as u8)), back: Some(four(c, 8)).filter(|b| *b != PLAIN).map(ink) }
    }).collect()
}

pub fn changed(s: &mut Dome, act: &mut Act) {
    let (d, w) = (&s.live.data, &mut s.wall);
    let tint = &d.settings.wallpaper_scene_tint;
    if w.stop.is_some() && (d.wallpaper.plugin.is_none() || w.tint != *tint) {
        if let Some(stop) = w.stop.take() { stop.store(true, Relaxed) }
        w.kept.clear();
        if d.wallpaper.plugin.is_none() { act.close(&WALL) }
    }
    let Some(plugin) = &d.wallpaper.plugin else { return };
    if w.stop.is_none() {
        let stop = Arc::new(AtomicBool::new(false));
        (w.stop, w.tint) = (Some(stop.clone()), tint.clone());
        let (far, tint, frames) = (s.far.clone(), rgb(tint), w.frames.clone());
        std::thread::spawn(move || while !stop.load(Relaxed) {
            if let Err(why) = follow(&far, tint, &frames, &stop) { eprintln!("wallpaper: {why}") }
            std::thread::sleep(RETRY);
        });
    }
    let now = format!("{}:{}", plugin.id, plugin.state);
    if now != w.kept { w.kept = now; if plugin.state == "settled" { keep(s) } }
}

fn follow(far: &kit::Remote<Dome>, tint: Option<[u8; 3]>, frames: &AtomicU64, stop: &Arc<AtomicBool>) -> Result<(), String> {
    let Ok(mut from) = UnixStream::connect(Source::<crate::Data>::runtime_socket("yudaemond-grid.sock")) else { return Ok(()) };
    let mut now: Option<(Sheet, Cells)> = None;
    let (mut top, mut body) = ([0; HEADER], vec![]);
    while from.read_exact(&mut top).is_ok() && !stop.load(Relaxed) {
        let h = head(&top).ok_or("the grid is not one we know")?;
        body.resize(h.wide * h.high * CELL, 0);
        if from.read_exact(&mut body).is_err() { break }
        let new = now.as_ref().is_none_or(|(sheet, _)| sheet.atlas != h.atlas);
        if new { let sheet = Sheet::new(h.atlas)?; let cells = Cells::new(sheet.letters.clone()); now = Some((sheet, cells)) }
        let Some((sheet, to)) = &now else { break };
        to.set(h.wide as u16, h.back, &cells(&body, sheet, tint));
        frames.fetch_add(1, Relaxed);
        if new {
            let (to, stop) = (to.clone(), stop.clone());
            far.change(move |s, act| if !stop.load(Relaxed) { s.wall.cells = Some(to); s.wall.turn += 1; act.open(&WALL); keep(s) });
        }
    }
    Ok(())
}

impl Wall {
    pub fn cells(&self) -> Option<&Cells> { self.cells.as_ref() }
    pub fn hide(&mut self, on: bool) { if std::mem::replace(&mut self.hidden, on) != on { self.turn += 1 } }
    pub fn next_frame(&self) -> impl Fn() -> bool + Send + 'static {
        let (frames, was) = (self.frames.clone(), self.frames.load(Relaxed));
        move || frames.load(Relaxed) != was
    }
}

pub fn still(path: &Path, tint: Option<[u8; 3]>) -> Result<Cells, String> {
    let all = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (top, body) = all.split_first_chunk().ok_or("the grid is too short")?;
    let h = head(top).ok_or("the grid is not one we know")?;
    let sheet = Sheet::new(h.atlas)?;
    let to = Cells::new(sheet.letters.clone());
    to.set(h.wide as u16, h.back, &cells(body.get(..h.wide * h.high * CELL).ok_or("the grid is cut short")?, &sheet, tint));
    Ok(to)
}

pub fn scene<S: 'static>(cells: &Cells) -> Scene<S> { Scene::cells(cells).bloom(alpha::SCENE_BLOOM, alpha::SCENE_GLOW).fill() }

fn keep(s: &Dome) {
    let (Some(cells), Some(plugin)) = (s.wall.cells.clone(), s.live.data.wallpaper.plugin.clone()) else { return };
    if plugin.state != "settled" { return }
    let (link, set) = (s.link.clone(), &s.live.data.settings);
    let glow = (set.wallpaper_scene_bloom, set.wallpaper_scene_glow);
    let Some(folder) = std::env::var_os("XDG_CACHE_HOME").map(Into::into).or_else(|| Some(std::path::PathBuf::from(std::env::var_os("HOME")?).join(".cache"))) else { return };
    std::thread::spawn(move || match cells.painted(glow.0, glow.1).and_then(|p| p.save(&folder.join("yudae").join(format!("scene-{}.png", plugin.id)))) {
        Ok(()) => link.command("wallpaper", json!({ "still": plugin.id })),
        Err(why) => eprintln!("wallpaper: {why}"),
    });
}

fn draw(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let scene = s.wall.cells.as_ref().filter(|_| !s.wall.hidden).map(scene);
    Box::layers().fill().children(scene).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_still_grid_draws_nothing() {
        let mut s = kit::Stage::shell(crate::shell(), kit::Room::default(), 1.0);
        s.act(|s, act| {
            let sheet = Sheet::new(0).unwrap();
            let cells = Cells::new(sheet.letters);
            cells.set(2, [0; 3], &[Cell { letter: 'A', ink: [255; 3], back: None }; 4]);
            s.wall.cells = Some(cells);
            act.open(&WALL);
        });
        s.idle_draws(2.0);
        assert_eq!(s.idle_draws(3.0), 0);
    }

    #[test]
    fn a_grid_frame_becomes_letters() {
        let mut top = [0; HEADER];
        top[..4].copy_from_slice(&MAGIC.to_le_bytes());
        (top[4], top[9], top[11]) = (1, 3, 1);
        top[18..21].copy_from_slice(&[3, 2, 1]);
        let h = head(&top).unwrap();
        assert_eq!((h.wide, h.high, h.atlas, h.back), (3, 1, 0, [1, 2, 3]));
        let cell = |c: u32, ink: u32, back: u32| [c, ink, back].into_iter().flat_map(u32::to_le_bytes);
        let body: Vec<u8> = cell(0x41, 0xff_80_00, PLAIN).chain(cell(0, 0, 0x01_02_03)).chain(cell(0x1f600, 0, PLAIN)).collect();
        let sheet = Sheet::new(0).unwrap();
        let out = cells(&body, &sheet, None);
        assert_eq!(out[0], Cell { letter: 'A', ink: [255, 128, 0], back: None });
        assert_eq!((out[1].letter, out[1].back, out[2].letter), (' ', Some([1, 2, 3]), sheet.other));
        assert_eq!(cells(&body, &sheet, Some([0, 200, 100]))[0].ink, [0, 200, 100]);
        top[4] = 9;
        assert!(head(&top).is_none());
        Sheet::new(1).unwrap();
    }
}
