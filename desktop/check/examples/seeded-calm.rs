use kit::{Bar, Box, Node, Part, Place, Shell, Text, Ui};

struct Demo;

const TOP: Bar<Demo> = Bar::new("top", top);

fn top(_: &Demo, _: &mut Ui<Demo>) -> Node<Demo> { Box::row().fill().along(Place::Middle).child(Text::new("Calm")).into() }

fn main() { run::start(Shell::new("seeded", |_| Demo).bar(&TOP)); }
