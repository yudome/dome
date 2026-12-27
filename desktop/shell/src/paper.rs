use crate::{Dome, data};
use kit::{Act, Box, Clip, Image, Layer, Node, Overlay, Part, Picture, Still, Ui, Video};
use std::path::Path;

pub const PAPER: Overlay<Dome> = Overlay::new("paper", draw).full().quiet().layer(Layer::Background).on_every_screen().known_as("yudae-wallpaper").draws_when(|s| s.paper.turn);

const WIDEST: u32 = 3840;

#[derive(Default)]
pub struct Hung { shown: Option<data::Paper>, paused: bool, back: Back, turn: u64 }

#[derive(Default)]
enum Back { #[default] Plain, Picture(Picture), Video(Clip) }

pub fn changed(s: &mut Dome, act: &mut Act) {
    let mut now = s.live.data.ink.paper.clone();
    let paused = now.as_mut().is_some_and(|p| std::mem::take(&mut p.paused));
    if std::mem::replace(&mut s.paper.paused, paused) != paused && let Back::Video(clip) = &s.paper.back { clip.hold(paused) }
    if s.paper.shown == now { return }
    s.paper.shown = now;
    s.paper.turn += 1;
    let Some(p) = &s.paper.shown else {
        s.paper.back = Back::Plain;
        return act.close(&PAPER);
    };
    s.paper.back = if p.video {
        let still = (!p.again).then(|| Still { at: p.still, settle_ms: p.settle_ms, curve: p.curve });
        let path = p.path.clone();
        let clip = Clip::play(Path::new(&p.path), still, move || eprintln!("wallpaper: {path} does not play"));
        if paused { clip.hold(true) }
        Back::Video(clip)
    } else {
        Picture::file(Path::new(&p.path), WIDEST).map_or_else(|why| { eprintln!("wallpaper: {why}"); Back::Plain }, Back::Picture)
    };
    act.open(&PAPER);
}

fn draw(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let drawn: Option<Node<Dome>> = match &s.paper.back {
        Back::Plain => None,
        Back::Picture(p) => Some(Image::new(p).cover().fill().into()),
        Back::Video(clip) => Some(Video::new(clip).fill().into()),
    };
    Box::layers().fill().children(drawn).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_on_the_desktop_draws_once() {
        let mut s = kit::Stage::shell(crate::shell(), kit::Room::default(), 1.0);
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/glyphs/mono.png");
        s.act(|s, act| {
            s.live.data.ink.paper = Some(data::Paper { path: path.into(), ..Default::default() });
            changed(s, act);
        });
        s.idle_draws(2.0);
        assert_eq!(s.idle_draws(3.0), 0);
        s.act(|s, act| {
            s.live.data.ink.paper = None;
            changed(s, act);
            assert!(matches!(s.paper.back, Back::Plain));
        });
    }
}
