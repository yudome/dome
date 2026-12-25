use crate::{Dome, color, look, panel, size, space, text};
use kit::{Box, Color, Icon, Image, Key, Node, Part, Place, Popup, Text, Ui};
use source::Value;

pub const GITHUB: Popup<Dome> = panel::afloat(panel::popup("github", github, size::GITHUB)).on_key(|s, k, _| { let mine = k.key == Key::Text("r".into()); if mine { s.link.say(source::json!({ "refresh": true })) } mine });

const LEVELS: [Color; 5] = [color::LEVEL_0, color::LEVEL_1, color::LEVEL_2, color::LEVEL_3, color::LEVEL_4];

fn cell(level: usize) -> Box<Dome> { Box::row().square(size::CONTRIB).color(LEVELS[level.min(LEVELS.len() - 1)]) }

fn small(words: &str) -> Text { Text::new(words).style(text::NOTE).color(color::MUTED) }

pub fn hint(line: &str) -> Box<Dome> {
    let (key, rest) = line.split_once(' ').unwrap_or(("", line));
    let word = |words: &str, ink: Color| (!words.is_empty()).then(|| Text::new(words).style(text::CAPTION).color(ink).within(size::CAPTION));
    Box::row().height(size::CAPTION).gap(space::HINT).children(word(key, color::TEXT)).children(word(rest, color::MUTED))
}

fn github(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let (g, set) = (&s.live.data.github, &s.live.data.settings);
    let who = match (g.login.as_str(), g.status.as_str()) { ("", "") => "looking for your GitHub user".into(), ("", why) => why.into(), (name, _) => format!("@{name}") };
    let picture: Node<Dome> = match s.photo(&g.avatar) { Some(p) => Image::new(&p).cover().fill().into(), None => Icon::glyph(set.icon_github.as_str()).size(size::AVATAR_SIGN).into() };
    let person = Box::row().fill_width().height(size::AVATAR).gap(space::NOTE_GAP)
        .child(Box::row().center().square(size::AVATAR).color(color::RAISED).clip().child(picture))
        .child(panel::label(who).grow())
        .children((g.total > 0).then(|| panel::label(format!("{} this year", g.total)).across(Place::End)));
    let step = set.contrib_cell + set.contrib_gap;
    let base = ((4.0 * look::step(set.notify_app_font_size) + set.contrib_gap) / step).ceil() as u16;
    let legend = Box::row().fill_width().height(size::CONTRIB)
        .child(Box::row().width(size::CONTRIB_STEP.times(base)).child(small("less")))
        .children((0..LEVELS.len()).map(|i| Box::row().width(size::CONTRIB_STEP).child(cell(i))))
        .child(small("more"));
    let grid = Box::column().gap(space::CONTRIB).children(g.grid.chunks(set.contrib_weeks.max(1)).map(|row| Box::row().gap(space::CONTRIB).children(row.iter().map(|day| match day {
        Value::Null => Box::row().square(size::CONTRIB),
        day => cell(day["level"].as_u64().unwrap_or(0) as usize),
    }))));
    let foot = Box::row().fill_width().height(size::CAPTION).gap(space::BAR_GAP)
        .children((!g.updated.is_empty()).then(|| Text::new(format!("Updated {}", g.updated)).style(text::CAPTION).color(color::MUTED).within(size::CAPTION)))
        .children(set.hints.then(|| hint(if g.fetched > 0.0 { &set.contrib_refresh_hint } else { &set.contrib_fetch_hint })));
    Box::column().pad(space::PANEL_PAD).gap(space::GITHUB).child(person).child(legend).children((!g.grid.is_empty()).then_some(grid)).child(foot).into()
}
