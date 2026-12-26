use crate::{Dome, color, motion, size, space, text};
use kit::{Act, Box, Image, Key, Node, Overlay, Part, Seat, Stroke, Text, Ui};
use source::json;
use std::time::{Duration, Instant};

pub const SWITCH: Overlay<Dome> = Overlay::new("switcher", card).known_as("launcher").motion(motion::POPUP).seat(|_| Seat::Middle)
    .on_show(|s, on, _| { s.switch.open = on; if on { s.switch.at = 1 } })
    .on_super(|s, on, act| if !on { go(s, act) })
    .on_key(keys);

#[derive(Default)]
pub struct Switch { pub open: bool, at: usize, wide: std::cell::Cell<usize>, stepped: Option<Instant> }

fn at(s: &Dome) -> usize { s.switch.at.min(s.live.data.windows.list.len().saturating_sub(1)) }

pub fn call(s: &mut Dome, act: &mut Act) { if s.switch.open { step(s, 1) } else if !s.live.data.windows.list.is_empty() { act.open(&SWITCH) } }

fn go(s: &mut Dome, act: &mut Act) {
    if let Some(w) = s.live.data.windows.list.get(at(s)) { s.link.command("launcher", json!({ "activate": w.id })) }
    act.close(&SWITCH);
}

fn step(s: &mut Dome, by: isize) {
    let wait = Duration::from_millis(s.live.data.settings.window_step_ms);
    if s.switch.stepped.is_some_and(|t| t.elapsed() < wait) { return }
    s.switch.stepped = Some(Instant::now());
    let count = s.live.data.windows.list.len().max(1) as isize;
    s.switch.at = (at(s) as isize + by).rem_euclid(count) as usize;
}

pub fn walk(s: &mut Dome, way: &str) {
    let wide = s.switch.wide.get().max(1) as isize;
    match way { "Left" => step(s, -1), "Right" => step(s, 1), "Up" => step(s, -wide), "Down" => step(s, wide), _ => {} }
}

fn keys(s: &mut Dome, k: &Stroke, act: &mut Act) -> bool {
    match &k.key {
        Key::Enter => go(s, act),
        Key::Text(t) if t == " " => go(s, act),
        Key::Tab | Key::Right => step(s, 1),
        Key::Left => step(s, -1),
        Key::Up => walk(s, "Up"),
        Key::Down => walk(s, "Down"),
        _ => return false,
    }
    true
}

fn card(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let (set, all, at) = (&s.live.data.settings, &s.live.data.windows, at(s));
    let page = Box::column().pad(space::LAUNCH_PAD).gap(space::SWITCH_GAP);
    let name = |words: &str| Text::new(words).style(text::SWITCH).height(size::SWITCH_NAME);
    if all.list.is_empty() { return page.child(Box::row().center().height(size::SWITCH_CELL).child(Text::new(all.empty.as_str()).style(text::LAUNCH).color(color::MUTED))).child(name("")).into() }
    let room = (ui.screen().width - set.windows_row_margin) / set.windows_grid_cell.max(1.0);
    let wide = (room as usize).clamp(1, all.list.len());
    s.switch.wide.set(wide);
    let cells: Vec<_> = all.list.iter().enumerate().map(|(i, w)| {
        let lit = Box::row().center().square(size::SWITCH_LIT).color(if i == at { color::HOVER } else { color::CLEAR });
        Box::row().center().square(size::SWITCH_CELL).child(lit.child(Box::row().square(size::SWITCH_ICON).children(s.photo(&w.picture).map(|p| Image::new(&p).square(size::SWITCH_ICON)))))
    }).collect();
    let mut cells = cells.into_iter();
    let lines = (0..all.list.len().div_ceil(wide)).map(|_| Box::row().children(cells.by_ref().take(wide).collect::<Vec<_>>()));
    let title = name(&all.list[at].name).under(at, size::SWITCH_CELL, wide);
    page.child(Box::column().children(lines.collect::<Vec<_>>())).child(title).into()
}
