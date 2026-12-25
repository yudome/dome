use crate::{Dome, color, line, motion, panel, size, space, text};
use kit::{Act, Box, Enter, Icon, Image, Key, Node, Part, Picture, Place, Popup, Press, Stroke, Text, Ui};
use std::path::Path;

pub const MEDIA: Popup<Dome> = panel::popup("media", media, size::MEDIA).on_key(keys);

#[derive(Default)]
pub struct Cover { path: String, now: Option<Picture>, before: Option<Picture> }

pub fn changed(s: &mut Dome, act: &mut Act) {
    let media = &s.live.data.media;
    if !media.wanted { act.close(&MEDIA) }
    if s.cover.path == media.picture { return }
    let path = media.picture.clone();
    s.cover.path.clone_from(&path);
    if path.is_empty() { s.cover = Cover::default(); return }
    let (far, most) = (s.far.clone(), (s.live.data.settings.media_art_height * 2.0) as u32);
    std::thread::spawn(move || {
        let picture = Picture::file(Path::new(&path), most).map_err(|why| eprintln!("{why}")).ok();
        far.change(move |s: &mut Dome, _| if s.cover.path == path { s.cover.before = std::mem::replace(&mut s.cover.now, picture) });
    });
}

fn send(s: &Dome, what: &str) { s.link.command("media", what) }

fn keys(s: &mut Dome, k: &Stroke, _: &mut Act) -> bool {
    match &k.key {
        Key::Left => send(s, "previous"),
        Key::Right => send(s, "next"),
        Key::Text(t) if t == "h" => send(s, "previous"),
        Key::Text(t) if t == "l" => send(s, "next"),
        Key::Text(t) if t == " " => send(s, "playPause"),
        Key::Enter => send(s, "playPause"),
        _ => return false,
    }
    true
}

fn button(glyph: &str, name: &str, what: &'static str) -> Press<Dome> {
    Press::new(name, Box::row().center().square(size::MEDIA_BUTTON).child(Icon::glyph(glyph).size(size::MEDIA_GLYPH))).hover_color(color::PICKED).held_color(color::PICKED).motion(motion::TOGGLE).pointer_only().key(what)
        .on_press(move |s: &mut Dome, _| send(s, what))
}

fn art(s: &Dome) -> Box<Dome> {
    let c = &s.cover;
    let shown = |p: &Picture| Image::new(p).cover().fill();
    let empty = c.now.is_none().then(|| Icon::glyph(s.live.data.settings.icon_app.as_str()).size(size::ART_ICON));
    Box::layers().height(size::ART)
        .child(Box::row().fill().color(color::RAISED))
        .child(empty)
        .child(c.before.as_ref().filter(|_| c.now.is_some()).map(shown))
        .child(c.now.as_ref().map(|p| shown(p).key(format!("cover {}", c.path)).enter(Enter::Fade, motion::POPUP)))
        .child(Box::row().fill().border(line::ART, color::RULE))
}

fn media(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let (m, set) = (&s.live.data.media, &s.live.data.settings);
    let words = |words: &str| Text::new(words).across(Place::Middle).fill_width();
    let by = [m.artist.as_str(), m.album.as_str()].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" - ");
    let title = Box::row().height(size::TITLE).child(words(if m.title.is_empty() { &set.media_empty } else { &m.title }).style(text::TITLE));
    let mut page = Box::column().pad(space::PANEL_PAD).gap(space::MEDIA_ROW).child(art(s))
        .child(Box::column().gap(space::MEDIA_LINE).child(title).children((!by.is_empty()).then(|| Box::row().height(size::LABEL).child(words(&by).style(text::LABEL)))));
    if m.known {
        page = page.child(panel::pair(size::LABEL, panel::label(m.elapsed.as_str()), &m.total))
            .child(Box::row().height(size::MEDIA_BAR).color(color::DIM).child(Box::row().height(size::MEDIA_BAR).width_share(m.percent / 100.0).color(color::TEXT)));
    }
    if !m.name.is_empty() {
        let play = button(if m.playing { &set.icon_pause } else { &set.icon_play }, "Play", "playPause");
        page = page.child(Box::row().center().gap(space::MEDIA_BUTTONS).child(button(&set.icon_prev, "Previous", "previous")).child(play).child(button(&set.icon_next, "Next", "next")));
    }
    page.into()
}
