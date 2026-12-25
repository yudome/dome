use crate::{Dome, launcher::more, panel, rows, size, space, text, color};
use kit::{Box, Image, Node, Part, Passage, Place, Scroll};

pub fn name(s: &Dome) -> String { format!("clip {}", s.launch.now.clip.id) }

pub fn pane(s: &Dome) -> Node<Dome> {
    let clip = &s.launch.now.clip;
    let lines = clip.caption.iter().filter(|l| !l.is_empty()).map(|l| Box::row().fill_width().height(size::LABEL).child(panel::label(l.as_str()).color(color::MUTED).across(Place::Middle).grow()));
    let body: Node<Dome> = if clip.path.is_empty() {
        let words = Passage::new(clip.pages.iter().map(|p| (p.text.clone(), p.tail.clone()))).style(text::LAUNCH_SMALL).on_pick(|s: &mut Dome, text, _| s.launch.picked = text);
        Scroll::down(words).key(name(s)).by_notch(size::LAUNCH_ROW).near_end(3.0, |s: &mut Dome, _| more(s)).fill().into()
    } else { s.sized(&clip.path, CLIP_PIXELS).map(|p| Image::new(&p).fill()).into() };
    let view = Box::column().fill_height().width(size::LAUNCH_CLIP).pad(space::LAUNCH_TEXT).child(Box::column().grow().clip().child(body)).children(lines);
    let list = Box::row().width(size::LAUNCH_LIST).child(rows::list(s));
    Box::row().fill_width().height(size::LAUNCH_ROW.times(crate::launcher::shows(s) as u16)).gap(space::LAUNCH_GAP).child(list).child(view).into()
}

pub const CLIP_PIXELS: u32 = 720;
