use kit::{Act, Box, Dots, Key, Lock, Node, Part, Press, Room, Shell, Stage, Text, Ui, color, motion, size, space};

#[derive(Default)]
struct Shut { word: String, stirs: u32, hits: u32, escapes: u32 }

const LOCK: Lock<Shut> = Lock::new("lock", view).on_stir(|s, _| s.stirs += 1).on_key(|s, k, _| {
    match &k.key {
        Key::Text(t) if !k.ctrl => s.word.push_str(t),
        Key::Backspace => { s.word.pop(); }
        Key::Escape => { s.escapes += 1; s.word.clear() }
        _ => return false,
    }
    true
});

fn view(s: &Shut, _: &mut Ui<Shut>) -> Node<Shut> {
    let dots = Dots::new(s.word.chars().count(), size::DOT, space::TINY, size::CONTROL.times(6)).caret(size::DOT, motion::QUICK).key("dots");
    let field = Box::row().center().key("field").width(size::CONTROL.times(6)).height(size::CONTROL).color(color::RAISED).child(dots);
    let button = Press::new("hit", Box::row().square(size::CONTROL)).key("hit").pointer_only().on_press(|s: &mut Shut, _: &mut Act| s.hits += 1);
    Box::column().fill().center().child(field).child(button).into()
}

fn stage() -> Stage<Shut> {
    let mut s = Stage::shell(Shell::new("shut", |_| Shut::default()).lock(&LOCK), Room::default(), 1.0);
    s.open_named("lock");
    s
}

#[test]
fn a_lock_hears_every_key_without_a_field() {
    let mut s = stage();
    s.type_text("abc");
    s.key(Key::Backspace);
    assert_eq!(s.state().word, "ab");
    s.key(Key::Escape);
    assert_eq!((s.state().word.as_str(), s.state().escapes), ("", 1));
    assert!(s.rect("surface-lock").is_some(), "escape does not open it");
}

#[test]
fn the_pointer_stirs_a_lock_only_when_it_moves() {
    let mut s = stage();
    s.move_to(10.0, 10.0);
    assert_eq!(s.state().stirs, 0, "the first place is only learned");
    s.move_to(10.0, 10.0);
    assert_eq!(s.state().stirs, 0);
    s.move_to(14.0, 10.0);
    assert_eq!(s.state().stirs, 1);
    let (x, y) = s.middle("hit").unwrap();
    s.move_to(x, y);
    assert_eq!(s.state().stirs, 2, "over a button too");
    s.press_at(x, y);
    assert_eq!(s.state().hits, 1);
}

#[test]
fn dots_stay_in_the_middle_and_their_caret_follows() {
    let mut s = stage();
    let field = s.rect("field").unwrap();
    let mid = field[0] + field[2] / 2.0;
    let edges = |s: &Stage<Shut>, n: usize| {
        let first = s.rect("dots dot 0").unwrap();
        let last = s.rect(&format!("dots dot {}", n - 1)).unwrap();
        (first[0], last[0] + last[2])
    };
    for n in 1..6 {
        s.type_text("x");
        let (a, b) = edges(&s, n);
        assert!((a + b - 2.0 * mid).abs() <= 1.0, "{n}: {a} {b} around {mid}");
        assert!(s.rect("dots caret").unwrap()[0] > b);
    }
}

#[test]
fn words_in_a_moving_box_stand_where_they_belong_at_once() {
    fn sheet(long: &bool, _: &mut Ui<bool>) -> Node<bool> {
        let words = Text::new(if *long { "a good deal longer" } else { "a" }).key("words");
        let line = Box::row().center().fill_width().height(size::CONTROL).child(words);
        Box::row().fill().center().motion(motion::SMOOTH).child(Box::column().width(size::CONTROL.times(6)).child(line)).into()
    }
    let mut s = Stage::new(false, (400.0, 200.0), 1.0, sheet);
    s.change_now(|long| *long = true);
    s.step(1.0 / 60.0);
    let at = s.rect("words");
    s.settle();
    assert_eq!(at, s.rect("words"));
}
