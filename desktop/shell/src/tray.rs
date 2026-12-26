use crate::{Dome, color, data::{Pick, TrayItem}, line, motion, panel, size, space};
use kit::{Act, Box, Icon, Node, Part, Popup, Press, Ui};
use source::json;

pub const MENU: Popup<Dome> = panel::loose("tray-menu", menu).line(line::ART).spreads();

#[derive(Default)]
pub struct Tray { pub open: bool, pub key: String, path: Vec<i64> }

pub fn turn(s: &mut Dome, act: &mut Act) {
    s.tray.open = !s.tray.open;
    if !s.tray.open { act.close(&MENU) }
}

pub fn use_item(s: &mut Dome, t: &TrayItem, button: i32, menu: bool, act: &mut Act) {
    if !menu || !t.has_menu { return s.link.command("tray", json!({ "key": t.key, "activate": button })) }
    s.tray = Tray { open: true, key: t.key.clone(), path: vec![] };
    s.link.command("tray", json!({ "key": t.key, "open": true }));
    act.open(&MENU);
}

fn over(s: &mut Dome, depth: usize, pick: Option<i64>) {
    s.tray.path.truncate(depth);
    s.tray.path.extend(pick);
}

fn row(s: &Dome, p: &Pick, depth: usize) -> Press<Dome> {
    let (id, more, open) = (p.id, p.has_children, s.tray.path.get(depth) == Some(&p.id));
    let set = &s.live.data.settings;
    let sign = if p.check_state == 2 { &set.launcher_icon_active } else if more { &set.icon_right } else { "" };
    let lead = !p.icon.is_empty();
    let words = Box::row().grow().pad_right(if lead { space::NOTES } else { space::NONE }).child(panel::label(p.text.as_str()));
    let mut all = Box::row().fill_width().height(size::CHIP).color(if open { color::HOVER } else { color::CLEAR });
    all = if lead { all.pad_left(space::MENU_SIDE).child(Box::row().square(size::GLYPH)).child(words.pad_left(space::PAIR)) } else { all.pad_left(space::MENU_LEFT).child(words) };
    all = if sign.is_empty() { all.pad_right(space::MENU_FAR) } else { all.pad_right(space::MENU_SIDE).gap(space::MENU_GAP).child(Box::row().center().square(size::GLYPH).child(Icon::glyph(sign).size(size::GLYPH))) };
    Press::new(p.text.as_str(), all).key(place(depth, id)).hover_color(color::HOVER).held_color(color::HOVER).motion(motion::NONE).off(!p.enabled)
        .on_hover(move |s: &mut Dome, on, _| if on { over(s, depth, more.then_some(id)) })
        .on_press(move |s: &mut Dome, act| {
            if more { return over(s, depth, (s.tray.path.get(depth) != Some(&id)).then_some(id)) }
            s.link.command("tray", json!({ "key": s.tray.key, "menu": id }));
            act.close(&MENU);
        })
}

fn place(depth: usize, id: i64) -> String { format!("menu {depth} {id}") }

fn list(s: &Dome, all: &[Pick], depth: usize) -> Box<Dome> {
    Box::column().least_width(size::MENU).pad_y(space::NOTES).children(all.iter().filter(|p| p.visible).map(|p| -> Node<Dome> {
        if !p.is_separator { return row(s, p, depth).into() }
        Box::column().pad_y(space::NOTES).child(Box::row().fill_width().height(size::MENU_LINE).color(color::RULE)).into()
    }))
}

fn menu(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let Some(item) = s.live.data.tray.iter().find(|t| t.key == s.tray.key) else { return Node::empty() };
    let mut all = &item.menu;
    for (n, id) in s.tray.path.iter().enumerate() {
        let Some(p) = all.iter().find(|p| p.id == *id && p.has_children) else { break };
        all = &p.children;
        let edge = Box::row().fill().border(line::ART, color::RULE);
        ui.flap(&place(n, *id), space::NOTES, Box::layers().child(Box::row().pad_x(space::NOTES).child(list(s, all, n + 1))).child(edge));
    }
    list(s, &item.menu, 0).into()
}
