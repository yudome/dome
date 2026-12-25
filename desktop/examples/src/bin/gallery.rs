use kit::{Bar, Box, Cell, Cells, Choice, Field, Frame, Graph, Grid, Icon, Input, Item, Letters, List, Menu, Node, Overlay, Part, Press, Progress, Scene, Search, Secret, Shader, Shell, Slider, Switch, Tabs, Text, Ui, alpha, color, effect, icon, radius, size, space, text};

const RAMP: &str = " .:-=+*#%@";
const WORDS: [&str; 12] = ["amber", "birch", "cedar", "delta", "ember", "fjord", "grove", "heath", "inlet", "juniper", "knoll", "lagoon"];

struct Demo { on: bool, moves: bool, level: f32, steps: f32, tab: usize, picked: String, find: Field, name: Field, secret: Secret, row: usize, tile: usize, letters: Letters, cells: Cells }

const TOP: Bar<Demo> = Bar::new("gallery-bar", bar);
const CONTROLS: Overlay<Demo> = Overlay::new("gallery-controls", controls).width(size::WINDOW).from_start();
const LISTS: Overlay<Demo> = Overlay::new("gallery-lists", lists).width(size::WINDOW);
const SCENES: Overlay<Demo> = Overlay::new("gallery-scenes", scenes).width(size::WINDOW);

fn found(s: &Demo) -> Vec<String> {
    (0..600).map(|i| format!("{} {}", WORDS[i % WORDS.len()], i / WORDS.len() + 1)).filter(|w| w.contains(s.find.text())).collect()
}

fn bar(_: &Demo, ui: &mut Ui<Demo>) -> Node<Demo> {
    let tab = |name: &str, on: bool, to: &'static Overlay<Demo>, tip: &str| Press::new(name, Box::row().fill_height().pad_x(space::MEDIUM).radius(radius::SMALL).color(if on { color::RAISED } else { color::SURFACE }).child(Text::new(name))).on_press(move |_, act| act.toggle(to)).tip(tip);
    Box::row().fill().color(color::SURFACE).pad(space::TINY).gap(space::TINY)
        .child(tab("Controls", ui.is_open(&CONTROLS), &CONTROLS, "Everything you press, drag or type in"))
        .child(tab("Lists", ui.is_open(&LISTS), &LISTS, "Long lists and grids"))
        .child(tab("Scenes", ui.is_open(&SCENES), &SCENES, "Moving backgrounds"))
        .into()
}

fn part(name: &str, inside: impl Into<Node<Demo>>) -> Box<Demo> {
    Box::column().gap(space::SMALL).child(Text::new(name).style(text::CAPTION).color(color::MUTED)).child(inside)
}

fn line(name: &str, inside: impl Into<Node<Demo>>) -> Box<Demo> {
    Box::row().gap(space::MEDIUM).child(Text::new(name).width(size::TILE)).child(Box::column().grow().child(inside))
}

fn button(name: &str) -> Press<Demo> {
    Press::new(name, Box::row().center().height(size::CONTROL).pad_x(space::MEDIUM).radius(radius::MEDIUM).color(color::RAISED).child(Text::new(name)))
}

fn moves(s: &Demo) -> Switch<Demo> { Switch::new("Moves", s.moves).on_change(|s: &mut Demo, on, _| s.moves = on) }

fn controls(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    let wave: Vec<f32> = (0..48).map(|i| 0.5 + 0.45 * (i as f32 * 0.35).sin()).collect();
    let left = Box::column().gap(space::LARGE).grow()
        .child(part("Buttons", Box::row().gap(space::SMALL).child(button("Press").tip("A button").on_press(|s: &mut Demo, _| s.picked = "Press".into())).child(button("Off").off(true))))
        .child(part("Switches", Box::row().gap(space::MEDIUM)
            .child(Switch::new("Follows", s.on).on_change(|s: &mut Demo, on, _| s.on = on))
            .child(Switch::new("Always on", true)).child(Switch::new("Always off", false))
            .child(Switch::new("On and off", true).off(true)).child(Switch::new("Off and off", false).off(true))))
        .child(part("Sliders", Box::column()
            .child(line("Smooth", Slider::new("Smooth", s.level).on_change(|s: &mut Demo, v, _| s.level = v)))
            .child(line("In steps", Slider::new("In steps", s.steps).range(0.0, 10.0).step(1.0).color(color::GOOD).on_change(|s: &mut Demo, v, _| s.steps = v)))
            .child(line("Off", Slider::new("Off slider", 0.4).off(true)))))
        .child(part("Progress", Box::column().gap(space::SMALL).child(line("Level", Progress::new("Level", s.level))).child(line("Full", Progress::new("Full", 1.0).color(color::GOOD))).child(line("Empty", Progress::new("Empty", 0.0))).child(line("Busy", Box::row().gap(space::MEDIUM).child(Box::column().grow().child(if s.moves { Progress::busy("Busy") } else { Progress::new("Busy", 0.0) })).child(moves(s))))));
    let right = Box::column().gap(space::LARGE).grow()
        .child(part("Tabs", ["One", "Two", "Three"].into_iter().fold(Tabs::new("Pages", s.tab), Tabs::tab).on_choose(|s: &mut Demo, i, _| s.tab = i)))
        .child(part("Fields", Box::column().gap(space::SMALL)
            .child(Search::new("Search", &s.find, |s: &mut Demo| &mut s.find).hint("Search"))
            .child(Input::new("Name", &s.name, |s: &mut Demo| &mut s.name).hint("Name"))
            .child(Input::secret("Password", &s.secret, |s: &mut Demo| &mut s.secret).hint("Password"))))
        .child(part("Menu", Frame::new(Menu::new("Actions")
            .item(Item::new("Copy").keys("Ctrl C").on_pick(|s: &mut Demo, _| s.picked = "Copy".into()))
            .item(Item::new("Find").icon(icon::SEARCH).on_pick(|s: &mut Demo, _| s.picked = "Find".into()))
            .item(Item::new("Paste").off(true)).line()
            .item(Item::new("Delete").icon(icon::CLOSE).danger().on_pick(|s: &mut Demo, _| s.picked = "Delete".into()))).no_shadow()))
        .child(part("Graphs", Box::row().gap(space::MEDIUM)
            .child(Graph::new("Line", wave.clone()).height(size::ROW).grow())
            .child(Graph::new("Filled", wave.clone()).filled().color(color::GOOD).height(size::ROW).grow())
            .child(Graph::new("Bars", wave).bars().color(color::WARNING).height(size::ROW).grow())));
    Box::column().gap(space::LARGE)
        .child(Text::new(if s.picked.is_empty() { "Controls".into() } else { format!("Controls, last picked {}", s.picked) }).style(text::HEADING))
        .child(Box::row().across(kit::Place::Start).gap(space::HUGE).child(left).child(right))
        .into()
}

fn lists(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    let all = found(s);
    let count = all.len();
    let names = all.clone();
    let rows = Choice::new("Words", count, s.row).on_choose(|s: &mut Demo, i, _| s.row = i).on_open(|s: &mut Demo, i, _| s.picked = found(s)[i].clone());
    let tiles = Choice::new("Tiles", 200, s.tile).columns(3).on_choose(|s: &mut Demo, i, _| s.tile = i);
    let row = move |_: &Demo, i: usize| Box::row().fill_width().gap(space::SMALL).child(Icon::new(icon::RIGHT).color(color::MUTED)).child(Text::new(names[i].clone())).into();
    let list: Node<Demo> = if count == 0 { Box::column().center().fill().child(Text::new("Nothing found").color(color::MUTED)).into() } else { List::new(rows.clone(), row).fill().into() };
    Box::column().gap(space::MEDIUM)
        .child(Search::new("Find a word", &s.find, |s: &mut Demo| &mut s.find).hint("Type a word").focused().steers(&rows).on_change(|s, _| s.row = 0))
        .child(Box::row().height(size::PANEL).gap(space::LARGE).child(Box::column().fill_height().grow().child(list))
            .child(Grid::new(tiles, |_: &Demo, i| Text::new(format!("{}", i + 1)).style(text::TITLE).into()).fill_height()))
        .child(Text::new(if s.picked.is_empty() { "Up and Down move, Enter opens".into() } else { format!("Opened {}", s.picked) }).style(text::CAPTION).color(color::MUTED))
        .into()
}

fn scenes(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    let sky = || if s.moves { Scene::<Demo>::moving(effect::DUSK, &[color::BACKGROUND, color::ACCENT]) } else { Scene::new(Shader::new(effect::DUSK).color(color::BACKGROUND).color(color::ACCENT).fill()) };
    let card = |name: &str, scene: Scene<Demo>| part(name, Box::layers().height(size::TILE.times(2)).radius(radius::MEDIUM).clip().child(scene.fill())).grow();
    let pair = |a: Box<Demo>, b: Box<Demo>| Box::row().gap(space::MEDIUM).child(a).child(b);
    Box::column().gap(space::MEDIUM)
        .child(Box::row().gap(space::SMALL).child(moves(s)).child(Text::new("Moves")))
        .child(pair(card("Any shader", sky()), card("The same in letters", sky().ascii(&s.letters, 24))))
        .child(pair(card("Letters, tinted, with bloom", sky().ascii(&s.letters, 24).tint(color::GOOD).bloom(alpha::GHOST, alpha::NONE)), card("Letters from a program", Scene::cells(&s.cells).bloom(alpha::GHOST, alpha::DISABLED))))
        .into()
}

fn picture() -> Vec<Cell> {
    let hue = |v: f32| (v * 255.0) as u8;
    (0..24 * 64).map(|i| {
        let (x, y) = ((i % 64) as f32 / 64.0, (i / 64) as f32 / 24.0);
        let far = ((x - 0.5) * 2.6).hypot(y - 0.5);
        let light = (1.0 - (far - 0.35).abs() * 8.0).max(0.0);
        let letter = RAMP.as_bytes()[(light * 9.0) as usize] as char;
        Cell { letter, ink: [hue(x), hue(light), hue(1.0 - x)], back: (i / 64 == 23).then_some([40, 40, 60]) }
    }).collect()
}

fn main() {
    run::start(Shell::new("gallery", |_| {
        let letters = Letters::drawn(RAMP).expect("the code font draws plain letters");
        let cells = Cells::new(letters.clone());
        cells.set(64, [16, 16, 16], &picture());
        Demo { on: true, moves: false, level: 0.6, steps: 4.0, tab: 0, picked: String::new(), find: Field::default(), name: Field::new("Ada"), secret: Secret::default(), row: 0, tile: 4, letters, cells }
    }).bar(&TOP).overlay(&CONTROLS).overlay(&LISTS).overlay(&SCENES));
}
