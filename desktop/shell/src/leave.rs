use crate::{Dome, alpha, color, motion, size, space, text};
use kit::{Act, Box, Icon, Key, Node, Overlay, Part, Press, Text, Ui};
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

fn menu(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let cells = s.live.data.settings.power_actions.iter().enumerate().map(|(n, a)| {
        let on = n == s.leave;
        let lit = Box::row().square(size::LEAVE_LIT).color(color::HOVER).alpha(if on { alpha::LIT } else { alpha::UNLIT }).motion(motion::HALF).key(format!("lit {n}"));
        let sign = Box::layers().square(size::LEAVE_CELL).child(lit).child(Icon::glyph(a.glyph.as_str()).size(size::LEAVE_ICON));
        let name = Text::new(if on { a.name.as_str() } else { "" }).style(text::LEAVE);
        let inside = Box::column().width(size::LEAVE_CELL).gap(space::LEAVE_GAP).child(sign).child(Box::row().center().height(size::LEAVE_NAME).child(name));
        Press::new(a.name.as_str(), inside).key(format!("leave {n}")).hover_color(color::CLEAR).held_color(color::CLEAR).pointer_only().on_hover(move |s: &mut Dome, on, _| if on { s.leave = n }).on_press(move |s: &mut Dome, act| run(s, n, act))
    });
    Box::row().pad(space::LEAVE_PAD).children(cells).into()
}
