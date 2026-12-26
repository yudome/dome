use crate::{Dome, color, motion, panel, size, space, text};
use kit::{Act, At, Box, Icon, Node, Overlay, Part, Text, Ui};
use source::json;

pub const SPEECH: Overlay<Dome> = Overlay::new("speech", card).at(At::Middle, At::End).gap(space::SPEECH_FAR).width(size::SPEECH).motion(motion::NONE).quiet().through(live);

fn live(s: &Dome) -> bool { matches!(s.live.data.speech.used.as_str(), "dictation" | "captions") }

pub fn changed(s: &Dome, act: &mut Act) { if live(s) || !s.live.data.speech.failure.is_empty() { act.open(&SPEECH) } else { act.close(&SPEECH) } }

fn card(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let (d, set, live) = (&s.live.data.speech, &s.live.data.settings, live(s));
    let captions = d.used == "captions";
    let title = if !live { &d.failure } else if captions { &set.speech_captions } else if d.phase == "reading" { &set.speech_reading } else { &set.speech_dictating };
    let words = if captions { d.captions.as_str() } else if live { "" } else { &d.kept };
    let sign = Box::row().center().square(size::GLYPH).child(Icon::glyph(set.icon_input.as_str()).size(size::GLYPH).color(if live { color::TEXT } else { color::MUTED }));
    let head = Box::row().fill_width().across(kit::Place::Start).gap(space::OUT).child(sign).child(Text::new(title.as_str()).style(text::SPEECH_HEAD).color(color::MUTED).wrap().grow());
    let level = live.then(|| Box::row().height(size::TAB_UNDER).width_share(d.level.clamp(0.0, 1.0)).color(color::TEXT));
    let ask = |what: &'static str| move |s: &mut Dome, _: &mut Act| s.link.call("speech", what, json!({}), |_| {});
    let keys = (!live).then(|| Box::row().gap(space::OUT).child(panel::button(&set.speech_dismiss, &set.speech_dismiss, false).on_press(ask("cancel"))).children((!d.kept.is_empty()).then(|| panel::primary(&set.speech_insert).on_press(ask("insert")))));
    Box::column().pad(space::OUT).gap(space::LOCK_GAP).child(head).children((!words.is_empty()).then(|| Text::new(words).style(text::SPEECH).wrap().fill_width())).children(level).children(keys).into()
}
