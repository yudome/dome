use kit::{Bar, Box, Key, Node, Part, Popup, Press, Remote, Room, Shell, Side, Stage, Text, Ui};

kit::theme!("moves.toml");

struct Demo { side: Side, light: bool, presses: u32, doubles: u32, right: bool, _far: Remote<Demo> }

const BAR: Bar<Demo> = Bar::new("bar", bar).side_by(|s| s.side);
const MENU: Popup<Demo> = Popup::new("menu", |_, _| Text::new("Menu").into()).width(size::FIELD);

fn bar(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    let dot = |key: &str| Box::<Demo>::row().square(size::KNOB).key(key);
    Box::around(
        dot("left").color(if s.light { color::TEXT } else { color::BACKGROUND }).motion(motion::QUICK),
        Press::bare("Middle", dot("middle")).reach(space::TINY).on_press(|s: &mut Demo, _| s.presses += 1).on_double(|s, _| s.doubles += 1),
        Box::row().child(dot("a")).child(Text::new("88").style(text::VALUE).within(size::ICON).key("within")).hidden(!s.right),
    ).fill().color(color::SURFACE).into()
}

fn shell() -> Shell<Demo> {
    Shell::new("moves", |far| Demo { side: Side::Top, light: false, presses: 0, doubles: 0, right: false, _far: far }).theme(&THEMES[0]).bar(&BAR).popup(&MENU)
        .on_call(|s, name, act| match name { "flip" => { s.side = Side::Bottom; Ok(()) } "tall" => act.dress("[size]\nbar = 50"), _ => Err(format!("no {name}")) })
}

fn stage() -> Stage<Demo> { Stage::shell(shell(), Room::default(), 1.0) }

#[test]
fn the_middle_stays_in_the_middle_when_a_side_grows() {
    let mut s = stage();
    let middle = |s: &Stage<Demo>| { let [x, _, w, _] = s.rect("middle").unwrap(); x + w / 2.0 };
    assert!((middle(&s) - 640.0_f32).abs() <= 0.25);
    s.change(|s| s.right = true);
    assert!((middle(&s) - 640.0).abs() <= 0.25);
    let [_, _, _, high] = s.rect("within").unwrap();
    assert!(high > 10.0 && high < 24.0, "{high}");
}

#[test]
fn a_bare_button_can_be_hit_a_little_outside() {
    let mut s = stage();
    let [x, y, _, _] = s.rect("middle").unwrap();
    s.hold(x - 3.0, y + 4.0);
    s.release(x - 3.0, y + 4.0);
    assert_eq!(s.state().presses, 1);
    s.hold(x - 6.0, y + 4.0);
    s.release(x - 6.0, y + 4.0);
    assert_eq!(s.state().presses, 1);
    s.key(Key::Enter);
    assert_eq!(s.state().presses, 1);
}

#[test]
fn a_color_with_a_curve_fades_and_then_rests() {
    let mut s = stage();
    let at = |s: &mut Stage<Demo>| { let [x, y, _, _] = s.rect("left").unwrap(); s.shot().map(|p| p.at(x as u32 + 8, y as u32 + 8)[0]) };
    let Some(before) = at(&mut s) else { return };
    s.change_now(|s| s.light = true);
    s.step(0.0);
    s.step(0.05);
    let half = at(&mut s).unwrap();
    s.settle();
    let after = at(&mut s).unwrap();
    assert!(before < 30 && half > before && half < after && after > 250, "{before} {half} {after}");
    assert_eq!(s.idle_draws(1.0), 0);
}

#[test]
fn a_bar_moves_and_grows_while_running() {
    let calls = shell().calls();
    let mut s = stage();
    assert_eq!(s.rect("surface-bar"), Some([0.0, 0.0, 1280.0, 32.0]));
    for name in ["flip", "tall"] {
        let calls = calls.clone();
        s.act(move |s, act| calls.run(name, s, act).unwrap());
    }
    assert_eq!(s.rect("surface-bar"), Some([0.0, 750.0, 1280.0, 50.0]));
    let again = calls.clone();
    s.act(move |s, act| again.run("menu", s, act).unwrap());
    assert!(s.rect("surface-menu").is_some());
    s.act(move |s, act| assert!(calls.run("nothing", s, act).is_err()));
}

#[test]
fn a_button_with_reach_lights_only_its_box_and_keeps_its_face() {
    let face = || Box::row().center().square(size::CONTROL).child(Box::<()>::row().square(size::DOT).color(color::TEXT));
    let mut s = Stage::new((), (100.0, 100.0), 1.0, move |(), _| Box::layers().fill().color(color::SURFACE).child(Press::new("Go", face()).reach(space::SMALL).hover_color(color::HOVER).key("go")).into());
    let [x, y, w, h] = s.rect("go").unwrap();
    let Some(before) = s.shot() else { return };
    let places = [(x + w / 2.0, y + h / 2.0), (x + 3.0, y + 3.0), (x - 3.0, y + 3.0)].map(|(x, y)| (x as u32, y as u32));
    let rest = places.map(|(x, y)| before.at(x, y));
    s.move_to(x - 4.0, y + 4.0);
    s.settle();
    let after = s.shot().unwrap();
    let lit = places.map(|(x, y)| after.at(x, y));
    assert_eq!((rest[0], rest[2]), (lit[0], lit[2]));
    assert!(lit[1][0] > rest[1][0]);
}
