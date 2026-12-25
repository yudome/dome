use kit::{Bar, Box, Node, Part, Press, Shell, Text, Ui};

struct Demo { hoard: Vec<u8> }

const TOP: Bar<Demo> = Bar::new("top", top);

fn top(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> { Box::row().fill().child(Press::new("Count", Box::row().child(Text::new(format!("{}", s.hoard.len()))))).into() }

fn main() { run::start(Shell::new("seeded", |_| Demo { hoard: (0..400 << 20).map(|i| i as u8 | 1).collect() }).bar(&TOP)); }
