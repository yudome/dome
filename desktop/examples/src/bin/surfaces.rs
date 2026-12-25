use kit::{At, Bar, Box, Field, Icon, Input, Lock, LockNews, Node, Overlay, Part, Place, Popup, Press, Shell, Text, Ui, color, icon, radius, size, space, text};

struct Demo { presses: usize, code: Field, news: String }

const TOP: Bar<Demo> = Bar::new("demo-bar", bar);
const LEFT: Popup<Demo> = Popup::new("demo-left", left).width(size::FIELD);
const RIGHT: Popup<Demo> = Popup::new("demo-right", right).width(size::PANEL);
const PANEL: Overlay<Demo> = Overlay::new("demo-panel", panel).width(size::PANEL);
const NOTE: Overlay<Demo> = Overlay::new("demo-note", note).at(At::End, At::End).quiet().from_start().on_every_screen();
const LOCK: Lock<Demo> = Lock::new("demo-lock", lock);

fn chip(name: &str, label: String, on: bool) -> Press<Demo> {
    Press::new(name, Box::row().pad_x(space::SMALL).fill_height().center().radius(radius::SMALL).color(if on { color::PRESSED } else { color::SURFACE }).child(Text::new(label)))
}

fn bar(s: &Demo, ui: &mut Ui<Demo>) -> Node<Demo> {
    Box::row().fill().color(color::SURFACE).pad(space::TINY).along(Place::Apart)
        .child(chip("Left", "Left".into(), ui.is_open(&LEFT)).opens(&LEFT))
        .child(Text::new(format!("{} at {} pressed {}", ui.screen().name, ui.scale(), s.presses)).style(text::VALUE))
        .child(Box::row().fill_height().gap(space::TINY)
            .child(chip("Panel", "Panel".into(), ui.is_open(&PANEL)).on_press(|_, act| act.toggle(&PANEL)))
            .child(chip("Lock", "Lock".into(), false).on_press(|_, act| act.lock()))
            .child(chip("Right", "Right".into(), ui.is_open(&RIGHT)).opens(&RIGHT)))
        .into()
}

fn left(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    Box::column().gap(space::SMALL)
        .child(Text::new("From the left").style(text::HEADING))
        .child(Press::new("Count", Box::row().center().height(size::CONTROL).radius(radius::MEDIUM).color(color::RAISED).child(Text::new(format!("Pressed {}", s.presses)))).on_press(|s: &mut Demo, _| s.presses += 1))
        .into()
}

fn right(_: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    Box::column().gap(space::SMALL).child(Text::new("From the right").style(text::HEADING)).children((1..=5).map(|i| Text::new(format!("Row {i}")))).into()
}

fn panel(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    Box::column().gap(space::MEDIUM).child(Text::new("Panel").style(text::TITLE)).child(Input::new("Type here", &s.code, |s: &mut Demo| &mut s.code).focused()).into()
}

fn note(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    Box::row().gap(space::SMALL).child(Icon::new(icon::CHECK)).child(Text::new(s.news.clone())).into()
}

fn lock(s: &Demo, ui: &mut Ui<Demo>) -> Node<Demo> {
    Box::layers().fill().color(color::BACKGROUND)
        .child(Box::column().width(size::FIELD).gap(space::MEDIUM)
            .child(Text::new(format!("Locked on {}", ui.screen().name)).style(text::TITLE))
            .child(Input::new("Type open", &s.code, |s: &mut Demo| &mut s.code).focused().on_submit(|s, act| if s.code.text() == "open" { act.unlock() })))
        .into()
}

fn main() {
    run::start(Shell::new("demo", |_| Demo { presses: 0, code: Field::new(""), news: "Ready".into() })
        .bar(&TOP).popup(&LEFT).popup(&RIGHT).overlay(&PANEL).overlay(&NOTE).lock(&LOCK)
        .on_lock(|s, news, _| { s.code = Field::new(""); s.news = match news { LockNews::Locked => "Locked".into(), LockNews::Unlocked => "Unlocked".into(), LockNews::Refused(why) => why, LockNews::Lost => "Lost".into() } }));
}
