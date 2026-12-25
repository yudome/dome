use kit::{Bar, Box, Graph, Input, Layer, Letters, Lock, LockNews, Node, Overlay, Part, Place, Popup, Press, Scene, Secret, Shader, Shell, Side, Switch, Text, Ui};
use source::{Fake, Live, Source};
use std::time::Duration;

kit::theme!("themes/night.toml");

source::data! {
    pub parts Data { clock: Clock, load: Load }
    pub struct Clock { hour: u8, minute: u8 }
    pub struct Load { cpu: Vec<f32>, memory: Vec<f32> }
}

struct Night { live: Live<Data>, letters: Letters, moves: bool, word: Secret, wrong: bool }

const SKY: Overlay<Night> = Overlay::new("night-sky", sky).full().layer(Layer::Background).quiet().from_start().on_every_screen();
const EDGE: Bar<Night> = Bar::new("night-edge", edge).side(Side::Left).thick(size::CONTROL.times(2));
const LOAD: Popup<Night> = Popup::new("night-load", load).width(size::FIELD);
const LOCK: Lock<Night> = Lock::new("night-lock", lock);

fn sky(s: &Night, _: &mut Ui<Night>) -> Node<Night> {
    let scene = if s.moves { Scene::moving(effect::DUSK, &[color::BACKGROUND, color::ACCENT]) } else { Scene::new(Shader::new(effect::DUSK).color(color::BACKGROUND).color(color::ACCENT).fill()) };
    scene.ascii(&s.letters, 60).bloom(alpha::GHOST, alpha::NONE).fill().into()
}

fn time(s: &Night, between: &str) -> String { format!("{:02}{between}{:02}", s.live.data.clock.hour, s.live.data.clock.minute) }

fn item(name: &str) -> Press<Night> {
    Press::new(name, Box::row().center().fill_width().height(size::CONTROL).child(Text::new(name)))
}

fn edge(s: &Night, _: &mut Ui<Night>) -> Node<Night> {
    Box::column().fill().along(Place::Apart).pad(space::TINY).color(color::SURFACE)
        .child(Text::new(time(s, "\n")).style(text::TITLE).wrap().across(Place::Middle))
        .child(Box::column().gap(space::TINY)
            .child(item("load").opens(&LOAD).tip("What the machine is doing"))
            .child(item("lock").on_press(|_, act| act.lock())))
        .into()
}

fn load(s: &Night, _: &mut Ui<Night>) -> Node<Night> {
    let row = |name: &str, values: &[f32]| Box::column().gap(space::TINY).child(Text::new(name).color(color::MUTED)).child(Graph::new(name, values).range(0.0, 1.0).filled().height(size::ROW));
    Box::column().gap(space::MEDIUM)
        .child(row("cpu", &s.live.data.load.cpu)).child(row("memory", &s.live.data.load.memory))
        .child(Box::row().along(Place::Apart).child(Text::new("moving sky")).child(Switch::new("Moving sky", s.moves).on_change(|s: &mut Night, on, _| s.moves = on)))
        .into()
}

fn lock(s: &Night, ui: &mut Ui<Night>) -> Node<Night> {
    Box::layers().fill().child(sky(s, ui)).child(Box::column().width(size::FIELD).gap(space::LARGE)
        .child(Text::new(time(s, ":")).style(text::CLOCK).across(Place::Middle))
        .child(Input::secret("The word is night", &s.word, |s: &mut Night| &mut s.word).hint(if s.wrong { "not that one" } else { "the word is night" }).focused()
            .on_submit(|s, act| {
                s.wrong = !s.word.read(|w| w == "night");
                s.word.clear();
                if !s.wrong { act.unlock() }
            })))
        .into()
}

fn fake() -> Fake<Data> {
    let wave = |by: f32| (0..40).map(|i| 0.5 + 0.4 * (i as f32 * by).sin()).collect();
    Fake::new(Data { clock: Clock { hour: 23, minute: 7 }, load: Load { cpu: wave(0.6), memory: wave(0.2) } })
        .every(Duration::from_secs(1), |d| d.load.cpu.rotate_left(1))
}

fn main() {
    run::start(Shell::new("night", |remote| {
        run::feed(remote, Source::pick(Source::<Data>::runtime_socket("night.sock"), fake), |s: &mut Night| &mut s.live);
        Night { live: Live::default(), letters: Letters::drawn(" .:-=+*#%@").expect("the code font draws plain letters"), moves: false, word: Secret::default(), wrong: false }
    }).theme(&THEMES[0]).overlay(&SKY).bar(&EDGE).popup(&LOAD).lock(&LOCK).on_lock(|s, news, _| if news == LockNews::Locked { s.wrong = false }));
}
