use crate::{Dome, alpha, color, data::Entry, motion, size, space, widgets};
use kit::{Bar, Box, Node, Part, Place, Press, Side, Ui};

pub const BAR: Bar<Dome> = Bar::new("bar", bar).thick(size::BAR).side_by(|s| if s.live.data.bar.position == "bottom" { Side::Bottom } else { Side::Top });

fn bar(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let d = &s.live.data;
    if !d.settled() { return Node::empty() }
    let here = widgets::Here::new(s, ui.screen());
    let widget = |e: &Entry| widgets::draw(s, e, &here);
    let row = |all: &[Entry], gap| Box::row().across(Place::End).gap(gap).children(all.iter().filter_map(widget));
    let middle = &d.bar.center;
    let anchor = middle.iter().position(|e| e.id == d.bar.center_anchor).filter(|i| widget(&middle[*i]).is_some());
    let center: Node<Dome> = match anchor {
        Some(i) => Box::around(row(&middle[..i], space::BAR_GAP).pad_right(space::BAR_GAP), widget(&middle[i]), row(&middle[i + 1..], space::BAR_GAP).pad_left(space::BAR_GAP)).across(Place::End).fill().into(),
        None => row(middle, space::BAR_GAP).along(Place::Middle).fill().into(),
    };
    let sides = Box::row().fill().along(Place::Apart).across(Place::End).pad_x(space::BAR_SIDE).pad_bottom(space::BAR_INSET).child(row(&d.bar.left, space::BAR_GAP)).child(row(&d.bar.right, space::STAT_GAP));
    let (hides, slides) = (here.covered && !d.settings.bar_fullscreen_slide, here.covered && d.settings.bar_fullscreen_slide);
    let below = d.bar.position == "bottom";
    let inside = Box::layers().fill()
        .child(Press::bare("Bar", Box::row().fill()).on_press(|_: &mut Dome, act| act.close_all()).on_double(|s, _| s.bare()))
        .child(Box::layers().fill().child(sides).child(Box::row().fill().pad_bottom(space::BAR_INSET).child(center)).alpha(if hides { alpha::NONE } else { alpha::FULL }).motion(motion::FADE));
    let plate = Box::row().fill().color(if d.ink.bare || hides { color::CLEAR } else { color::SURFACE }).motion(motion::FADE).child(inside.fill());
    let away = if slides { space::AWAY } else { space::NONE };
    let edges = Box::row().fill().pad_x(space::BAR_EDGE);
    let edges = if below { edges.pad_bottom(space::BAR_EDGE) } else { edges.pad_top(space::BAR_EDGE) };
    let edges = edges.child(plate).motion(motion::SLIDE);
    if below { edges.shift_y(away) } else { edges.shift_up(away) }.into()
}
