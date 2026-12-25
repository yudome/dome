use crate::{Dome, color, data::{Line, Process}, motion, size, space, text};
use kit::{At, Box, Color, Icon, Image, Node, Part, Place, Popup, Press, Screen, Size, Stand, Text, Ui};

pub const fn popup(name: &'static str, view: fn(&Dome, &mut Ui<Dome>) -> Node<Dome>, width: Size) -> Popup<Dome> {
    Popup::new(name, view).width(width).gap(space::HANG).edges(space::SIDE_START, space::SIDE_END).motion(motion::POPUP).still().stands(|s, screen, name| if covered(s, screen) { Stand::Screen(None, free(s).1) } else { seat(s, name) })
}

pub fn covered(s: &Dome, screen: &Screen) -> bool { s.live.data.workspaces.fullscreen.contains(&screen.name) }

fn seat(s: &Dome, name: &str) -> Stand {
    let id = match name { "calendar" => "clock", "notifications" => "notify", other => other };
    if s.live.data.bar.center.iter().any(|e| e.id == id) { Stand::Bar } else { Stand::Item }
}

pub fn free(s: &Dome) -> (At, At) {
    let at = &s.live.data.settings.popup_pos;
    (if at.contains("left") { At::Start } else if at.contains("right") { At::End } else { At::Middle }, if at.contains("bottom") { At::End } else { At::Start })
}

pub const fn afloat(popup: Popup<Dome>) -> Popup<Dome> { popup.stands(|s, screen, name| if covered(s, screen) { let (x, y) = free(s); Stand::Screen(Some(x), y) } else { seat(s, name) }) }

pub fn label(words: impl Into<String>) -> Text { Text::new(words).style(text::LABEL) }

pub fn value(words: impl Into<String>) -> Text { Text::new(words).style(text::VALUE).across(Place::End) }

pub fn pair(tall: Size, left: impl Into<Node<Dome>>, right: &str) -> Box<Dome> {
    Box::row().height(tall).gap(space::PAIR).child(Box::row().grow().height(tall).child(left)).child(value(right))
}

pub fn inset(inside: impl Into<Node<Dome>>) -> Box<Dome> { Box::column().pad_x(space::PANEL_PAD).child(inside) }

pub fn page(title: &str, total: &str, detail: &str) -> Box<Dome> {
    let page = Box::column().pad_y(space::PANEL_PAD).gap(space::PANEL_GAP).child(inset(pair(size::LABEL, label(title), total)));
    if detail.is_empty() { page } else { page.child(inset(Box::row().height(size::LABEL).child(label(detail)))) }
}

pub fn band(title: &str) -> Node<Dome> {
    Box::row().height(size::BAND).center().color(color::RAISED).child(label(title)).into()
}

pub fn lines(all: &[Line], tall: Size) -> impl Iterator<Item = Box<Dome>> { all.iter().map(move |l| inset(pair(tall, label(l.label.as_str()), &l.text))) }

pub fn processes(s: &Dome, all: &[Process], most: usize) -> impl Iterator<Item = Box<Dome>> {
    all.iter().take(most).map(|p| {
        let picture: Node<Dome> = s.picture(&p.picture).map(|p| Image::new(&p).square(size::APP)).into();
        let name = Box::row().fill_width().gap(space::PAIR).child(Box::row().width(size::APP).height(size::APP).child(picture)).child(label(p.name.as_str()).grow());
        inset(pair(size::PROCESS, name, &p.value_text)).key(format!("process {}", p.pid))
    })
}

pub fn sign(name: &str, glyph: &str, room: Size, size: Size, ink: Color, shown: bool) -> Press<Dome> {
    let icon = Icon::glyph(glyph).size(size).color(if shown { ink } else { color::GONE }).motion(motion::POPUP);
    Press::new(name, Box::row().center().square(room).child(icon)).hover_color(color::PICKED).held_color(color::PICKED).motion(motion::TOGGLE).pointer_only().key(name)
}
