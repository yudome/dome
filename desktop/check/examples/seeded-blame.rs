use kit::{Bar, Box, Node, Part, Place, Press, Shell, Text, Ui, color, space};
use std::{cell::RefCell, thread::sleep, time::Duration};

struct Demo;

const TOP: Bar<Demo> = Bar::new("top", top);

fn slow() -> String { sleep(Duration::from_millis(5)); "Slow".into() }

fn leaky() -> &'static str {
    thread_local! { static HOARD: RefCell<Vec<Vec<u8>>> = const { RefCell::new(vec![]) }; }
    HOARD.with(|h| h.borrow_mut().push(vec![1; 10_000]));
    "Leaky"
}

fn top(_: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    Box::row().fill().color(color::SURFACE).pad_x(space::SMALL).along(Place::Apart)
        .child(Text::new("Calm"))
        .child(Text::new(slow()))
        .child(Press::new("Leaky", Box::row().child(Text::new(leaky()))))
        .into()
}

fn main() { run::start(Shell::new("seeded", |_| Demo).bar(&TOP)); }
