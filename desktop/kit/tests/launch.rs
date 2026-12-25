use kit::{Box, Carousel, Choice, Field, Input, Node, Overlay, Part, Passage, Room, Scroll, Seat, Shell, Stage, Text, Ui, size, space};

const LONG: &str = "a long line of words that has to wrap around at the end of the pane because it is far too wide";

#[derive(Default)]
struct Demo { picked: String, find: Field, keys: Vec<String>, at: usize, opened: Option<usize>, moved: Option<(f32, f32)>, lifts: Vec<bool> }

fn pane(_: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    let words = Passage::new([(LONG.to_string(), "\n".to_string()), ("next".into(), String::new())]).on_pick(|s: &mut Demo, text, _| s.picked = text);
    let body = Scroll::down(words).key("clip").by_notch(size::CONTROL).near_end(3.0, |_: &mut Demo, _| {}).fill();
    Box::row().child(Box::column().width(size::FIELD).height(size::FIELD).pad(space::SMALL).child(Box::column().grow().clip().child(body)).child(Text::new("under"))).into()
}

#[test]
fn a_passage_wraps_inside_its_pane() {
    let s = Stage::new(Demo::default(), (600.0, 600.0), 1.0, pane);
    let ([_, _, w, h], [_, _, pane, _]) = (s.rect("part 0").unwrap(), s.rect("clip").unwrap());
    assert!(w <= pane && h > 40.0, "{w}x{h} in {pane}");
}

const FIND: Overlay<Demo> = Overlay::new("find", find).known_as("launcher").seat(|_| Seat::Down(0.25)).on_move(|s, at, _| s.moved = Some(at)).on_super(|s, on, _| s.lifts.push(on));
const PLAIN: Overlay<Demo> = Overlay::new("plain", find).seat(|_| Seat::Middle).on_move(|s, at, _| s.moved = Some(at));

fn find(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    let input = Input::new("Find", &s.find, |s: &mut Demo| &mut s.find).focused().bare().ghost(if s.find.at_end() { "est" } else { "" })
        .on_stroke(|s: &mut Demo, k, _| { if k.with_ctrl('s') { s.keys.push("save".into()) } k.with_ctrl('s') });
    let words = Passage::new([(LONG.to_string(), String::new())]).on_pick(|s: &mut Demo, text, _| s.picked = text);
    Box::column().width(size::PANEL).child(input).child(words).into()
}

fn finder() -> Stage<Demo> {
    let mut s = Stage::shell(Shell::new("demo", |_| Demo::default()).overlay(&FIND).overlay(&PLAIN), Room::default(), 1.0);
    s.act(|_, act| act.open(&FIND));
    s
}

#[test]
fn a_seated_overlay_stands_at_its_height_and_closes_beside_it() {
    let mut s = finder();
    let [x, y, w, h] = s.rect("surface-frame").unwrap();
    assert_eq!((y, x + w / 2.0), (200.0, 640.0));
    s.press_at(x + w / 2.0, y + h - 4.0);
    assert!(s.is_open("find"));
    s.press_at(20.0, 700.0);
    assert!(!s.is_open("find"));
}

#[test]
fn super_lifts_the_card_and_a_drag_moves_it() {
    let mut s = finder();
    let [x, y, ..] = s.rect("surface-frame").unwrap();
    s.lift(true);
    s.hold(x + 30.0, y + 10.0);
    s.move_to(x + 130.0, y + 60.0);
    s.release(x + 130.0, y + 60.0);
    s.lift(false);
    assert_eq!(s.rect("surface-frame").map(|r| (r[0], r[1])), Some((x + 100.0, y + 50.0)));
    assert_eq!((s.state().moved, s.state().lifts.as_slice()), (Some((x + 100.0, y + 50.0)), &[true, false][..]));
}

#[test]
fn a_card_that_does_not_listen_for_super_moves_too() {
    let mut s = finder();
    s.act(|_, act| { act.close(&FIND); act.open(&PLAIN) });
    s.idle_draws(1.0);
    let [x, y, ..] = s.rect("surface-frame").unwrap();
    s.lift(true);
    s.hold(x + 30.0, y + 10.0);
    s.lift(false);
    s.lift(true);
    s.move_to(x + 130.0, y + 60.0);
    s.release(x + 130.0, y + 60.0);
    assert_eq!(s.state().moved, Some((x + 100.0, y + 50.0)));
}

#[test]
fn strokes_come_before_the_letters() {
    let mut s = finder();
    s.type_text("t");
    s.ctrl('s');
    assert_eq!((s.state().find.text(), s.state().keys.len()), ("t", 1));
}

fn reel(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    let tiles = Choice::new("Tiles", 9, s.at).on_choose(|s: &mut Demo, i, _| s.at = i).on_open(|s: &mut Demo, i, _| s.opened = Some(i));
    Box::row().fill().child(Carousel::new(tiles, |i| Text::new(format!("{i}")).into()).tile(size::FIELD, size::TILE).fill()).into()
}

#[test]
fn a_side_tile_comes_to_the_middle_and_the_middle_one_opens() {
    let mut s = Stage::new(Demo::default(), (1100.0, 330.0), 1.0, reel);
    let [x, _, w, _] = s.rect("tile 1").unwrap();
    s.press_at(x + w - 4.0, 165.0);
    assert_eq!((s.state().at, s.state().opened), (1, None));
    s.press_at(550.0, 165.0);
    assert_eq!((s.state().at, s.state().opened), (1, Some(1)));
    s.notch(550.0, 165.0, -30.0);
    assert_eq!(s.state().at, 2);
}

#[test]
fn picking_words_keeps_the_keys_in_the_field() {
    let mut s = finder();
    let [x, y, w, h] = s.rect("part 0").unwrap();
    s.press_at(x + 20.0, y + 5.0);
    assert_eq!(s.focused(), Some("first-focus"));
    s.hold(x + 2.0, y + 5.0);
    s.move_to(x + w - 4.0, y + h - 4.0);
    s.release(x + w - 4.0, y + h - 4.0);
    assert!(s.state().picked.len() > 20, "{}", s.state().picked);
    assert_eq!(s.focused(), Some("first-focus"));
    s.type_text("t");
    assert_eq!(s.state().find.text(), "t");
}
