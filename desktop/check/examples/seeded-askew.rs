use kit::{Bar, Box, Icon, Node, Part, Shell, Text, Ui, color, icon, size, space};

struct Demo;

const TOP: Bar<Demo> = Bar::new("top", top);

fn chip() -> Box<Demo> { Box::row().center().square(size::BAR).color(color::RAISED) }

fn top(_: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    Box::row().fill().gap(space::SMALL)
        .child(chip().child(Text::new("ok"))).child(chip().child(Icon::new(icon::CHECK))).child(chip().child(Text::new("×")))
        .child(chip().child(Text::new("a").shift_y(space::HAIR)))
        .child(chip().child(Icon::new(icon::CHECK).shift_up(space::HAIR)))
        .child(chip().child(Text::new("a").shift_x(space::HAIR)))
        .child(Box::row().height(size::BAR).pad_top(space::HAIR).color(color::RAISED).child(Text::new("a")))
        .into()
}

fn main() { run::start(Shell::new("seeded", |_| Demo).bar(&TOP)); }
