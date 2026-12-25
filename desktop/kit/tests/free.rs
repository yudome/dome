use kit::{At, Board, Box, Enter, Key, Node, Overlay, Part, Press, Pull, Room, Shell, Stage, Text, Ui, Walk, motion, size};

#[derive(Default)]
struct Demo { x: f32, pulled: Vec<Pull>, dropped: Option<(f32, f32)>, holds: bool, through: bool, keys: u32, clicks: u32, under: u32 }

const FREE: Overlay<Demo> = Overlay::new("free", free).full().motion(motion::NONE).holds(|s, _| s.holds).stays().on_key(|s, k, _| { s.keys += 1; k.key == Key::Escape });
const NOTE: Overlay<Demo> = Overlay::new("note", |_, _| Press::new("Note", Box::row().square(size::TILE)).on_press(|s: &mut Demo, _| s.clicks += 1).key("note").into()).at(At::Middle, At::End).quiet().through(|s| s.through);
const UNDER: Overlay<Demo> = Overlay::new("under", |_, _| Press::bare("Under", Box::row().fill()).on_press(|s: &mut Demo, _| s.under += 1).fill().into()).full().quiet();

fn free(s: &Demo, ui: &mut Ui<Demo>) -> Node<Demo> {
    let pull = Press::bare("Pull", Box::row().fill()).key("pull").fill().on_press(|s: &mut Demo, _| s.clicks += 1).on_pull(size::CONTROL, |s, p, _| s.pulled.push(p));
    let drag = Press::bare("Drag", Box::row().fill()).key("drag").fill().on_drop(|s: &mut Demo, by, _| s.dropped = Some(by));
    let pop = ui.here().then(|| Box::row().square(size::TILE).enter(Enter::Pop(At::Start), motion::SPRING).key("pop"));
    Board::new().glides("card", [s.x, 100.0, 80.0, 40.0], motion::SMOOTH, pull).over([400.0, 100.0, 80.0, 40.0], drag).at(600.0, 100.0, Box::row().children(pop))
        .over([0.0, 0.0, 1280.0, 800.0], Walk::new(Text::new("hand").key("hand"), 700.0, 300.0, motion::QUICK).trail(8, kit::line::THICK, kit::color::TEXT, motion::QUICK).fill()).fill().into()
}

fn stage() -> Stage<Demo> { Stage::shell(Shell::new("free", |_| Demo { x: 100.0, ..Demo::default() }).overlay(&UNDER).overlay(&FREE).overlay(&NOTE), Room::default(), 1.0) }

#[test]
fn a_board_seats_its_children_and_one_glides() {
    let mut s = stage();
    s.open_named("free");
    assert_eq!(s.rect("card"), Some([100.0, 100.0, 80.0, 40.0]));
    s.change_now(|s| s.x = 300.0);
    s.step(0.0);
    s.step(0.05);
    let now = s.rect("card").unwrap()[0];
    assert!(now > 100.0 && now < 300.0, "{now}");
    s.settle();
    assert_eq!((s.rect("card").unwrap()[0], s.rect("pop").unwrap()[0]), (300.0, 600.0));
    assert_eq!(s.rect("hand").map(|r| (r[0], r[1])), Some((700.0, 300.0)));
}

#[test]
fn a_pull_starts_past_its_reach_and_tells_where_it_goes() {
    let mut s = stage();
    s.open_named("free");
    s.press_at(120.0, 110.0);
    assert_eq!((s.state().clicks, s.state().pulled.len()), (1, 0));
    s.move_to(120.0, 110.0);
    s.hold(120.0, 110.0);
    s.move_to(130.0, 110.0);
    assert_eq!(s.state().pulled.len(), 0);
    s.move_to(180.0, 110.0);
    s.move_to(190.0, 130.0);
    s.release(190.0, 130.0);
    let all = &s.state().pulled;
    assert_eq!((all.first(), all.last()), (Some(&Pull::To(0.0, 0.0)), Some(&Pull::Dropped)));
    assert!(all.contains(&Pull::To(70.0, 20.0)), "{all:?}");
    assert_eq!(s.state().clicks, 1, "a pull is no press");
    s.hold(420.0, 110.0);
    s.move_to(450.0, 140.0);
    s.release(450.0, 140.0);
    assert_eq!(s.state().dropped, Some((30.0, 30.0)));
}

#[test]
fn a_quiet_surface_takes_keys_only_while_it_holds_them() {
    let mut s = stage();
    s.open_named("free");
    s.key(Key::Escape);
    assert_eq!(s.state().keys, 0);
    s.change(|s| s.holds = true);
    s.key(Key::Escape);
    assert!(s.state().keys == 1 && s.is_open("free"));
}

#[test]
fn clicks_pass_through_a_card_that_lets_them() {
    let mut s = stage();
    s.open_named("under");
    s.open_named("note");
    let [x, y, w, h] = s.rect("note").unwrap();
    s.press_at(x + w / 2.0, y + h / 2.0);
    assert_eq!((s.state().clicks, s.state().under), (1, 0));
}

#[test]
fn wrapping_text_takes_the_lines_it_needs() {
    let tall = |words: &'static str| {
        let mut s = Stage::new((), (200.0, 400.0), 1.0, move |_: &(), _: &mut Ui<()>| Box::column().fill().child(Text::new(words).wrap().fill_width().key("words")).into());
        s.settle();
        s.rect("words").unwrap()[3]
    };
    assert!(tall("one two three four five six seven eight nine ten") >= tall("one") * 2.0);
}
