use kit::{Box, Node, Text, color, space};

fn view(s: &State, _: &mut Ui<State>) -> Node<State> {
    Box::row().color(color::SURFACE).gap(space::SMALL).child(Text::new(s.name.clone())).child(Meter(s.level)).into()
}
