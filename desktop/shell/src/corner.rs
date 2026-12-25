use crate::{Dome, color, line, motion, space, text};
use kit::{Act, Box, Layer, Node, Overlay, Part, Place, Text, Ui};

pub const CORNERS: Overlay<Dome> = Overlay::new("corners", draw).full().motion(motion::NONE).quiet().layer(Layer::Top).through(|_| true);

pub fn changed(s: &Dome, act: &mut Act) { if s.live.data.plugins.shell.is_empty() { act.close(&CORNERS) } else { act.open(&CORNERS) } }

fn draw(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let d = &s.live.data;
    let agent = if d.agent_name.is_empty() { "yudae" } else { &d.agent_name };
    let stack = |at: &'static str, side: Place| Box::column().across(side).gap(space::OUT).children(d.plugins.shell.iter().filter(move |c| c.at == at).map(move |c| {
        Box::row().pad_x(space::OUT).pad_y(space::CORNER).color(color::GLASS).border(line::HAIR, color::DIM).child(Text::new(c.text.replace("{agent}", agent)).style(text::LABEL).color(color::MUTED)).key(format!("corner {}", c.id))
    }));
    let row = |y: &'static str, across: Place| {
        let (left, right) = if y == "top" { ("top-left", "top-right") } else { ("bottom-left", "bottom-right") };
        Box::row().fill_width().along(Place::Apart).across(across).child(stack(left, Place::Start)).child(stack(right, Place::End))
    };
    Box::column().fill().along(Place::Apart).pad_x(space::CORNER_X).pad_y(space::CORNER_Y).child(row("top", Place::Start)).child(row("bottom", Place::End)).into()
}

#[cfg(test)]
mod tests {
    use crate::data::Badge;

    #[test]
    fn a_plugin_puts_its_line_in_its_corner() {
        let mut s = kit::Stage::shell(crate::shell(), kit::Room::default(), 1.0);
        s.act(|s, act| {
            s.live.data.agent_name = "Helper".into();
            s.live.data.plugins.shell = vec![Badge { id: "badge".into(), at: "bottom-left".into(), text: "{agent}".into() }];
            super::changed(s, act);
        });
        s.wait(std::time::Duration::from_millis(100), |_| false);
        assert!(s.is_open("corners"));
        assert_eq!(s.rect("corner badge").expect("it is drawn")[0], 24.0);
        s.act(|s, act| { s.live.data.plugins.shell.clear(); super::changed(s, act) });
        assert!(!s.is_open("corners"));
    }
}
