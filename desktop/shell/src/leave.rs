use crate::{Dome, alpha, color, motion, size, space, text};
use kit::{Act, Box, Icon, Key, Node, Overlay, Part, Press, Size, Space, Text, Ui};
use source::json;

pub const LEAVE: Overlay<Dome> = Overlay::new("powermenu", menu).veil(color::VEIL, motion::VEIL).motion(motion::POPUP).on_show(|s, on, _| if on { s.leave = 0 }).on_key(|s, k, act| {
    let letter = match &k.key { Key::Text(t) => t.as_str(), _ => "" };
    let all = s.live.data.settings.power_actions.len().max(1);
    match (&k.key, letter) {
        (Key::Left | Key::Up, _) | (_, "h" | "k") => s.leave = (s.leave + all - 1) % all,
        (Key::Right | Key::Down, _) | (_, "l" | "j") => s.leave = (s.leave + 1) % all,
        (Key::Enter, _) => run(s, s.leave, act),
        _ => return false,
    }
    true
});

fn run(s: &mut Dome, n: usize, act: &mut Act) {
    s.link.command("launcher", json!({ "power": n }));
    act.close(&LEAVE);
}

pub struct Cell { pub room: Size, pub icon: Size, pub lit: Size, pub high: Size, pub gap: Space }

pub fn cell(name: &str, glyph: &str, key: String, on: bool, c: &Cell) -> Press<Dome> {
    let lit = Box::row().square(c.lit).color(color::HOVER).alpha(if on { alpha::LIT } else { alpha::UNLIT }).motion(motion::HALF).key(format!("lit {key}"));
    let sign = Box::layers().square(c.room).child(lit).child(Icon::glyph(glyph).size(c.icon));
    let label = Box::row().center().height(c.high).child(Text::new(if on { name } else { "" }).style(text::LEAVE));
    Press::new(name, Box::column().width(c.room).gap(c.gap).child(sign).child(label)).key(key).hover_color(color::CLEAR).held_color(color::CLEAR).pointer_only()
}

const CELL: Cell = Cell { room: size::LEAVE_CELL, icon: size::LEAVE_ICON, lit: size::LEAVE_LIT, high: size::LEAVE_NAME, gap: space::LEAVE_GAP };

fn menu(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let cells = s.live.data.settings.power_actions.iter().enumerate().map(|(n, a)| {
        cell(&a.name, &a.glyph, format!("leave {n}"), n == s.leave, &CELL).on_hover(move |s: &mut Dome, on, _| if on { s.leave = n }).on_press(move |s: &mut Dome, act| run(s, n, act))
    });
    Box::row().pad(space::LEAVE_PAD).children(cells).into()
}
