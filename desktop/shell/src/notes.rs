use crate::{Dome, alpha, color, data::Note, look, motion, panel, size, space, text, vmnotice};
use kit::{Act, At, Box, Icon, Image, Key, Node, Part, Place, Popup, Press, Run, Scroll, Side, Stand, Stroke, Text, Ui};
use source::json;
use std::time::Duration;

pub const NOTES: Popup<Dome> = panel::popup("notifications", notes, size::NOTES).stands(|s, screen, _| if panel::covered(s, screen) { Stand::Screen(Some(At::Middle), panel::free(s).1) } else { Stand::Bar }).on_key(keys).on_show(|s, on, act| { s.notes = Notes { heard: s.notes.heard, shows: s.notes.shows, open: on, ..Notes::default() }; if on { act.close(&TOAST) } });
pub const TOAST: Popup<Dome> = panel::popup("toast", toast, size::NOTES).at(At::End).slides(Side::Right).motion(motion::TOAST).quiet().stands(|s, screen, _| if panel::covered(s, screen) { Stand::Screen(None, panel::free(s).1) } else { Stand::Item });

const CALM: &str = "vm";
const AWAKE: &str = "Caffeine";

#[derive(Default)]
pub struct Notes { open: bool, cut: bool, at: Option<usize>, opened: Option<i64>, heard: Option<i64>, shows: u64 }

pub fn changed(s: &mut Dome, act: &mut Act) {
    let d = &s.live.data;
    if s.notes.opened.is_some_and(|id| d.notifications.list.iter().all(|n| n.id != id)) { s.notes.opened = None }
    s.notes.at = s.notes.at.and_then(|at| Some(at.min(d.notifications.list.len().checked_sub(1)?)));
    let now = d.notifications.seq;
    if s.notes.heard.replace(now).is_none_or(|before| before == now) { return }
    let Some(new) = d.notifications.list.iter().find(|n| n.id == d.notifications.last) else { return };
    if new.kind == CALM { let new = new.clone(); vmnotice::show(s, new, act); return }
    if s.notes.open { return }
    let stays = if new.timeout > 0 { new.timeout } else { d.settings.notify_timeout };
    act.open(&TOAST);
    s.notes.shows += 1;
    if new.urgent { return }
    let shows = s.notes.shows;
    s.far.after(Duration::from_millis(stays), move |s, act| if s.notes.shows == shows { act.close(&TOAST) });
}

fn newest(s: &Dome) -> impl DoubleEndedIterator<Item = &Note> + ExactSizeIterator { s.live.data.notifications.list.iter().rev() }

fn tell(s: &Dome, body: source::Value) { s.link.command("notifications", body) }

fn accept(s: &Dome, id: i64) {
    let Some(note) = newest(s).find(|n| n.id == id) else { return };
    if note.actions.iter().any(|a| a.key == "default") { tell(s, json!({ "invoke": { "id": id, "key": "default" } })) }
    tell(s, json!({ "dismiss": id }));
}

fn picked(s: &Dome) -> Option<i64> { s.notes.opened.or_else(|| newest(s).nth(s.notes.at?).map(|n| n.id)) }

fn keys(s: &mut Dome, k: &Stroke, act: &mut Act) -> bool {
    let set = &s.live.data.settings;
    let letter = match &k.key { Key::Text(t) => t.as_str(), _ => "" };
    let count = newest(s).len();
    match (&k.key, letter) {
        (Key::Up, _) | (_, "k") => if s.notes.opened.is_none() && count > 0 { s.notes.at = Some(s.notes.at.map_or(0, |at| at.saturating_sub(1))) },
        (Key::Down, _) | (_, "j") => if s.notes.opened.is_none() && count > 0 { s.notes.at = Some(s.notes.at.map_or(0, |at| (at + 1).min(count - 1))) },
        (Key::Right, _) | (_, "l") => if s.notes.opened.is_none() { s.notes.opened = picked(s) },
        (Key::Left, _) | (_, "h") if s.notes.opened.is_some() => s.notes.opened = None,
        (Key::Enter, _) => if let Some(id) = picked(s).or_else(|| newest(s).next().map(|n| n.id)) { accept(s, id); act.close(&NOTES) },
        (_, t) if !t.is_empty() && t == set.notify_dismiss_key => if let Some(id) = picked(s).or_else(|| newest(s).next().map(|n| n.id)) { s.notes.opened = None; tell(s, json!({ "dismiss": id })) },
        (_, t) if !t.is_empty() && t == set.notify_clear_key => { s.notes.at = None; tell(s, json!({ "dismissAll": true })) }
        _ => return false,
    }
    true
}

fn row(s: &Dome, ui: &Ui<Dome>, n: &Note, whole: bool, alone: bool) -> Box<Dome> {
    let set = &s.live.data.settings;
    let rich = n.message.iter().any(|r| r.bold || r.italic || r.underline) || n.message.len() > 1;
    let words: String = n.message.iter().map(|r| r.text.as_str()).collect();
    let most = |tall: f32| (((tall - set.notify_row_height) / look::tall(set.notify_app_font_size)).floor() as usize) + 1;
    let count = most(if whole { set.notify_visible_rows as f32 * set.notify_row_height } else { set.notify_row_height });
    let more = !whole && !alone && !rich && ui.lines(&words, text::NOTE, size::NOTE_WORDS) > count;
    let sign = if n.app_name == AWAKE { &set.icon_awake } else { &set.icon_bell };
    let picture: Node<Dome> = match s.photo(&n.picture) { Some(p) => Image::new(&p).cover().fill().into(), None => Icon::glyph(sign.as_str()).size(size::BELL).into() };
    let runs = n.message.iter().map(|r| Run { text: r.text.clone(), bold: r.bold, italic: r.italic, underline: r.underline });
    let message = if rich { Text::rich(runs).wrap() } else { Text::new(words).lines(count) }.style(text::NOTE).color(color::MUTED);
    let message = if whole { Box::column().child(message) } else { Box::column().height(size::NOTE_LINE).clip().child(message) };
    let column = Box::column().grow().gap(space::NOTE_ROWS).child(Box::row().height(size::HEADLINE).child(Text::new(n.headline.as_str()).style(text::HEADLINE))).child(message);
    let inside = Box::row().fill_width().pad_x(space::NOTE_SIDE).pad_y(space::NOTE_PAD).gap(space::NOTE_GAP).across(Place::Start)
        .child(Box::column().pad_top(space::NOTE_TOP).child(Box::row().center().square(size::NOTE_ICON).clip().child(picture)))
        .child(column)
        .child(Box::row().center().width(size::NOTE_MORE).height(size::NOTE_BODY).children(more.then(|| Icon::glyph(set.icon_right.as_str()).size(size::NOTE_ARROW))));
    let edge = Box::row().fill().along(Place::Start).children(n.urgent.then(|| Box::row().width(size::URGENT).fill_height().color(color::URGENT)));
    Box::layers().fill_width().alpha(if n.gone { alpha::PAST } else { alpha::FULL }).child(inside).child(edge)
}

fn arrow(glyph: &str) -> Box<Dome> { Box::row().center().square(size::NOTE_CUT).color(color::SURFACE).child(Icon::glyph(glyph).size(size::GLYPH)) }

fn rule() -> Box<Dome> { Box::row().fill_width().height(size::UNIT).color(color::RULE) }

fn card(s: &Dome, ui: &Ui<Dome>, at: usize, n: &Note) -> Press<Dome> {
    let (id, on) = (n.id, s.notes.at == Some(at));
    let lit = Box::row().fill().color(if on { color::HOVER } else { color::CLEAR }).motion(motion::HALF).alpha(if n.gone { alpha::PAST } else { alpha::FULL }).key(format!("lit {id}"));
    let lines = Box::column().fill().along(if at == 0 { Place::Apart } else { Place::End }).children((at == 0).then(rule)).child(rule());
    let inside = Box::layers().fill_width().height(size::NOTE).child(lit).child(row(s, ui, n, false, false).fill_height()).child(lines);
    Press::bare(n.headline.as_str(), inside).pointer_only().key(format!("note {id}")).on_press(move |s: &mut Dome, _| { s.notes.at = Some(at); s.notes.opened = Some(id); s.notes.cut = false })
}

fn notes(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let set = &s.live.data.settings;
    let room = |inside: Node<Dome>| Box::column().pad(space::NOTES).child(Box::layers().fill_width().height(size::NOTES_ROOM).clip().child(inside));
    if newest(s).len() == 0 {
        let empty = Box::column().fill().center().gap(space::PAIR).child(Icon::glyph(set.icon_bell.as_str()).size(size::EMPTY).color(color::DIM)).child(Box::row().height(size::LABEL).child(panel::label(set.notify_empty.as_str()).color(color::MUTED)));
        return room(empty.into()).into()
    }
    if let Some(n) = s.notes.opened.and_then(|id| newest(s).find(|n| n.id == id)) {
        let page = Press::bare(n.headline.as_str(), row(s, ui, n, true, false)).pointer_only().on_press(|s: &mut Dome, _| s.notes.opened = None);
        return room(Box::column().fill().along(Place::Start).child(Scroll::down(page).thumb().key(format!("whole {}", n.id))).into()).into()
    }
    let list = Scroll::down(Box::column().children(newest(s).enumerate().map(|(at, n)| card(s, ui, at, n)))).thumb().shows(s.notes.at, size::NOTE).key("notes").on_scroll(|s: &mut Dome, at, _| { let row = s.live.data.settings.notify_row_height.max(1.0); s.notes.cut = (at / row - (at / row).round()).abs() * row > 0.5 });
    let above = s.notes.cut.then(|| Box::row().fill().along(Place::End).across(Place::Start).child(arrow(&set.icon_up)));
    let below = (newest(s).len() >= set.notify_visible_rows).then(|| Box::row().fill().along(Place::End).across(Place::End).child(arrow(&set.icon_down)));
    room(Box::layers().fill().child(Box::column().fill().along(Place::Start).child(list)).children(above).children(below).into()).into()
}

fn toast(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let Some(n) = newest(s).next() else { return Node::empty() };
    let id = n.id;
    let inside = Box::column().pad(space::NOTES).child(Box::column().height(size::NOTE).child(row(s, ui, n, false, true).fill_height()));
    Press::bare(n.headline.as_str(), inside).pointer_only().on_press(move |s: &mut Dome, act| { accept(s, id); act.close(&TOAST) }).into()
}
