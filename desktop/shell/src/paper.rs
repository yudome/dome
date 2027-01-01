use crate::{Dome, data, motion};
use kit::{Act, Box, Clip, Enter, Image, Layer, Node, Overlay, Part, Picture, Still, Ui, Video};
use std::{collections::BTreeMap, path::Path, time::Duration};

pub const PAPER: Overlay<Dome> = Overlay::new("paper", draw).full().quiet().layer(Layer::Background).on_every_screen().known_as("yudae-wallpaper").draws_when(|s| s.paper.turn);

pub const WIDEST: u32 = 3840;

#[derive(Default)]
pub struct Hung { walls: BTreeMap<String, Panel>, held: bool, serial: u64, turn: u64 }

#[derive(Default)]
struct Panel { shown: data::Paper, layers: Vec<(u64, Back)> }

#[derive(Clone)]
enum Back { Picture(Picture), Video(Clip) }

pub fn changed(s: &mut Dome, act: &mut Act) {
    let papers = &s.live.data.ink.papers;
    let held = s.live.data.lockscreen.locked || papers.iter().any(|p| p.paused);
    let gone = s.paper.walls.len();
    s.paper.walls.retain(|output, _| papers.iter().any(|p| p.output == *output));
    if s.paper.walls.len() != gone { s.paper.turn += 1 }
    for paper in papers {
        let next = data::Paper { paused: false, ..paper.clone() };
        let under = s.paper.walls.get("").and_then(|p| p.layers.last()).cloned().filter(|_| next.fade && !s.paper.walls.contains_key(&next.output));
        let panel = s.paper.walls.entry(next.output.clone()).or_default();
        if panel.shown == next { continue }
        panel.shown = next.clone();
        s.paper.serial += 1;
        s.paper.turn += 1;
        if !next.fade { panel.layers.clear() }
        panel.layers.extend(under);
        panel.layers.drain(..panel.layers.len().saturating_sub(2));
        panel.layers.extend(hang(&next, held).map(|back| (s.paper.serial, back)));
        if next.fade {
            let (output, serial) = (next.output.clone(), s.paper.serial);
            s.far.after(Duration::from_millis(s.live.data.settings.wallpaper_transition_ms as u64), move |s, _| settled(&mut s.paper, &output, serial));
        }
    }
    if std::mem::replace(&mut s.paper.held, held) != held {
        for (_, back) in s.paper.walls.values().flat_map(|p| &p.layers) {
            if let Back::Video(clip) = back { clip.hold(held) }
        }
    }
    if s.paper.walls.is_empty() { act.close(&PAPER) } else { act.open(&PAPER) }
}

fn hang(p: &data::Paper, held: bool) -> Option<Back> {
    if !p.video {
        return Picture::file(Path::new(&p.path), WIDEST).map_err(|why| eprintln!("wallpaper: {why}")).ok().map(Back::Picture);
    }
    let still = (!p.again).then(|| Still { at: p.still, settle_ms: p.settle_ms, curve: p.curve });
    let path = p.path.clone();
    let clip = Clip::play(Path::new(&p.path), still, p.volume, move || eprintln!("wallpaper: {path} does not play"));
    if held { clip.hold(true) }
    Some(Back::Video(clip))
}

fn settled(hung: &mut Hung, output: &str, serial: u64) {
    let Some(panel) = hung.walls.get_mut(output).filter(|p| p.layers.last().is_some_and(|(at, _)| *at == serial)) else { return };
    panel.layers.drain(..panel.layers.len() - 1);
    hung.turn += 1;
}

fn draw(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let panel = s.paper.walls.get(&ui.screen().name).or_else(|| s.paper.walls.get(""));
    let layers = panel.into_iter().flat_map(|p| p.layers.iter().map(move |(serial, back)| {
        let key = format!("paper {serial}");
        let fade = p.shown.fade;
        match back {
            Back::Picture(picture) => fading(Image::new(picture).cover().fill().key(key), fade),
            Back::Video(clip) => fading(Video::new(clip).fill().key(key), fade),
        }
    }));
    Box::layers().fill().children(layers).into()
}

fn fading<P: Part + Into<Node<Dome>>>(part: P, fade: bool) -> Node<Dome> {
    if fade { part.enter(Enter::Fade, motion::WALL).into() } else { part.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(output: &str, fade: bool) -> data::Paper {
        let dir = std::env::var("DOME_SHELL_DATA").unwrap_or_else(|_| option_env!("DOME_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")).to_string());
        data::Paper { output: output.into(), path: format!("{dir}/assets/glyphs/mono.png"), fade, ..Default::default() }
    }

    #[test]
    fn a_picture_on_the_desktop_draws_once() {
        let mut s = kit::Stage::shell(crate::shell(), kit::Room::default(), 1.0);
        s.act(|s, act| {
            s.live.data.ink.papers = vec![picture("", false)];
            changed(s, act);
        });
        s.idle_draws(2.0);
        assert_eq!(s.idle_draws(3.0), 0);
        s.act(|s, act| {
            s.live.data.ink.papers.clear();
            changed(s, act);
            assert!(s.paper.walls.is_empty());
        });
    }

    #[test]
    fn a_fade_keeps_the_old_picture_until_the_new_one_has_landed() {
        let mut s = kit::Stage::shell(crate::shell(), kit::Room::default(), 1.0);
        s.act(|s, act| {
            s.live.data.ink.papers = vec![picture("", true)];
            changed(s, act);
            s.live.data.ink.papers = vec![picture("", true), picture("DP-1", false)];
            changed(s, act);
            s.live.data.ink.papers[0].still = 1.0;
            changed(s, act);
            assert_eq!(s.paper.walls[""].layers.len(), 2);
            assert_eq!(s.paper.walls["DP-1"].layers.len(), 1);
            for rev in 2..6 {
                s.live.data.ink.papers = vec![data::Paper { rev, ..picture("", true) }, picture("DP-1", false), picture("DP-2", true)];
                changed(s, act);
            }
            assert_eq!((s.paper.walls[""].layers.len(), s.paper.walls["DP-2"].layers.len()), (3, 2), "old layers do not pile up, and a new screen fades over the shared one");
            s.live.data.ink.papers = vec![picture("", true), picture("DP-1", false)];
            s.paper.walls.clear();
            changed(s, act);
            s.live.data.ink.papers[0].rev = 1;
            changed(s, act);
            let last = s.paper.walls[""].layers[1].0;
            settled(&mut s.paper, "", last - 1);
            assert_eq!(s.paper.walls[""].layers.len(), 2, "a stale timer drops nothing");
            settled(&mut s.paper, "", last);
            assert_eq!(s.paper.walls[""].layers.len(), 1);
        });
    }
}
