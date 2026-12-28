use kit::{At, Bar, Box, Effect, Field, Input, Key, Lock, LockNews, Node, Overlay, Part, Place, Popup, Press, Remote, Room, Secret, Shader, Shell, Side, Stage, Stand, Text, Ui, color, effect, motion, size, space, theme};
use std::{fs, path::PathBuf, time::Duration};

fn scratch() -> std::path::PathBuf { std::env::var_os("TEST_TMPDIR").or_else(|| std::env::var_os("CARGO_TARGET_TMPDIR")).map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir) }

struct Demo { find: Field, code: Secret, news: Vec<LockNews>, count: u32, far: Remote<Demo>, heard: Vec<String> }

const TOP: Bar<Demo> = Bar::new("top", top);
const SIDE: Bar<Demo> = Bar::new("side", |_, _| Box::column().fill().color(color::RAISED).into()).side(Side::Left);
const MENU: Popup<Demo> = Popup::new("menu", menu).width(size::FIELD).on_key(|s, k, _| { s.heard.push(format!("{:?} {}", k.key, k.shift)); true }).on_show(|s, on, _| s.heard.push(format!("menu {on}")));
const LEVEL: Popup<Demo> = Popup::new("level", |_, _| Text::new("Level").into()).beside(&MENU).quiet();
const LOOSE: Popup<Demo> = Popup::new("loose", |_, _| Text::new("Loose").into()).gap(space::TINY).stands(|_, _, _| Stand::Screen(Some(At::Middle), At::Start));
const CENTER: Popup<Demo> = Popup::new("center", |_, _| Text::new("Center").into()).beside(&MENU).stands(|_, _, _| Stand::Bar);
const LAST: Popup<Demo> = Popup::new("last", |_, _| Text::new("Last").into()).beside(&MENU).stands(|_, _, _| Stand::End);
const TOAST: Popup<Demo> = Popup::new("toast", |_, _| Text::new("Toast").into()).at(At::End).edges(space::SMALL, space::HAIR).slides(Side::Right).quiet();
const FIND: Overlay<Demo> = Overlay::new("find", find).width(size::PANEL);
const NOTE: Overlay<Demo> = Overlay::new("note", |_, _| Text::new("Note").into()).at(At::End, At::End).quiet().from_start();
const LOCK: Lock<Demo> = Lock::new("lock", lock);

fn menu(_: &Demo, _: &mut Ui<Demo>) -> Node<Demo> { Box::column().child(Text::new("Menu")).into() }

fn button(name: &str) -> Press<Demo> { Press::new(name, Box::row().fill_height().pad_x(space::SMALL).child(Text::new(name))) }

fn top(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    Box::row().fill().color(color::SURFACE)
        .child(button("First").on_press(|s: &mut Demo, act| { s.count += 1; act.toggle(&FIND) }))
        .child(button("Second").opens(&MENU).key("second"))
        .child(button("Lock").on_press(|_: &mut Demo, act| act.lock()))
        .child(Text::new(format!("{}", s.count)))
        .into()
}

fn find(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> { Box::column().child(Input::new("Find", &s.find, |s: &mut Demo| &mut s.find).focused()).into() }

fn lock(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    Box::column().fill().center().color(color::BACKGROUND)
        .child(Input::secret("Code", &s.code, |s: &mut Demo| &mut s.code).focused().on_submit(|s: &mut Demo, act| { if s.code.read(|c| c == "ok") { act.unlock() } s.code = Secret::default() }))
        .into()
}

fn shell() -> Shell<Demo> {
    Shell::new("demo", |far| Demo { find: Field::default(), code: Secret::default(), news: vec![], count: 0, far, heard: vec![] })
        .bar(&TOP).bar(&SIDE).popup(&MENU).popup(&LEVEL).popup(&LOOSE).popup(&CENTER).popup(&LAST).popup(&TOAST).overlay(&FIND).overlay(&NOTE).lock(&LOCK).on_lock(|s, n, _| s.news.push(n))
}

fn stage(scale: f32) -> Stage<Demo> { Stage::shell(shell(), Room::default(), scale) }

#[test]
fn bars_take_their_room_and_the_note_sits_in_the_corner() {
    let s = stage(1.0);
    assert_eq!(s.rect("surface-top"), Some([0.0, 0.0, 1280.0, 32.0]));
    assert_eq!(s.rect("surface-side"), Some([0.0, 32.0, 32.0, 768.0]));
    let [x, y, w, h] = s.rect("surface-note").unwrap();
    assert!((x + w - 1280.0).abs() < 40.0 && (y + h - 800.0).abs() < 40.0, "{x} {y} {w} {h}");
    assert!(s.rect("surface-menu").is_none() && s.rect("surface-find").is_none());
}

#[test]
fn a_popup_opens_by_its_button_and_closes_again() {
    for scale in [1.0, 1.25] {
        let mut s = stage(scale);
        s.press("second");
        let [x, y, w, _] = s.rect("surface-menu").unwrap();
        let [bx, _, bw, _] = s.rect("second").unwrap();
        assert!(((x + w / 2.0) - (bx + bw / 2.0)).abs() < 1.0 || x < 40.0, "menu {x} {w}, button {bx} {bw}");
        assert!(y < 32.0 + 8.0 && y > 0.0);
        s.key(Key::Escape);
        assert!(s.rect("surface-menu").is_none(), "escape");
        s.press("second");
        s.hold(900.0, 600.0);
        s.release(900.0, 600.0);
        assert!(s.rect("surface-menu").is_none(), "outside");
        s.press("second");
        s.press_name("button", "Outside");
        assert!(s.rect("surface-menu").is_none());
    }
}

#[test]
fn a_popup_fades_before_it_goes() {
    let mut s = stage(1.0);
    s.open_named("menu");
    s.key_only(Key::Escape);
    s.step(0.03);
    assert!(s.rect("surface-menu").is_some());
    s.settle();
    assert!(s.rect("surface-menu").is_none());
}

#[test]
fn one_opens_as_the_other_closes_and_its_field_has_the_keys() {
    let mut s = stage(1.0);
    assert!(s.open_named("menu") && s.open_named("find") && !s.open_named("nothing"));
    assert!(s.rect("surface-menu").is_none());
    s.type_text("hey");
    assert_eq!(s.state().find.text(), "hey");
    s.key(Key::Escape);
    assert!(s.rect("surface-find").is_none() && s.rect("surface-note").is_some());
}

#[test]
fn the_lock_covers_all_until_the_right_word() {
    let mut s = stage(1.0);
    s.open_named("lock");
    assert_eq!(s.rect("surface-lock"), Some([0.0, 0.0, 1280.0, 800.0]));
    s.key(Key::Escape);
    for word in ["no", "ok"] {
        assert!(s.rect("surface-lock").is_some());
        s.key(Key::Escape);
        s.hold(40.0, 700.0);
        s.release(40.0, 700.0);
        s.type_text(word);
        s.key(Key::Enter);
    }
    assert!(s.rect("surface-lock").is_none());
    assert_eq!(s.state().news, [LockNews::Locked, LockNews::Unlocked]);
}

#[test]
fn news_from_another_thread_arrives() {
    let mut s = stage(1.0);
    let far = s.state().far.clone();
    std::thread::spawn(move || far.change(|s, act| { s.count = 7; act.open(&MENU) }));
    assert!(s.wait(Duration::from_secs(2), |s| s.count == 7));
    s.settle();
    assert!(s.rect("surface-menu").is_some());
}

#[test]
fn a_broken_shader_keeps_the_old_one() {
    let dir = scratch().join("effects");
    fs::create_dir_all(&dir).unwrap();
    let theme = dir.join("theme.toml");
    fs::write(&theme, "[effect]\ndusk = \"mine.wgsl\"").unwrap();
    let paint = |rgb: &str| format!("@fragment fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {{ return vec4<f32>({rgb}, 1.0); }}");
    let mut s = Stage::new((), (40.0, 40.0), 1.0, |_, _| Box::row().fill().child(Shader::new(effect::DUSK as Effect).fill()).into());
    let mut color = |body: String| {
        fs::write(dir.join("mine.wgsl"), body).unwrap();
        let done = theme::reload(&theme);
        s.redraw();
        s.shot().expect("a graphics driver is needed");
        std::thread::sleep(Duration::from_millis(300));
        s.redraw();
        (done, s.shot().unwrap().at(20, 20))
    };
    assert_eq!(color(paint("1.0, 0.0, 0.0")), (Ok(()), [255, 0, 0, 255]));
    let (done, still) = color("\nfn fs_main( {".into());
    let why = done.unwrap_err();
    assert!(why.contains("effect.dusk") && why.contains("line 2:"), "{why}");
    assert_eq!(still, [255, 0, 0, 255]);
    assert_eq!(color(paint("0.0, 0.0, 1.0")), (Ok(()), [0, 0, 255, 255]));
}

#[test]
fn a_popup_hears_keys_and_tells_when_it_opens_and_closes() {
    let mut s = stage(1.0);
    s.press("second");
    s.key(Key::Left);
    s.key(Key::Escape);
    s.key(Key::Left);
    assert_eq!(s.state().heard, ["menu true", "Left false", "menu false"]);
}

#[test]
fn a_quiet_popup_sits_by_the_same_button_and_leaves_the_keys() {
    let mut s = stage(1.0);
    s.act(|_, act| act.open(&LEVEL));
    let [x, _, w, _] = s.rect("surface-level").unwrap();
    let [bx, _, bw, _] = s.rect("second").unwrap();
    assert!((x + w / 2.0 - bx - bw / 2.0).abs() < 1.0 || x < 40.0);
    assert!(s.rect("outside").is_none());
    s.press("second");
    assert!(s.rect("surface-level").is_none() && s.rect("surface-menu").is_some(), "one popup at a time");
    s.act(|_, act| act.open(&LEVEL));
    assert!(s.rect("surface-menu").is_none());
}

#[test]
fn a_loose_popup_ignores_the_bars_and_a_centered_one_its_button() {
    let mut s = stage(1.0);
    s.act(|_, act| act.open(&LOOSE));
    let [x, y, w, _] = s.rect("surface-loose").unwrap();
    assert!((x + w / 2.0 - 640.0).abs() <= 1.0 && y <= 4.0, "{x} {y} {w}");
    s.act(|_, act| act.open(&CENTER));
    let [x, y, w, _] = s.rect("surface-center").unwrap();
    assert!((x + w / 2.0 - 656.0).abs() <= 1.0 && y > 20.0, "{x} {y} {w}");
    s.act(|_, act| act.open(&LAST));
    let [x, _, w, _] = s.rect("surface-frame").unwrap();
    assert!((1264.0..1280.0).contains(&(x + w)), "{x} {w}");
}

#[test]
fn a_toast_slides_in_from_the_side_without_fading() {
    let mut s = stage(1.0);
    s.act(|_, act| { act.close(&NOTE); act.open(&TOAST) });
    let [x, _, w, _] = s.rect("surface-frame").unwrap();
    assert!((x + w - 1278.0).abs() < 0.5, "{x} {w}");
}

#[test]
fn a_flap_sits_beside_its_row_and_turns_back_at_the_edge() {
    const WIDE: Popup<bool> = Popup::new("wide", |_, ui| {
        ui.flap("row", space::TINY, Box::row().key("inside").square(size::FIELD));
        Box::row().square(size::FIELD).key("row").into()
    }).spreads();
    static TOP: Bar<bool> = Bar::new("top", |right, _| {
        let item = Press::new("Item", Box::row().square(size::ROW)).key("item").anchors(&WIDE).on_press(|_, act| act.open(&WIDE));
        Box::row().fill().along(if *right { Place::End } else { Place::Start }).child(item).into()
    });
    for right in [false, true] {
        let mut stage = Stage::shell(Shell::new("flaps", move |_| right).bar(&TOP).popup(&WIDE), Room::default(), 1.0);
        stage.press("item");
        stage.redraw();
        let ([x, y, w, _], [fx, fy, fw, _]) = (stage.rect("row").unwrap(), stage.rect("inside").unwrap());
        assert!(if right { fx + fw < x } else { fx > x + w }, "{right}: {x} {w} against {fx} {fw}");
        assert!((fy - y).abs() < 40.0, "{y} against {fy}");
    }
}

#[test]
fn a_veiled_overlay_hears_keys_and_closes_from_the_veil_only() {
    static CARD: Overlay<Vec<String>> = Overlay::new("card", |_: &Vec<String>, _: &mut Ui<Vec<String>>| Box::row().key("inside").square(size::FIELD).into()).veil(color::SURFACE, motion::QUICK).on_key(|s, k, _| { s.push(format!("{:?}", k.key)); true }).on_show(|s, on, _| s.push(on.to_string()));
    let mut stage = Stage::shell(Shell::new("veil", |_| vec![]).overlay(&CARD), Room::default(), 1.0);
    stage.act(|_, act| act.open(&CARD));
    stage.key(Key::Left);
    let (x, y) = stage.middle("inside").unwrap();
    stage.hold(x, y);
    stage.release(x, y);
    assert_eq!(stage.state().as_slice(), ["true", "Left"]);
    stage.hold(5.0, 5.0);
    stage.release(5.0, 5.0);
    assert_eq!(stage.state().as_slice(), ["true", "Left", "false"]);
    stage.redraw();
    assert_eq!(stage.rect("inside"), None);
}
