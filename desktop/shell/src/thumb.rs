use crate::{Dome, color, data::Shot, line, motion, panel, size};
use kit::{Act, Board, Box, Image, Node, Overlay, Part, Picture, Press, Pull, Ui};
use source::json;
use std::{path::Path, time::Duration};

pub const THUMB: Overlay<Dome> = Overlay::new("screenshot-thumb", thumb).full().motion(motion::POPUP).quiet().on_screen(|s| s.thumb.shot.as_ref().map(|t| t.monitor.clone()));

#[derive(Default)]
pub struct Thumb { shot: Option<Shot>, seen: Option<Shot>, picture: Option<Picture>, by: (f32, f32), swipes: bool, over: bool, held: bool, turn: u64 }

pub fn changed(s: &mut Dome, act: &mut Act) {
    let d = &s.live.data.screenshot;
    let latest = d.latest.clone().filter(|t| d.after == "thumbnail" && !t.path.is_empty());
    if s.thumb.seen == latest { return }
    s.thumb.seen.clone_from(&latest);
    let Some(shot) = latest else { hide(s, act); return };
    let most = (d.thumb.size * 2.0).max(1.0) as u32;
    let (far, path) = (s.far.clone(), shot.path.clone());
    std::thread::spawn(move || {
        let picture = Picture::file(Path::new(&path), most).map_err(|why| eprintln!("{why}")).ok();
        far.change(move |s: &mut Dome, _| if s.thumb.shot.as_ref().is_some_and(|t| t.path == path) { s.thumb.picture = picture });
    });
    s.thumb = Thumb { shot: Some(shot), seen: s.thumb.seen.take(), over: s.thumb.over, turn: s.thumb.turn, ..Thumb::default() };
    act.open(&THUMB);
    wait(s);
}

fn hide(s: &mut Dome, act: &mut Act) { s.thumb.turn += 1; act.close(&THUMB) }

fn wait(s: &mut Dome) {
    s.thumb.turn += 1;
    let (turn, ms) = (s.thumb.turn, s.live.data.screenshot.thumb.ms);
    if ms == 0 || s.thumb.over || s.thumb.held { return }
    s.far.after(Duration::from_millis(ms), move |s, act| if s.thumb.turn == turn { hide(s, act) });
}

fn away(s: &mut Dome, act: &mut Act) { s.link.command("screenshot", json!({ "dismiss": true })); hide(s, act) }

fn sides(s: &Dome) -> (f32, f32) {
    let corner = &s.live.data.screenshot.thumb.corner;
    (if corner.contains("Right") { 1.0 } else { -1.0 }, if corner.contains("bottom") { 1.0 } else { -1.0 })
}

fn pulled(s: &mut Dome, how: Pull, act: &mut Act) {
    let (right, down) = sides(s);
    match how {
        Pull::To(0.0, 0.0) => s.thumb.held = true,
        Pull::To(x, y) if s.thumb.swipes || x * right + y * down >= 0.0 => { s.thumb.swipes = true; s.thumb.by = ((x * right).max(0.0) * right, (y * down).max(0.0) * down) }
        Pull::To(..) => if let Some(shot) = &s.thumb.shot { act.give(Path::new(&shot.path)) },
        Pull::Dropped | Pull::Ended => {
            let swiped = std::mem::take(&mut s.thumb.swipes) && how == Pull::Dropped;
            (s.thumb.held, s.thumb.by) = (false, (0.0, 0.0));
            if swiped { away(s, act) } else { wait(s) }
        }
    }
}

fn thumb(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let Some(shot) = &s.thumb.shot else { return Node::empty() };
    let (set, screen) = (&s.live.data.settings, ui.screen());
    let long = s.live.data.screenshot.thumb.size.max(1.0);
    let aspect = if shot.width > 0.0 && shot.height > 0.0 { shot.width / shot.height } else { 1.0 };
    let (wide, tall) = if aspect >= 1.0 { (long, long / aspect) } else { (long * aspect, long) };
    let (right, down) = sides(s);
    let shown = ui.here();
    let seat = |way: f32, room: f32, own: f32| match (way > 0.0, shown) { (true, true) => room - set.gaps_out - own, (true, false) => room, (false, true) => set.gaps_out, (false, false) => -own };
    let side = set.app_chip_height.min(wide).min(tall);
    let cross = panel::sign("Dismiss", &set.icon_close, size::CHIP, size::ICON, color::MUTED, s.thumb.over).on_press(away);
    let cross = Box::row().fill().color(if s.thumb.over { color::RAISED } else { color::CLEAR }).child(cross);
    let card = Box::layers().fill().child(Box::row().fill().color(color::RAISED).border(line::ART, color::RULE)).children(s.thumb.picture.as_ref().map(|p| Image::new(p).fill())).child(Board::new().over([wide - side, 0.0, side, side], cross).fill());
    let press = Press::bare("Open", card).pointer_only().fill().key("shot")
        .on_hover(|s: &mut Dome, on, _| { s.thumb.over = on; wait(s) })
        .on_press(|s: &mut Dome, act| { s.link.command("screenshot", json!({ "open": true })); hide(s, act) })
        .on_pull(size::CHIP, pulled);
    let pulls = if s.thumb.swipes { motion::NONE } else { motion::GLIDE };
    let inside = Board::new().glides("shot pulled", [s.thumb.by.0, s.thumb.by.1, wide, tall], pulls, press).fill();
    Board::new().glides("shot card", [seat(right, screen.width, wide), seat(down, screen.height, tall), wide, tall], motion::GLIDE, inside).fill().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Corners;
    use kit::{Room, Stage, Surface};

    fn stage() -> Stage<Dome> {
        source::pretend();
        source::still();
        let mut s = Stage::shell(crate::shell(), Room::default(), 1.0);
        assert!(s.wait(Duration::from_secs(5), |s| s.live.data.settings.app_chip_height > 0.0));
        s.act(|s, act| {
            s.live.data.screenshot = data(Some("/tmp/one.png"));
            changed(s, act);
        });
        s.settle();
        s
    }

    fn data(path: Option<&str>) -> crate::data::Screenshot {
        crate::data::Screenshot { latest: path.map(|p| Shot { path: p.into(), width: 1600.0, height: 800.0, monitor: "sim".into() }), after: "thumbnail".into(), thumb: Corners { ms: 60_000, corner: "bottomRight".into(), size: 220.0 } }
    }

    #[test]
    fn the_shot_rests_in_its_corner_and_a_swipe_to_the_corner_sends_it_away() {
        let mut s = stage();
        let [x, y, w, h] = s.rect("shot card").unwrap();
        assert_eq!([x, y, w, h], [1280.0 - 8.0 - 220.0, 800.0 - 8.0 - 110.0, 220.0, 110.0]);
        s.move_to(x + 50.0, y + 50.0);
        s.hold(x + 50.0, y + 50.0);
        s.move_to(x + 90.0, y + 50.0);
        s.move_to(x + 95.0, y + 40.0);
        assert_eq!(s.state().thumb.by, (45.0, 0.0), "it follows only toward its corner");
        s.release(x + 95.0, y + 40.0);
        assert!(!s.is_open(THUMB.id()) && s.state().thumb.by == (0.0, 0.0));
        s.act(|s, act| changed(s, act));
        assert!(!s.is_open(THUMB.id()), "the same shot stays away");
        s.act(|s, act| { s.live.data.screenshot = data(Some("/tmp/two.png")); changed(s, act) });
        assert!(s.is_open(THUMB.id()));
    }

    #[test]
    fn a_press_opens_the_shot() {
        let mut s = stage();
        let (x, y) = s.middle("shot").unwrap();
        assert!(s.catches(x, y) && !s.catches(x - 300.0, y), "only the shot takes the mouse, the rest goes to the window below");
        s.press_at(x, y);
        assert!(!s.is_open(THUMB.id()));
    }
}
