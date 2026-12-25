use kit::{Bar, Box, Cell, Cells, Choice, Drawer, Field, Graph, Grid, Item, Key, Letters, List, Menu, Node, Part, Picture, Place, Press, Progress, Room, Scene, Search, Shader, Shell, Slider, Stage, Switch, Tabs, Text, Ui, alpha, color, effect, icon, size, space};

#[derive(Default)]
struct Demo { row: usize, opened: Option<usize>, find: Field, changes: usize, level: f32, done: Vec<f32>, on: bool, tab: usize, picked: &'static str }

type View = fn(&Demo, &mut Ui<Demo>) -> Node<Demo>;

fn page(b: Box<Demo>) -> Node<Demo> { b.fill().pad(space::LARGE).gap(space::SMALL).color(color::BACKGROUND).into() }

fn stage(view: View) -> Stage<Demo> {
    let s = Stage::new(Demo { level: 50.0, ..Demo::default() }, (400.0, 400.0), 1.25, view);
    assert_eq!(s.overflow(), Vec::<String>::new());
    s
}

fn rows(s: &Demo, columns: usize) -> Choice<Demo> {
    Choice::new("Rows", 10_000, s.row).columns(columns).on_choose(|s: &mut Demo, i, _| s.row = i).on_open(|s: &mut Demo, i, _| s.opened = Some(i))
}

fn row(_: &Demo, i: usize) -> Node<Demo> { Text::new(format!("Row {i}")).key(format!("text-{i}")).into() }

fn list(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> { page(Box::column().child(Search::new("Find", &s.find, |s: &mut Demo| &mut s.find).focused().steers(&rows(s, 1)).on_change(|s, _| s.changes += 1)).child(List::new(rows(s, 1), row).grow())) }

fn inside(s: &Stage<Demo>, key: &str) -> bool {
    let ([_, y, _, h], [_, top, _, tall]) = (s.rect(key).unwrap(), s.rect("choice-Rows").unwrap());
    y >= top - 0.5 && y + h <= top + tall + 0.5
}

#[test]
fn a_long_list_builds_only_what_shows_and_follows_the_keys() {
    let mut s = stage(list);
    assert!(s.rect("text-0").is_some() && s.rect("text-200").is_none());
    s.key(Key::Down);
    assert_eq!(s.state().row, 1);
    for _ in 0..3 { s.key(Key::PageDown) }
    assert_eq!(s.state().row, 25);
    assert!(inside(&s, "row-25"));
    s.key(Key::Enter);
    assert_eq!(s.state().opened, Some(25));
    s.press("text-24");
    assert_eq!((s.state().row, s.state().opened), (24, Some(24)));
    s.key(Key::End);
    assert_eq!(s.state().row, 9_999, "a pressed row gives its list the keys");
}

#[test]
fn a_list_takes_the_keys_itself() {
    let mut s = stage(|s, _| page(Box::column().child(List::new(rows(s, 1), row).grow())));
    s.key(Key::Tab);
    assert_eq!(s.focused(), Some("choice-Rows"));
    s.key(Key::End);
    assert_eq!(s.state().row, 9_999);
    assert!(inside(&s, "row-9999"));
    s.key(Key::Home);
    assert!(s.state().row == 0 && inside(&s, "row-0"));
}

#[test]
fn a_grid_walks_both_ways() {
    let mut s = stage(|s, _| page(Box::column().child(Grid::new(rows(s, 3), row).grow())));
    let at = |s: &Stage<Demo>, i: usize| s.rect(&format!("row-{i}")).unwrap();
    assert!(at(&s, 2)[1] == at(&s, 0)[1] && at(&s, 3)[1] > at(&s, 0)[1] && at(&s, 3)[0] == at(&s, 0)[0]);
    s.key(Key::Tab);
    for k in [Key::Right, Key::Down, Key::Down, Key::Left, Key::Enter] { s.key(k) }
    assert_eq!(s.state().opened, Some(6));
    s.key(Key::PageDown);
    assert!(s.state().row == 30 && inside(&s, "row-30"));
}

#[test]
fn search_types_steers_and_clears() {
    let mut s = stage(list);
    s.type_text("ab");
    assert_eq!((s.state().find.text(), s.state().changes), ("ab", 2));
    s.key(Key::Down);
    assert_eq!((s.state().row, s.state().find.text()), (1, "ab"));
    s.key(Key::Escape);
    assert_eq!((s.state().find.text(), s.state().changes), ("", 3));
    s.type_text("c");
    s.press_name("button", "Clear");
    assert_eq!((s.state().find.text(), s.state().changes), ("", 5));
}

fn slider(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    page(Box::column().child(Slider::new("Level", s.level).range(0.0, 100.0).step(5.0).key("level").on_change(|s: &mut Demo, v, _| s.level = v).on_done(|s: &mut Demo, v, _| s.done.push(v))).child(Slider::new("Off", 1.0).off(true).key("off").on_change(|s: &mut Demo, _, _| s.level = -1.0)))
}

#[test]
fn a_slider_answers_drag_keys_and_wheel() {
    let mut s = stage(slider);
    let [x, y, w, h] = s.rect("level").unwrap();
    let middle = y + h / 2.0;
    s.hold(x + w - 1.0, middle);
    assert_eq!((s.state().level, s.state().done.len()), (100.0, 0));
    s.move_to(x + w / 2.0, middle);
    assert_eq!(s.state().level, 50.0);
    s.release(x + w / 2.0, middle);
    assert_eq!(s.state().done, [50.0]);
    s.key(Key::Right);
    s.key(Key::Right);
    s.key(Key::Left);
    assert_eq!(s.state().level, 55.0);
    s.key(Key::Home);
    assert_eq!(s.state().level, 0.0);
    s.key(Key::End);
    assert_eq!(s.state().level, 100.0);
    s.notch(x + 20.0, middle, 100.0);
    assert_eq!(s.state().level, 95.0);
    for _ in 0..4 { s.wheel(x + 20.0, middle, 10.0) }
    assert_eq!(s.state().level, 90.0);
    let [x, y, _, h] = s.rect("off").unwrap();
    s.hold(x + 30.0, y + h / 2.0);
    s.release(x + 30.0, y + h / 2.0);
    assert_eq!(s.state().level, 90.0);
}

#[test]
fn a_switch_turns_by_pointer_and_key() {
    let mut s = stage(|s, _| page(Box::row().child(Switch::new("Wifi", s.on).key("wifi").on_change(|s: &mut Demo, on, _| s.on = on)).child(Switch::new("Fixed", false).off(true).on_change(|s: &mut Demo, _, _| s.on = false))));
    s.press_name("switch", "Wifi");
    assert!(s.state().on);
    s.key(Key::Tab);
    s.key(Key::Enter);
    assert!(!s.state().on);
}

#[test]
fn tabs_and_menus_walk_with_the_arrows() {
    let mut s = stage(|s, _| {
        let tabs = Tabs::new("Pages", s.tab).tab("One").icon_tab(icon::SEARCH, "Two").tab("Three").on_choose(|s: &mut Demo, i, _| s.tab = i);
        let menu = Menu::new("Actions").item(Item::new("Copy").on_pick(|s: &mut Demo, _| s.picked = "copy")).item(Item::new("Paste").off(true).on_pick(|s: &mut Demo, _| s.picked = "paste")).line().item(Item::new("Delete").danger().on_pick(|s: &mut Demo, _| s.picked = "delete"));
        page(Box::column().child(tabs).child(menu))
    });
    s.press("tab-Pages-1");
    assert_eq!(s.state().tab, 1);
    s.key(Key::Right);
    assert_eq!(s.state().tab, 2);
    s.key(Key::Tab);
    assert_eq!(s.focused(), Some("menu-Actions-0"));
    s.key(Key::Down);
    assert_eq!(s.focused(), Some("menu-Actions-3"));
    s.key(Key::Enter);
    assert_eq!(s.state().picked, "delete");
    s.press("menu-Actions-1");
    assert_eq!(s.state().picked, "delete");
}

const TOP: Bar<Demo> = Bar::new("top", |_, _| {
    let button = |name: &str| Press::new(name, Box::row().center().fill_height().width(size::TILE).child(Text::new(name))).key(name);
    Box::row().fill().along(Place::Apart).child(button("Home").tip("Go home").on_press(|_, act| act.close_all())).child(button("Plain")).into()
});

#[test]
fn a_tip_waits_shows_inside_the_screen_and_leaves() {
    let mut s = Stage::shell(Shell::new("tips", |_| Demo::default()).bar(&TOP), Room::default().empty(), 1.0);
    let (x, y) = s.middle("Home").unwrap();
    s.move_to(x, y);
    s.idle_draws(0.2);
    s.settle();
    s.idle_draws(1.0);
    s.settle();
    let [left, top, wide, _] = s.rect("tip").expect("the tip shows after a rest");
    let [_, at, _, tall] = s.rect("Home").unwrap();
    assert!(left >= 0.0 && wide > 20.0 && top >= at + tall, "{left} {top} {wide}");
    assert_eq!(s.idle_draws(1.0), 0);
    s.press("Home");
    assert!(s.rect("tip").is_none(), "a press puts the tip away");
    let (x, y) = s.middle("Plain").unwrap();
    s.move_to(x, y);
    s.key(Key::Tab);
    s.key(Key::Tab);
    s.key(Key::Tab);
    if s.focused() != Some("Home") { s.key(Key::Tab) }
    s.settle();
    assert_eq!(s.focused(), Some("Home"));
    assert!(s.rect("tip").is_some(), "the keys show it at once");
    s.key(Key::Tab);
    s.settle();
    assert!(s.rect("tip").is_none());
}

#[test]
fn graphs_and_progress_fill_their_share() {
    let mut s = stage(|_, _| page(Box::column()
        .child(Graph::new("Bars", vec![1.0, 0.5]).bars().color(color::GOOD).key("bars").height(size::TILE))
        .child(Graph::new("Line", vec![0.0, 1.0]).filled().height(size::TILE)).child(Graph::new("Nothing", vec![]).height(size::ROW)).child(Graph::new("One", vec![1.0]).height(size::ROW))
        .child(Progress::new("Load", 0.5).color(color::GOOD).key("load"))));
    let shot = s.shot().unwrap();
    let green = |x: f32, y: f32| { let [r, g, ..] = shot.at((x * 1.25) as u32, (y * 1.25) as u32); g > 150 && r < 150 };
    let [x, y, w, h] = s.rect("bars").unwrap();
    assert!(green(x + w * 0.25, y + 2.0) && !green(x + w * 0.75, y + h * 0.4) && green(x + w * 0.75, y + h * 0.6));
    let [x, y, w, h] = s.rect("load").unwrap();
    assert!(green(x + w * 0.4, y + h / 2.0) && !green(x + w * 0.6, y + h / 2.0));
}

fn glow(cells: Cells, bloom: bool) -> kit::Shot {
    let mut s = Stage::new((), (160.0, 160.0), 1.0, move |_, _| {
        let scene = Scene::cells(&cells);
        if bloom { scene.bloom(alpha::GHOST, alpha::NONE) } else { scene }.fill().into()
    });
    s.shot().unwrap()
}

#[test]
fn a_scene_draws_letters_colors_and_bloom() {
    let white = Picture::from_rgba(20, 20, (0..400).flat_map(|i| [255, 255, 255, if i % 20 >= 10 { 255 } else { 0 }]).collect()).unwrap();
    let letters = Letters::picture(white, 2, " #").unwrap();
    assert!(Letters::picture(Picture::from_rgba(3, 3, vec![0; 36]).unwrap(), 2, "ab").is_err());
    let cells = Cells::new(letters);
    let cell = |letter, ink, back| Cell { letter, ink, back };
    cells.set(2, [10, 20, 30], &[cell('#', [250, 100, 0], None), cell(' ', [255; 3], None), cell('?', [255; 3], None), cell(' ', [255; 3], Some([0, 0, 200]))]);
    let near = |a: [u8; 4], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2);
    let plain = glow(cells.clone(), false);
    for (x, y, rgb) in [(60, 40, [250, 100, 0]), (100, 40, [10, 20, 30]), (60, 120, [10, 20, 30]), (100, 120, [0, 0, 200]), (10, 10, [10, 20, 30])] { assert!(near(plain.at(x, y), rgb), "{x} {y} {:?}", plain.at(x, y)) }
    let lit = glow(cells.clone(), true);
    assert!(lit.at(82, 40)[0] > plain.at(82, 40)[0] + 20 && near(lit.at(150, 10), [10, 20, 30].map(|v| v + 1)));
    cells.set(1, [0, 0, 0], &[cell('#', [0, 255, 0], None)]);
    assert!(near(glow(cells, false).at(80, 80), [0, 255, 0]));
}

#[test]
fn a_glow_covers_the_whole_scene_and_keeps_few_screens_of_memory() {
    let cells = Cells::new(Letters::drawn(" #").unwrap());
    cells.set(40, [0; 3], &[Cell { letter: '#', ink: [255; 3], back: None }; 40 * 12]);
    let stage = |strength| { let cells = cells.clone(); Stage::new((), (1280.0, 768.0), 1.0, move |_, _| Scene::cells(&cells).bloom(strength, alpha::NONE).fill().into()) };
    let (mut lit, mut plain) = (stage(alpha::GHOST), stage(alpha::NONE));
    let screens = lit.layers().unwrap();
    assert!(screens < 8.0, "{screens}");
    let (lit, plain) = (lit.shot().unwrap(), plain.shot().unwrap());
    let light = |shot: &kit::Shot, x: u32, y: u32| (y..y + 384).step_by(3).flat_map(|y| (x..x + 640).step_by(3).map(move |x| (x, y))).map(|(x, y)| u64::from(shot.at(x, y)[1])).sum::<u64>();
    let more = [(0, 0), (640, 0), (0, 384), (640, 384)].map(|(x, y)| light(&lit, x, y) - light(&plain, x, y));
    assert!(more[0] > 0 && more.iter().all(|m| m.abs_diff(more[0]) < more[0] / 10), "{more:?}");
}

#[test]
fn a_picture_turns_into_letters() {
    let letters = Letters::drawn(" .:-=+*#%@").unwrap();
    let mut s = Stage::new((), (200.0, 200.0), 1.0, move |_, _| Box::row().fill().child(Scene::new(Box::column().fill().child(Box::row().height_share(0.5).color(color::TEXT)).child(Box::row().height_share(0.5).color(color::BACKGROUND))).ascii(&letters, 10).fill()).into());
    let shot = s.shot().unwrap();
    let light = |from: u32| (from..from + 80).flat_map(|y| (0..200).map(move |x| (x, y))).map(|(x, y)| u64::from(shot.at(x, y)[1])).sum::<u64>() / 16_000;
    assert!(light(10) > 40 && light(110) < 10, "{} {}", light(10), light(110));
}

mod brand { kit::theme!("tests/brand.toml", "tests/brand-blue.toml"); }

#[test]
fn a_shader_can_read_a_picture() {
    kit::theme::set(&brand::THEMES[0]).unwrap();
    let half = Picture::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
    let mut s = Stage::new((), (100.0, 100.0), 1.0, move |_, _| Shader::new(brand::effect::PRINT).picture(&half).fill().into());
    let shot = s.shot().unwrap();
    assert!(shot.at(10, 50)[1] > 250 && shot.at(10, 50)[0] < 5 && shot.at(90, 50)[2] > 250, "{:?} {:?}", shot.at(10, 50), shot.at(90, 50));
}

#[test]
fn only_what_is_busy_or_moving_draws_by_itself() {
    let mut s = stage(|s, _| page(Box::column().child(if s.on { Progress::busy("Work") } else { Progress::new("Work", 0.5) })));
    assert_eq!(s.idle_draws(0.5), 0);
    s.change(|s| s.on = true);
    assert!(s.idle_draws(0.5) > 10);
    s.change(|s| s.on = false);
    s.settle();
    assert_eq!(s.idle_draws(0.5), 0);
    let mut s = stage(|_, _| Scene::moving(effect::DUSK, &[color::BACKGROUND, color::ACCENT]).fill().into());
    assert!(s.idle_draws(0.5) > 10);
}

#[test]
fn a_drawer_slides_to_the_height_of_its_rows_and_goes_when_shut() {
    let mut s = Stage::new(false, (200.0, 400.0), 1.0, |open: &bool, _| Box::column()
        .children(Drawer::new(*open, Box::column().children((0..4).map(|_| Box::row().height(size::ROW)))).most(size::ROW.times(3)).key("drawer").shown())
        .child(Box::row().height(size::ROW).key("below")).into());
    let top = |s: &Stage<bool>| s.rect("below").unwrap()[1];
    assert_eq!(top(&s), 0.0);
    s.change(|open| *open = true);
    let row = s.rect("below").unwrap()[3];
    assert_eq!(top(&s), 3.0 * row);
    assert_eq!(s.idle_draws(1.0), 0);
    s.change(|open| *open = false);
    assert!(top(&s) == 0.0 && s.rect("drawer").is_none());
}
