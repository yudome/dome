use crate::{Dome, color, data::{Line, Process}, motion, size, space, text};
use kit::{At, Box, Color, Icon, Image, Node, Part, Place, Popup, Press, Remote, Screen, Size, Stand, Text, Ui};
use std::time::{Duration, Instant};

pub const fn popup(name: &'static str, view: fn(&Dome, &mut Ui<Dome>) -> Node<Dome>, width: Size) -> Popup<Dome> {
    loose(name, view).width(width)
}

pub const fn loose(name: &'static str, view: fn(&Dome, &mut Ui<Dome>) -> Node<Dome>) -> Popup<Dome> {
    Popup::new(name, view).layer("tooltip").gap(space::HANG).edges(space::SIDE_START, space::SIDE_END).motion(motion::POPUP).still().stands(|s, screen, name| if covered(s, screen) { Stand::Screen(None, free(s).1) } else { seat(s, name) })
}

const HOLD: Duration = Duration::from_millis(1800);

#[derive(Default)]
pub struct Brief { pub over: bool, seen: String, until: Option<Instant> }

impl Brief {
    pub fn notice(&mut self, far: &Remote<Dome>, what: &str) { if self.seen != what { self.seen = what.into(); self.wake(far) } }
    pub fn wake(&mut self, far: &Remote<Dome>) { self.until = Some(Instant::now() + HOLD); far.after(HOLD, |_, _| {}); }
    pub fn shown(&self) -> bool { self.over || self.until.is_some_and(|t| Instant::now() < t) }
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

pub fn meter(share: f32, ink: Color) -> Box<Dome> {
    Box::row().fill_width().height(size::MEDIA_BAR).color(color::DIM).child(Box::row().height(size::MEDIA_BAR).width_share(share.clamp(0.0, 1.0)).color(ink))
}

pub fn band(title: &str) -> Node<Dome> {
    Box::row().fill_width().height(size::BAND).center().color(color::RAISED).child(label(title)).into()
}

pub fn lines(all: &[Line], tall: Size) -> impl Iterator<Item = Box<Dome>> { all.iter().map(move |l| inset(pair(tall, label(l.label.as_str()), &l.text))) }

pub fn processes(s: &Dome, all: &[Process], most: usize) -> impl Iterator<Item = Box<Dome>> {
    all.iter().take(most).map(|p| {
        let picture: Node<Dome> = s.picture(&p.picture).map(|p| Image::new(&p).square(size::APP)).into();
        let name = Box::row().fill_width().gap(space::PAIR).child(Box::row().width(size::APP).height(size::APP).child(picture)).child(label(p.name.as_str()).grow());
        inset(pair(size::PROCESS, name, &p.value_text)).key(format!("process {}", p.pid))
    })
}

#[derive(Clone, Copy, Default)]
pub struct Tone { pub picked: bool, pub on: bool, pub dim: bool }

pub fn stripe(name: &str, picked: bool, inside: Box<Dome>) -> Press<Dome> {
    let over = if picked { color::PICKED } else { color::HOVER };
    Press::new(name, inside.height(size::BAND).pad_x(space::ROW_INSET).gap(space::LIST_GAP).color(if picked { color::PICKED } else { color::CLEAR })).hover_color(over).held_color(over).motion(motion::TOGGLE)
}

pub fn row(name: &str, glyph: &str, tone: Tone, tail: impl IntoIterator<Item = Node<Dome>>) -> Press<Dome> {
    let ink = if tone.dim && !tone.picked { color::MUTED } else { color::TEXT };
    let (back, sign) = if tone.on { (color::TEXT, color::SURFACE) } else { (color::CLEAR, ink) };
    let lead = Box::row().center().square(size::LEAD).color(back).child(Icon::glyph(glyph).size(size::GLYPH).color(sign));
    stripe(name, tone.picked, Box::row().fill_width().child(lead).child(label(name).color(ink).grow()).children(tail)).pointer_only()
}

pub fn chip(name: &str, glyph: &str, on: bool, over: bool) -> Press<Dome> {
    let ink = if on || over { color::TEXT } else { color::MUTED };
    Press::new(name, Box::row().center().square(size::PILL).color(if on { color::HOVER } else { color::CLEAR }).child(Icon::glyph(glyph).size(size::GLYPH).color(ink))).hover_color(color::PICKED).held_color(color::PICKED).motion(motion::TOGGLE).pointer_only()
}

pub fn button(name: &str, words: &str, picked: bool) -> Press<Dome> {
    Press::new(name, Box::row().center().height(size::CHIP).pad_x(space::CHIP).color(if picked { color::HOVER } else { color::RAISED }).child(label(words))).hover_color(color::TRACK).held_color(color::TRACK).motion(motion::TOGGLE).pointer_only()
}

pub fn primary(name: &str) -> Press<Dome> {
    Press::new(name, Box::row().center().height(size::CHIP).pad_x(space::CHIP).color(color::TEXT).child(label(name).color(color::SURFACE))).hover_color(color::TEXT).held_color(color::TEXT)
}

pub fn toggle(name: &str, on: bool) -> Press<Dome> {
    let (back, knob) = if on { (color::TEXT, color::SURFACE) } else { (color::TRACK, color::TEXT) };
    let over = if on { color::TEXT } else { color::PICKED };
    let knob = Box::row().fill().pad(space::PILL_PAD).children(on.then(|| Box::row().width(size::PILL_KNOB))).child(Box::row().square(size::PILL_KNOB).color(knob).motion(motion::SETTLE_ON).key(format!("{name} knob")));
    Press::new(name, Box::row().width(size::SWITCH).height(size::PILL).color(back).motion(motion::TOGGLE).child(knob)).checked(on).hover_color(over).held_color(over).motion(motion::TOGGLE).key(format!("{name} switch"))
}

pub fn last(s: &Dome, screen: &Screen, _: &str) -> Stand { if covered(s, screen) { Stand::Screen(None, free(s).1) } else { Stand::End } }

pub fn spot(name: &str, line: Box<Dome>, words: &str, picked: bool) -> Press<Dome> {
    let word = Box::row().height(size::SPOT).pad_left(space::SPOT).color(if picked { color::HOVER } else { color::CLEAR }).motion(motion::HALF).key(format!("spot {name}")).child(value(words));
    Press::bare(name, line.child(Box::row().grow().along(Place::End).child(word)))
}

pub fn pill(s: &Dome, id: &'static str, slots: &[(&String, &str)], now: usize, pick: fn(&mut Dome, usize)) -> Box<Dome> {
    let count = slots.len() as u16;
    let slots = slots.iter().enumerate().map(|(i, (sign, name))| {
        let tone = if i == now { color::PILL_INK } else if s.slot == Some((id, i)) { color::TEXT } else { color::PILL_FADED };
        let hover = if i == now { color::CLEAR } else { color::PICKED };
        Press::new(*name, Box::row().center().square(size::PILL_KNOB).child(Icon::glyph(sign.as_str()).size(size::PILL_GLYPH).color(tone))).hover_color(hover).held_color(hover).motion(motion::TOGGLE).pointer_only().key(format!("{id} {i}"))
            .on_hover(move |s: &mut Dome, on, _| if on { s.slot = Some((id, i)) } else if s.slot == Some((id, i)) { s.slot = None })
            .on_press(move |s: &mut Dome, _| pick(s, i))
    });
    let knob = Box::row().fill().child(Box::row().width(size::PILL_KNOB.times(now as u16))).child(Box::row().square(size::PILL_KNOB).color(color::TEXT).motion(motion::SETTLE_ON).key(format!("{id} knob")));
    Box::row().height(size::PILL).pad_x(space::PILL_PAD).color(color::HOVER).child(Box::layers().width(size::PILL_KNOB.times(count)).height(size::PILL_KNOB).child(knob).child(Box::row().fill().children(slots)))
}

pub fn sign(name: &str, glyph: &str, room: Size, size: Size, ink: Color, shown: bool) -> Press<Dome> {
    let icon = Icon::glyph(glyph).size(size).color(if shown { ink } else { color::GONE }).motion(motion::POPUP);
    Press::new(name, Box::row().center().square(room).child(icon)).hover_color(color::PICKED).held_color(color::PICKED).motion(motion::TOGGLE).pointer_only().key(name)
}
