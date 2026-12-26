use kit::{At, Box, Color, Enter, Frame, Node, Overlay, Part, Press, Shell, Text, Ui};

kit::theme!("themes/dock.toml");

const APPS: [(&str, Color); 5] = [("Files", color::FILES), ("Web", color::WEB), ("Mail", color::MAIL), ("Music", color::MUSIC), ("Notes", color::NOTES)];

struct Dock { running: [bool; 5], notes: Vec<(usize, String)>, made: usize }

const DOCK: Overlay<Dock> = Overlay::new("dock-apps", dock).at(At::Middle, At::End).quiet().from_start().on_every_screen().bare();
const NOTES: Overlay<Dock> = Overlay::new("dock-notes", notes).at(At::End, At::Start).width(size::FIELD).quiet().bare();

fn app(s: &Dock, i: usize) -> Node<Dock> {
    let (name, tint) = APPS[i];
    let tile = Box::layers().square(size::APP).radius(radius::LARGE).color(tint).child(Text::new(&name[..1]).style(text::LETTER).color(color::ON_ACCENT));
    let dot = Box::row().square(size::DOT).radius(radius::ROUND).color(if s.running[i] { color::TEXT } else { color::CLEAR });
    Press::new(name, Box::column().across(kit::Place::Middle).gap(space::TINY).pad(space::TINY).radius(radius::LARGE).child(tile).child(dot))
        .tip(name)
        .on_press(move |s: &mut Dock, act| {
            s.running[i] = !s.running[i];
            s.made += 1;
            s.notes.push((s.made, format!("{name} {}", if s.running[i] { "started" } else { "stopped" })));
            if s.notes.len() > 3 { s.notes.remove(0); }
            act.open(&NOTES);
        })
        .into()
}

fn dock(s: &Dock, _: &mut Ui<Dock>) -> Node<Dock> {
    Frame::new(Box::row().gap(space::TINY).children((0..APPS.len()).map(|i| app(s, i)))).pad(space::SMALL).into()
}

fn notes(s: &Dock, _: &mut Ui<Dock>) -> Node<Dock> {
    Box::column().gap(space::SMALL).children(s.notes.iter().map(|(made, what)| {
        let made = *made;
        Press::new(format!("Dismiss {what}"), Box::column().child(Frame::new(Text::new(what.clone()))))
            .key(format!("note-{made}"))
            .enter(Enter::FromRight, motion::SPRING)
            .on_press(move |s: &mut Dock, act| {
                s.notes.retain(|n| n.0 != made);
                if s.notes.is_empty() { act.close(&NOTES) }
            })
    })).into()
}

fn main() {
    run::start(Shell::new("dock", |_| Dock { running: [true, false, true, false, false], notes: vec![], made: 0 }).theme(&THEMES[0]).overlay(&DOCK).overlay(&NOTES));
}
