use kit::{Bar, Box, Node, Part, Shader, Shell, Text, Ui, color, effect};

struct Demo;

const TOP: Bar<Demo> = Bar::new("top", top);

fn top(_: &Demo, _: &mut Ui<Demo>) -> Node<Demo> { Box::row().fill().child(Text::new("Busy")).child(Shader::new(effect::DUSK).color(color::TEXT).color(color::ACCENT).moving().fill()).into() }

fn main() { run::start(Shell::new("seeded", |_| Demo).bar(&TOP)); }
