use crate::{Dome, alpha, color, data::Row, launcher::{choose, pick, shows}, line, motion, rows::{hex, nothing}, size, space, text};
use kit::{Box, Carousel, Choice, Icon, Image, Node, Part, Picture, Place, Text, Ui};
use std::path::Path;

pub const TILE_PIXELS: u32 = 960;
const BACKDROP_PIXELS: u32 = 281;
const NEAR: usize = 4;

pub fn near(s: &Dome) -> Vec<String> {
    let l = &s.launch;
    let count = l.now.results.len();
    if !l.carousel() || count == 0 { return vec![] }
    let mut all: Vec<_> = (0..=2 * NEAR).map(|i| &l.now.results[(l.at + count * NEAR + i - NEAR) % count].thumb).filter(|t| !t.is_empty()).cloned().collect();
    all.sort();
    all.dedup();
    all
}

pub fn load(s: &mut Dome) {
    for path in near(s) {
        let key = (path, TILE_PIXELS);
        if s.pictures.borrow().contains_key(&key) { continue }
        s.pictures.borrow_mut().insert(key.clone(), None);
        let far = s.far.clone();
        std::thread::spawn(move || {
            let tile = Picture::file(Path::new(&key.0), key.1).map_err(|why| eprintln!("{why}")).ok();
            far.change(move |s: &mut Dome, _| { s.pictures.borrow_mut().insert(key, tile); });
        });
    }
    let wanted = s.launch.row().filter(|_| s.launch.carousel()).map(|r| r.thumb.clone()).unwrap_or_default();
    if s.launch.behind == wanted { return }
    s.launch.behind.clone_from(&wanted);
    if wanted.is_empty() { s.launch.backdrop = None; return }
    let (far, reach) = (s.far.clone(), (s.live.data.settings.wallpaper_backdrop_blur * 64.0 / 16.0).round() as u32);
    std::thread::spawn(move || {
        let back = Picture::blurred_file(Path::new(&wanted), BACKDROP_PIXELS, reach).map_err(|why| eprintln!("{why}")).ok();
        far.change(move |s: &mut Dome, _| if s.launch.behind == wanted { s.launch.backdrop = back });
    });
}

fn tile(r: &Row, picture: Option<&Picture>) -> Node<Dome> {
    let back = Box::layers().fill().color(hex(&r.surface, color::RAISED));
    if !r.thumb.is_empty() { return back.children(picture.map(|p| Image::new(p).cover().fill())).into() }
    if !r.accents.is_empty() {
        let band = r.accents.iter().map(|a| Box::row().grow().fill_height().color(hex(a, color::CLEAR)));
        return Box::column().fill().along(Place::End).color(hex(&r.surface, color::RAISED)).child(Box::row().fill_width().height(size::LAUNCH_BAND).children(band)).into()
    }
    Box::row().fill().center().color(hex(&r.surface, color::RAISED)).pad_x(space::TILE_PAD).child(Text::new(r.name.as_str()).style(text::LAUNCH).color(color::MUTED).across(Place::Middle)).into()
}

pub fn carousel(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let l = &s.launch;
    if l.now.results.is_empty() { return nothing(s) }
    let held = l.row();
    let pictures = s.pictures.borrow();
    let tiles: Vec<_> = l.now.results.iter().map(|r| (r.clone(), pictures.get(&(r.thumb.clone(), TILE_PIXELS)).cloned().flatten())).collect();
    let marks: Vec<_> = l.now.results.iter().map(|r| r.active).collect();
    let choice = Choice::new(l.now.page.as_str(), l.now.results.len(), l.at).on_choose(choose).on_open(pick);
    let glyph = s.live.data.settings.launcher_icon_active.clone();
    let reel = Carousel::new(choice, move |i| tile(&tiles[i].0, tiles[i].1.as_ref())).tile(size::LAUNCH_TILE, size::LAUNCH_TILE_HIGH).ring(line::TILE, color::TEXT).motion(motion::TURN).over(move |i| {
        let mark = marks[i].then(|| Box::row().center().square(size::LAUNCH_MARK_BOX).color(color::SURFACE).child(Icon::glyph(glyph.as_str()).size(size::LAUNCH_MARK)));
        Box::column().fill().along(Place::End).across(Place::End).children(mark).into()
    });
    let name = Box::row().fill_width().center().height(size::LAUNCH_CAPTION).pad_x(space::LAUNCH_PAD).child(Text::new(held.map_or("", |r| &r.name)).style(text::LAUNCH).across(Place::Middle));
    let front = Box::column().fill().child(reel.fill_width().grow()).child(name);
    let back = Box::row().fill().color(hex(held.map_or("", |r| &r.surface), color::SURFACE));
    Box::layers().clip().fill_width().height(size::LAUNCH_ROW.times(shows(s) as u16)).child(back).children(l.backdrop.as_ref().map(|p| Image::new(p).cover().fill())).child(Box::row().fill().color(color::SURFACE.at(alpha::TILE))).child(front).into()
}

fn mark(s: &Dome, on: bool) -> Node<Dome> {
    Box::row().center().square(size::LAUNCH_TICK).children(on.then(|| Icon::glyph(s.live.data.settings.launcher_icon_active.as_str()).size(size::LAUNCH_MARK))).into()
}

fn line(all: Box<Dome>) -> Box<Dome> { all.pad_x(space::LAUNCH_PAD).gap(space::LAUNCH_TEXT) }

pub fn colors(s: &Dome, r: &Row) -> Box<Dome> {
    let chip = Box::row().center().width(size::LAUNCH_CHIP).height(size::LAUNCH_CHIP_HIGH).color(hex(&r.surface, color::SURFACE)).child(Text::new("Aa").style(text::LAUNCH_HINT).color(hex(&r.foreground, color::TEXT)));
    let swatches = Box::row().children(r.accents.iter().map(|a| Box::row().width(size::LAUNCH_SWATCH).height(size::LAUNCH_CHIP_HIGH).color(hex(a, color::CLEAR))));
    line(Box::row().child(chip).child(Text::new(r.name.as_str()).style(text::LAUNCH).grow()).child(swatches).child(mark(s, r.active)))
}

pub fn font(s: &Dome, r: &Row) -> Box<Dome> { line(Box::row().child(Text::new(r.name.as_str()).style(text::LAUNCH).shown_in(r.name.as_str()).grow()).child(mark(s, r.active))) }
