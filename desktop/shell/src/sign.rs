use crate::{Dome, color, greetd, motion, panel, space, text};
use kit::{Act, At, Box, Layer, Node, Overlay, Part, Text, Ui};
use source::json;

pub const SIGN: Overlay<Dome> = Overlay::new("remote-sign", sign).at(At::Middle, At::Start).gap(space::OUT).layer(Layer::Overlay).on_every_screen().motion(motion::NONE).quiet().stays();

pub const COVER: Overlay<Dome> = Overlay::new("remote-cover", cover).full().bare().layer(Layer::Overlay).on_every_screen().motion(motion::NONE).quiet().stays().through(|_| true);

pub fn changed(s: &Dome, act: &mut Act) {
    let far = &s.live.data.remote;
    if far.cover.is_empty() { act.close(&COVER) } else { act.open(&COVER) }
    if far.sign.is_empty() || !far.cover.is_empty() { act.close(&SIGN) } else { act.open(&SIGN) }
}

fn cover(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let far = &s.live.data.remote;
    if ui.screen().name == far.cover { return Box::row().into() }
    let words = |t: &str| Text::new(t).style(text::LABEL).color(color::COVER_INK);
    Box::column().fill().center().gap(space::OUT).color(color::COVER).child(words(&far.sign)).child(words("Hold Esc for 3 seconds to disconnect")).into()
}

fn sign(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let who = s.live.data.remote.sign.as_str();
    let end = panel::button("Disconnect", "Disconnect", false).on_press(|s: &mut Dome, _| if s.guard.greets.is_some() { greetd::disconnect() } else { s.link.command("remote", json!({ "disconnect": true })) });
    Box::row().center().pad(space::OUT).gap(space::OUT).child(panel::label(who)).child(end).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_stays_while_someone_is_connected_and_draws_nothing_when_still() {
        let mut s = kit::Stage::shell(crate::shell(), kit::Room::default(), 1.0);
        s.act(|s, act| { s.live.data.remote.sign = "laptop is connected to this PC remotely".into(); changed(s, act); act.close_all(); });
        s.idle_draws(2.0);
        assert_eq!(s.idle_draws(3.0), 0);
        assert!(s.is_open("remote-sign"));
    }

    #[test]
    fn the_login_screen_shows_the_sign_too() {
        let mut s = kit::Stage::shell(crate::greeter(), kit::Room::default(), 1.0);
        s.act(|s, act| { s.live.data.remote.sign = "laptop is connected to this PC remotely".into(); changed(s, act) });
        assert!(s.is_open("remote-sign") && s.is_open("greeter"));
    }

    #[test]
    fn a_hidden_screen_is_black_and_the_other_one_stays_clear() {
        let mut s = kit::Stage::shell(crate::shell(), kit::Room::default(), 1.0);
        s.act(|s, act| { s.live.data.remote.sign = "laptop is connected to this PC remotely".into(); s.live.data.remote.cover = "DOME".into(); changed(s, act) });
        assert!(s.is_open("remote-cover") && !s.is_open("remote-sign"));
        s.act(|s, act| { s.live.data.remote.cover.clear(); changed(s, act) });
        assert!(!s.is_open("remote-cover") && s.is_open("remote-sign"));
    }
}
