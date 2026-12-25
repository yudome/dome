use kit::{Bar, Box, Node, Part, Place, Shell, Text, Ui};

struct Demo;

const TOP: Bar<Demo> = Bar::new("top", top);

fn top(_: &Demo, _: &mut Ui<Demo>) -> Node<Demo> { { std::thread::sleep(std::time::Duration::from_millis(30)); Box::row().fill().along(Place::Middle).child(Text::new("Slow")).into() } }

fn main() { run::start(Shell::new("seeded", |_| Demo).bar(&TOP)); }
