use kit::{Frame, Box, Enter, Field, Icon, Image, Input, Key, Node, Part, Picture, Place, Press, Scroll, Secret, Shot, Stage, Text, Ui, color, line, motion, radius, shadow, size, space, text};
use std::path::PathBuf;

const SCALES: [f32; 4] = [1.0, 1.25, 1.6, 2.0];


fn scratch() -> std::path::PathBuf { std::env::var_os("TEST_TMPDIR").or_else(|| std::env::var_os("CARGO_TARGET_TMPDIR")).map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir) }

mod brand {

    kit::theme!("tests/brand.toml", "tests/brand-blue.toml");
}

fn asset(name: &str) -> PathBuf {
    if let Some(root) = std::env::var_os("DOME_KIT_DATA") { return PathBuf::from(root).join(name); }
    let local = PathBuf::from(name);
    if local.exists() { local } else { PathBuf::from("desktop/kit").join(name) }
}

fn at_every_scale<S: 'static>(name: &str, state: impl Fn() -> S, size: (f32, f32), view: fn(&S, &mut Ui<S>) -> Node<S>, check: impl Fn(&mut Stage<S>, &Shot)) {
    for scale in SCALES {
        let mut stage = Stage::new(state(), size, scale, view);
        assert_eq!(stage.overflow(), Vec::<String>::new(), "{name} at {scale}");
        let shot = stage.shot().expect("a graphics driver is needed for screenshots");
        shot.save(&scratch().join(format!("{name}-{scale}.png"))).unwrap();
        check(&mut stage, &shot);
    }
}

fn page<S: 'static>(b: Box<S>) -> Node<S> { b.fill().color(color::BACKGROUND).into() }

fn near(a: [u8; 4], b: [u8; 3]) -> bool { a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2) }

fn area(shot: &Shot, rect: [f32; 4]) -> [u32; 4] {
    let edge = |v: f32| (v * shot.scale).round() as u32;
    [edge(rect[0]), edge(rect[1]), edge(rect[0] + rect[2]), edge(rect[1] + rect[3])]
}

fn ink(shot: &Shot, [l, t, r, b]: [u32; 4], paper: [u8; 3]) -> [u32; 4] {
    let mut seen = [u32::MAX, u32::MAX, 0, 0];
    for y in t..b {
        for x in l..r {
            if shot.at(x, y).iter().zip(paper).any(|(a, p)| a.abs_diff(p) > 24) {
                seen = [seen[0].min(x), seen[1].min(y), seen[2].max(x + 1), seen[3].max(y + 1)];
            }
        }
    }
    assert_ne!(seen[0], u32::MAX, "nothing was drawn");
    seen
}

fn centered(name: &str, shot: &Shot, rect: [f32; 4], paper: [u8; 3], sideways: bool) {
    let [l, t, r, b] = area(shot, rect);
    let [il, it, ir, ib] = ink(shot, [l, t, r, b], paper);
    let off = |a: u32, b: u32| a.abs_diff(b);
    assert!(off(it - t, b - ib) <= 1, "{name} at {}: {} above, {} below", shot.scale, it - t, b - ib);
    if sideways { assert!(off(il - l, r - ir) <= 1, "{name} at {}: {} left, {} right", shot.scale, il - l, r - ir) }
}

#[test]
fn box_edges_land_on_whole_pixels() {
    fn view(_: &(), _: &mut Ui<()>) -> Node<()> {
        let card = |k: &str| Box::row().key(k).square(size::BAR).color(color::ACCENT).border(line::HAIR, color::DANGER);
        page(Box::column().pad(space::MEDIUM).gap(space::SMALL).across(Place::Start)
            .child(Box::row().gap(space::HAIR).pad_left(space::HAIR).child(card("a")).child(card("b")).child(card("c")))
            .child(Box::row().gap(space::MEDIUM)
                .child(Box::layers().key("round").square(size::BAR).radius(radius::MEDIUM).color_down(color::ACCENT, color::GOOD).border_down(line::THICK, color::TEXT, color::DIM).shadow(shadow::POPUP).child(Box::row().square(size::DOT).color(color::TEXT)))
                .child(Box::row().square(size::BAR).radius(radius::LARGE).clip().child(Box::row().fill().color(color::WARNING)))))
    }
    at_every_scale("box", || (), (160.0, 120.0), view, |stage, shot| {
        for k in ["a", "b", "c"] {
            let [l, t, r, b] = area(shot, stage.rect(k).unwrap());
            let (line, middle) = (shot.scale as u32, (t + b) / 2);
            let across: Vec<_> = (l - 1..=r).map(|x| shot.at(x, middle)).collect();
            assert!(near(across[0], [16, 16, 16]) && near(across[across.len() - 1], [16, 16, 16]), "{k} at {}: paper bleeds", shot.scale);
            for i in 1..=line as usize {
                assert!(near(across[i], [0xe0, 0x52, 0x52]) && near(across[across.len() - 1 - i], [0xe0, 0x52, 0x52]), "{k} at {}: {across:?}", shot.scale);
            }
            assert!(near(across[line as usize + 1], [0x6e, 0xa8, 0xfe]), "{k} at {}: the border is blurred", shot.scale);
            let down: Vec<_> = (t - 1..=b).map(|y| shot.at((l + r) / 2, y)).collect();
            assert!(near(down[0], [16, 16, 16]) && near(down[1], [0xe0, 0x52, 0x52]) && near(down[line as usize + 1], [0x6e, 0xa8, 0xfe]), "{k} at {}: {down:?}", shot.scale);
        }
        let [l, t, ..] = area(shot, stage.rect("round").unwrap());
        assert!(!near(shot.at(l, t), [255, 255, 255]), "the corner is not round");
    });
}

#[test]
fn text_sits_in_the_middle_of_its_box() {
    fn view(_: &(), _: &mut Ui<()>) -> Node<()> {
        let chip = |k: &str, t: Text| Box::row().key(k).height(size::CONTROL).pad_x(space::MEDIUM).color(color::RAISED).child(t);
        page(Box::column().pad(space::MEDIUM).gap(space::SMALL).across(Place::Start)
            .child(chip("body", Text::new("HEX")))
            .child(chip("title", Text::new("HEX").style(text::TITLE)))
            .child(chip("caption", Text::new("08:42").style(text::CAPTION)))
            .child(chip("code", Text::new("HEX").style(text::CODE)))
            .child(chip("own", Text::new("gap").by_own_ink()))
            .child(chip("clock", Text::new("HE").style(brand::text::CLOCK)).height(brand::size::FACE))
            .child(Text::new("A long line that has to stop somewhere before the edge").key("cut").color(color::MUTED))
            .child(Text::new("Two lines of text that wrap and then stop with three dots at the end of them").lines(2).key("two"))
            .child(Text::new("End").across(Place::End).fill_width()))
    }
    kit::theme::set(&brand::THEMES[0]).unwrap();
    at_every_scale("text", || (), (220.0, 440.0), view, |stage, shot| {
        for k in ["body", "title", "caption", "code", "clock"] { centered(k, shot, stage.rect(k).unwrap(), [0x1f; 3], false) }
        centered("own", shot, stage.rect("own").unwrap(), [0x1f; 3], true);
        let cut = stage.rect("cut").unwrap();
        assert!(cut[2] <= 197.0, "{cut:?}");
        let (one, two) = (stage.rect("cut").unwrap()[3], stage.rect("two").unwrap()[3]);
        assert!((two - 2.0 * one).abs() < 1.5, "{one} and {two}");
    });
}

#[test]
fn icons_sit_in_the_middle_and_take_a_color() {
    fn view(_: &(), _: &mut Ui<()>) -> Node<()> {
        let cell = |k: &str, i: Icon| Box::layers().key(k).square(size::ROW).color(color::RAISED).child(i.color(color::TEXT));
        page(Box::row().pad(space::MEDIUM).gap(space::SMALL).across(Place::Start)
            .child(cell("svg", Icon::new(brand::icon::CHECK).size(size::ICON_LARGE)))
            .child(cell("glyph", Icon::new(brand::icon::HOME).size(size::ICON_LARGE)))
            .child(cell("raw", Icon::glyph("\u{f0e7}")))
            .child(cell("bolt", Icon::new(brand::icon::BOLT)))
            .child(cell("big", Icon::new(brand::icon::HOME).size(brand::size::FACE)).square(brand::size::FACE)))
    }
    kit::theme::set(&brand::THEMES[0]).unwrap();
    at_every_scale("icon", || (), (320.0, 120.0), view, |stage, shot| {
        for k in ["svg", "glyph", "raw", "bolt", "big"] { centered(k, shot, stage.rect(k).unwrap(), [0x1f; 3], true) }
    });
}

#[test]
fn images_fit_cover_and_round() {
    fn picture() -> Picture {
        let rgba = (0..40 * 20).flat_map(|i| if i % 40 < 20 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).collect();
        Picture::from_rgba(40, 20, rgba).unwrap()
    }
    fn view(p: &Picture, _: &mut Ui<Picture>) -> Node<Picture> {
        page(Box::row().pad(space::MEDIUM).gap(space::MEDIUM).across(Place::Start)
            .child(Image::new(p).key("fit").square(size::ROW))
            .child(Image::new(p).cover().key("cover").square(size::ROW))
            .child(Image::new(p).cover().radius(radius::ROUND).key("round").square(size::ROW)))
    }
    at_every_scale("image", picture, (170.0, 64.0), view, |stage, shot| {
        let look = |k: &str| { let [l, t, r, b] = area(shot, stage.rect(k).unwrap()); (shot.at(l + 2, t + 2), shot.at(l + 2, (t + b) / 2), shot.at(r - 3, (t + b) / 2)) };
        let (corner, left, right) = look("fit");
        assert!(near(corner, [16; 3]) && near(left, [255, 0, 0]) && near(right, [0, 0, 255]));
        let (corner, left, right) = look("cover");
        assert!(near(corner, [255, 0, 0]) && near(left, [255, 0, 0]) && near(right, [0, 0, 255]));
        assert!(near(look("round").0, [16; 3]));
    });
    assert!(Picture::from_rgba(2, 2, vec![0; 3]).is_err());
    assert!(Picture::decode(b"not a picture", 64).is_err());
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>"#;
    assert_eq!(Picture::decode(svg, 64).unwrap().size(), (64, 64));
}

#[derive(Default)]
struct Clicks { left: u32, right: u32, middle: u32, wheel: f32, inside: bool, keys: Vec<Key>, on: bool }

#[test]
fn press_answers_pointer_and_keys() {
    fn view(s: &Clicks, _: &mut Ui<Clicks>) -> Node<Clicks> {
        let face = |t: &str| Box::row().center().height(size::CONTROL).pad_x(space::MEDIUM).color(color::RAISED).radius(radius::MEDIUM).child(Text::new(t));
        page(Box::column().pad(space::MEDIUM).gap(space::SMALL).across(Place::Start)
            .child(Press::new("Go", face("Go")).key("go")
                .on_press(|s: &mut Clicks, act| { s.left += 1; act.focus("go") })
                .on_right(|s, _| s.right += 1)
                .on_middle(|s, _| s.middle += 1)
                .on_wheel(|s, by, _| s.wheel += by)
                .on_hover(|s, on, _| s.inside = on)
                .on_key(|s, k, _| { let mine = *k == Key::Right; if mine { s.keys.push(k.clone()) } mine }))
            .child(Press::new("Off", face("Off")).key("off").off(true).on_press(|s: &mut Clicks, _| s.left += 100))
            .child(Press::new("Wifi", face(if s.on { "On" } else { "Not on" })).key("wifi").checked(s.on).on_press(|s: &mut Clicks, _| s.on = !s.on)))
    }
    at_every_scale("press", Clicks::default, (140.0, 140.0), view, |stage, rest| {
        let (x, y) = stage.middle("go").unwrap();
        let spot = |s: &Shot| s.at(((x + 16.0) * s.scale) as u32, ((y + 12.0) * s.scale) as u32);
        assert!(near(spot(rest), [0x1f; 3]), "{:?}", spot(rest));
        stage.move_to(x, y);
        assert!(stage.state().inside);
        let seen = spot(&stage.shot().unwrap());
        assert!(near(seen, [0x2f; 3]), "{seen:?}");
        stage.hold(x, y);
        assert!(near(spot(&stage.shot().unwrap()), [0x3a; 3]));
        stage.release(x, y);
        stage.right(x, y);
        stage.middle_click(x, y);
        stage.wheel(x, y, 12.0);
        let s = stage.state();
        assert_eq!((s.left, s.right, s.middle), (1, 1, 1));
        assert!(s.wheel != 0.0);
        assert!(stage.focused().is_some_and(|k| k.ends_with("go")));
        stage.key(Key::Right);
        stage.key(Key::Enter);
        assert_eq!((stage.state().keys.len(), stage.state().left), (1, 2));
        let (x, y) = stage.middle("off").unwrap();
        stage.hold(x, y);
        stage.release(x, y);
        assert_eq!(stage.state().left, 2);
        assert!(!stage.state().inside);
        stage.press_name("switch", "Wifi");
        assert!(stage.state().on && stage.still());
    });
}

#[test]
fn a_wheel_steps_whole_notches() {
    fn view(_: &f32, _: &mut Ui<f32>) -> Node<f32> { page(Box::row().child(Press::bare("Steps", Box::row().square(size::ROW)).key("steps").on_notch(|s: &mut f32, by, _| *s += by))) }
    let mut stage = Stage::new(0.0, (60.0, 60.0), 1.0, view);
    let (x, y) = stage.middle("steps").unwrap();
    for _ in 0..200 { stage.wheel(x, y, -1.0) }
    let down = *stage.state();
    assert!(down >= 1.0 && down.fract() == 0.0, "{down}");
    for _ in 0..200 { stage.wheel(x, y, 1.0) }
    assert_eq!(*stage.state(), 0.0);
}

#[test]
fn scroll_moves_and_stops_at_the_ends() {
    fn rows(n: u32) -> Box<u32> { Box::column().children((0..n).map(|i| Box::row().key(format!("row-{i}")).height(size::ROW).child(Text::new(format!("Row {i}"))))) }
    fn view(n: &u32, _: &mut Ui<u32>) -> Node<u32> {
        page(Box::row().pad(space::MEDIUM).gap(space::MEDIUM).across(Place::Stretch)
            .child(Scroll::down(rows(*n)).fade(space::LARGE).key("list").grow())
            .child(Scroll::down(Box::column().children((0..*n).map(|i| Text::new(format!("Line {i}")).key(format!("line-{i}"))))).stay_at_end().key("log").grow())
            .child(Scroll::across(Box::row().gap(space::SMALL).children((0..*n).map(|i| Box::row().key(format!("tile-{i}")).square(size::ROW).color(color::RAISED)))).key("strip").grow()))
    }
    at_every_scale("scroll", || 20, (330.0, 160.0), view, |stage, _| {
        let top = |s: &Stage<u32>, k: &str| s.rect(k).map(|r| r[1]);
        let start = top(stage, "row-0").unwrap();
        stage.wheel(40.0, 80.0, -60.0);
        let moved = top(stage, "row-0").unwrap();
        assert!((start - moved - 60.0).abs() < 1.0, "{start} to {moved}");
        stage.wheel(40.0, 80.0, 5000.0);
        assert_eq!(top(stage, "row-0"), Some(start));
        stage.wheel(40.0, 80.0, -5000.0);
        let last = stage.rect("row-19").unwrap();
        assert!((last[1] + last[3] - 148.0).abs() < 1.0, "{last:?}");
        let end = stage.rect("line-19").unwrap();
        assert!((end[1] + end[3] - 148.0).abs() < 1.0, "the log starts at its end: {end:?}");
        stage.change(|n| *n = 25);
        let end = stage.rect("line-24").unwrap();
        assert!((end[1] + end[3] - 148.0).abs() < 1.0, "and stays there: {end:?}");
        let tile = stage.rect("tile-0").unwrap()[0];
        stage.step(1.0);
        stage.notch(290.0, 80.0, -30.0);
        let after = stage.rect("tile-0").unwrap()[0];
        assert!((tile - after - 30.0).abs() < 1.0, "{tile} to {after}");
    });
}

#[derive(Default)]
struct Login { bare: Field, user: Field, pass: Secret, sent: Option<(String, String)>, typed: u32, up: u32 }

#[test]
fn input_takes_text_and_keeps_secrets() {
    fn view(s: &Login, _: &mut Ui<Login>) -> Node<Login> {
        page(Box::column().pad(space::MEDIUM).gap(space::SMALL)
            .child(Input::new("User", &s.user, |s: &mut Login| &mut s.user).field_key("user").key("frame").hint("Who are you").focused()
                .start(Icon::new(kit::icon::SEARCH)).on_change(|s, _| s.typed += 1).on_key(|s, k, _| { let up = *k == Key::Up; if up { s.up += 1 } up }).on_submit(|_, act| act.focus("pass")))
            .child(Input::secret("Password", &s.pass, |s: &mut Login| &mut s.pass).field_key("pass").hint("Password")
                .on_submit(|s, _| { s.sent = Some((s.user.text().into(), s.pass.read(str::to_string))); s.pass.clear() }))
            .child(Input::new("Bare", &s.bare, |s: &mut Login| &mut s.bare).bare().key("bare")))
    }
    at_every_scale("input", Login::default, (240.0, 140.0), view, |stage, shot| {
        centered("search icon", shot, { let mut r = stage.rect("frame").unwrap(); r[0] += 10.0; r[2] = 20.0; r[1] += 2.0; r[3] -= 4.0; r }, [0x1f; 3], false);
        let (x, y) = stage.middle("user").unwrap();
        stage.press("user");
        assert!(stage.focused().is_some_and(|k| k.ends_with("user")), "{:?} has focus, {:?} is at {x} {y}", stage.focused(), stage.under(x, y));
        stage.type_text("Anna");
        stage.key(Key::Backspace);
        stage.key(Key::Up);
        let s = stage.state();
        assert_eq!((s.user.text(), s.typed, s.up), ("Ann", 5, 1));
        stage.key(Key::Enter);
        stage.type_text("open sesame");
        assert_eq!(stage.state().pass.count(), 11);
        let typed = stage.shot().unwrap();
        let [l, t, _, b] = area(&typed, stage.rect("frame").unwrap());
        ink(&typed, [l + 8, t + 4, l + (28.0 * shot.scale) as u32, b - 4], [0x1f; 3]);
        typed.save(&scratch().join(format!("input-typed-{}.png", shot.scale))).unwrap();
        stage.key(Key::Enter);
        assert_eq!(stage.state().sent, Some(("Ann".into(), "open sesame".into())));
        assert!(stage.state().pass.is_empty());
        stage.change(|s| s.user.set("Bob"));
        assert_eq!(stage.state().user.text(), "Bob");
    });
}

#[test]
fn a_new_theme_shows_without_a_restart() {
    fn view(_: &(), _: &mut Ui<()>) -> Node<()> { page(Box::row().across(Place::Start).child(Box::row().key("b").square(size::CONTROL).color(brand::color::BRAND))) }
    kit::theme::set(&brand::THEMES[0]).unwrap();
    let mut stage = Stage::new((), (60.0, 60.0), 1.0, view);
    assert!(near(stage.shot().unwrap().at(5, 5), [0xff, 0x88, 0]));
    assert_eq!(stage.rect("b").unwrap()[3], 36.0);
    kit::theme::set(&brand::THEMES[1]).unwrap();
    stage.redraw();
    assert!(near(stage.shot().unwrap().at(5, 5), [0x22, 0x88, 0xff]));
    assert_eq!(stage.rect("b").unwrap()[3], 40.0);

    let dir = scratch().join("reload");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(asset("tests/bolt.svg"), dir.join("bolt.svg")).unwrap();
    std::fs::copy(asset("tests/print.wgsl"), dir.join("print.wgsl")).unwrap();
    let file = dir.join("theme.toml");
    std::fs::write(&file, std::fs::read_to_string(asset("tests/brand.toml")).unwrap().replace("#ff8800", "#00ff00")).unwrap();
    kit::theme::reload(&file).unwrap();
    stage.redraw();
    assert!(near(stage.shot().unwrap().at(5, 5), [0, 0xff, 0]));
    std::fs::write(&file, "[color]\naccnt = \"#ffffff\"").unwrap();
    assert!(kit::theme::reload(&file).unwrap_err().contains("did you mean `accent`"));
    stage.redraw();
    assert!(near(stage.shot().unwrap().at(5, 5), [0, 0xff, 0]), "a broken file keeps the last good look");
}

#[test]
fn parts_move_in_and_then_rest() {
    fn view(open: &bool, _: &mut Ui<bool>) -> Node<bool> {
        page(Box::layers().motion(motion::QUICK).child(open.then(|| Box::row().key("card").square(size::ROW).color(color::ACCENT).enter(Enter::FromTop, motion::SMOOTH))))
    }
    let mut stage = Stage::new(false, (100.0, 100.0), 1.0, view);
    assert!(stage.still());
    stage.change_now(|open| *open = true);
    stage.step(0.0);
    let early = { stage.step(0.03); stage.rect("card").unwrap()[1] };
    for _ in 0..120 { stage.step(1.0 / 60.0); }
    let rest = stage.rect("card").unwrap()[1];
    assert!(early < rest, "{early} then {rest}");
    assert!(stage.still());
}

#[test]
fn a_frame_owns_border_corners_and_shadow() {
    fn view(_: &(), _: &mut Ui<()>) -> Node<()> {
        Box::layers().fill().color(color::TEXT).child(Frame::new(Box::row().key("in").fill_width().height(size::BAR).color(color::DANGER)).pad(space::NONE).width(size::FIELD).key("frame")).into()
    }
    at_every_scale("frame", || (), (340.0, 160.0), view, |stage, shot| {
        let [l, t, r, b] = area(shot, stage.rect("frame").unwrap());
        let middle = (l + r) / 2;
        assert!(shot.at(l, t)[0] > 200, "the corner is cut");
        assert_ne!(shot.at(middle, t)[..3], [0xe0, 0x52, 0x52], "the border sits over the inside");
        assert_eq!(shot.at(middle, (t + b) / 2)[..3], [0xe0, 0x52, 0x52]);
        let below = shot.at(middle, b + 3)[0];
        assert!(below < 240, "a shadow falls below, {below}");
        assert_eq!(shot.at(2, 2), [255; 4], "the shadow ends");
    });
}

#[test]
fn the_first_input_takes_the_keys() {
    let mut stage = Stage::new(Field::new(""), (300.0, 80.0), 1.0, |f: &Field, _| Input::new("Search", f, |f: &mut Field| f).focused().into());
    stage.type_text("hi");
    assert_eq!(stage.state().text(), "hi");
}

#[test]
fn a_new_field_keeps_the_keys() {
    let mut stage = Stage::new(Field::new(""), (300.0, 80.0), 1.0, |f: &Field, _| Input::new("Search", f, |f: &mut Field| f).focused().on_change(|f: &mut Field, _| if f.text() == "ab" { *f = Field::new("") }).into());
    stage.type_text("abcd");
    assert_eq!(stage.state().text(), "cd");
}

#[test]
fn a_focused_field_takes_the_keys_when_it_appears() {
    let mut stage = Stage::new((false, Field::new("old")), (300.0, 80.0), 1.0, |s: &(bool, Field), _| Box::column().children(s.0.then(|| Input::new("Place", &s.1, |s: &mut (bool, Field)| &mut s.1).focused())).into());
    stage.type_text("a");
    stage.change(|s| { s.0 = true; s.1.select_all() });
    stage.type_text("new");
    assert_eq!(stage.state().1.text(), "new");
}

#[test]
fn a_new_secret_keeps_the_keys() {
    let mut stage = Stage::new(Secret::default(), (300.0, 80.0), 1.0, |f: &Secret, _| Input::secret("Password", f, |f: &mut Secret| f).focused().into());
    stage.type_text("ab");
    assert_eq!(stage.state().count(), 2);
    stage.change(|f| *f = Secret::default());
    stage.type_text("cd");
    assert_eq!(stage.state().read(|s| s.to_string()), "cd");
}

#[test]
fn a_new_field_leaves_the_keys_where_they_are() {
    struct Two(Field, Field);
    let mut stage = Stage::new(Two(Field::new(""), Field::new("")), (300.0, 120.0), 1.0, |s: &Two, _| Box::column()
        .child(Input::new("One", &s.0, |s: &mut Two| &mut s.0).field_key("one"))
        .child(Input::new("Two", &s.1, |s: &mut Two| &mut s.1).field_key("two")).into());
    stage.press("one");
    stage.type_text("a");
    stage.change(|s| s.1 = Field::new(""));
    stage.type_text("b");
    assert_eq!((stage.state().0.text(), stage.state().1.text()), ("ab", ""));
    stage.change(|s| s.0 = Field::new(""));
    stage.type_text("c");
    assert_eq!((stage.state().0.text(), stage.state().1.text()), ("c", ""));
    stage.press("two");
    stage.change(|s| s.0 = Field::new(""));
    stage.type_text("d");
    assert_eq!((stage.state().0.text(), stage.state().1.text()), ("", "d"));
}

#[test]
fn plain_words_and_icons_follow_the_theme() {
    let file = scratch().join("light.toml");
    std::fs::write(&file, "name = \"light\"\n[color]\nbackground = \"#ffffff\"\ntext = \"#0000ff\"").unwrap();
    kit::theme::reload(&file).unwrap();
    let mut s = Stage::new((), (80.0, 40.0), 2.0, |_: &(), _: &mut Ui<()>| page(Box::row().child(Text::new("HH").key("text")).child(Icon::new(kit::icon::CHECK).key("icon"))));
    let shot = s.shot().unwrap();
    for key in ["text", "icon"] {
        let [l, t, r, b] = area(&shot, s.rect(key).unwrap());
        assert!((t..b).flat_map(|y| (l..r).map(move |x| (x, y))).any(|(x, y)| near(shot.at(x, y), [0, 0, 255])), "{key}");
    }
}

#[test]
fn a_list_brings_the_picked_row_into_sight_and_shows_a_thumb() {
    let rows = || Box::column().children((0..20).map(|i| Box::<Option<usize>>::row().key(format!("row-{i}")).height(size::ROW).child(Text::new(format!("Row {i}")))));
    let mut stage = Stage::new(None, (200.0, 160.0), 1.0, move |at: &Option<usize>, _| page(Box::column().child(Scroll::down(rows()).thumb().shows(*at, size::ROW).key("list").grow())));
    let top = |s: &Stage<Option<usize>>, k: &str| s.rect(k).map(|r| r[1]).unwrap();
    let first = top(&stage, "row-0");
    stage.change(|s| *s = Some(5));
    assert_eq!(top(&stage, "row-5") + 40.0, 160.0);
    stage.change(|s| *s = Some(4));
    assert_eq!(top(&stage, "row-5") + 40.0, 160.0);
    stage.change(|s| *s = Some(0));
    assert_eq!(top(&stage, "row-0"), first);
    let [x, y, w, h] = stage.rect("thumb").unwrap();
    assert_eq!((x + w, y, h), (200.0, 0.0, 32.0));
    stage.hold(x + 1.0, 10.0);
    stage.move_to(x + 1.0, 200.0);
    stage.release(x + 1.0, 200.0);
    assert_eq!(top(&stage, "row-19") + 40.0, 160.0);
}

#[test]
fn a_rich_text_keeps_its_words_and_marks_some_of_them() {
    let run = |text: &str, bold: bool, italic: bool| kit::Run { text: text.into(), bold, italic, underline: false };
    let mut stage = Stage::new(false, (300.0, 40.0), 2.0, move |marked: &bool, _| page(Box::row().child(Text::rich([run("See you at ", false, false), run("nine", *marked, false), run(" sharp", false, *marked)]).key("words"))));
    let Some(plain) = stage.shot() else { return };
    let before = stage.rect("words").unwrap();
    stage.change(|s| *s = true);
    let marked = stage.shot().unwrap();
    assert_eq!(before[3], stage.rect("words").unwrap()[3]);
    assert!((0..600).any(|x| (0..80).any(|y| plain.at(x, y) != marked.at(x, y))));
}

#[test]
fn a_layer_stays_put_when_the_one_under_it_goes() {
    fn view(under: &bool, _: &mut Ui<bool>) -> Node<bool> {
        let below = under.then(|| Box::row().key("below").square(size::ROW).color(color::DANGER));
        let above = Box::row().key("above").square(size::ROW).color(color::ACCENT).enter(Enter::Fade, motion::SMOOTH);
        page(Box::layers().children(below).child(above))
    }
    let mut stage = Stage::new(true, (80.0, 80.0), 1.0, view);
    let middle = |shot: &Shot| shot.at(shot.width / 2, shot.height / 2);
    let before = middle(&stage.shot().expect("a graphics driver is needed for screenshots"));
    stage.change_now(|under| *under = false);
    stage.step(1.0 / 60.0);
    assert_eq!(middle(&stage.shot().unwrap()), before, "it faded in again");
}
