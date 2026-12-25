use kit::{At, Bar, Box, Choice, Field, List, Node, Overlay, Part, Place, Popup, Press, Progress, Search, Shell, Slider, Switch, Text, Ui};
use source::{Fake, Link, Live, Source, json};
use std::time::Duration;

kit::theme!("themes/panel.toml");

source::data! {
    pub parts Data { clock: Clock, spaces: Vec<Space>, sound: Sound, battery: Battery, apps: Vec<String> }
    pub struct Clock { time: String, date: String }
    pub struct Space { name: String, active: bool, windows: u32 }
    pub struct Sound { volume: f32, muted: bool }
    pub struct Battery { level: f32, charging: bool }
}

struct Panel { live: Live<Data>, link: Link, find: Field, at: usize }

const TOP: Bar<Panel> = Bar::new("panel-bar", bar);
const SOUND: Popup<Panel> = Popup::new("panel-sound", sound).width(size::FIELD);
const POWER: Popup<Panel> = Popup::new("panel-power", power).width(size::FIELD);
const APPS: Overlay<Panel> = Overlay::new("panel-apps", apps).width(size::PANEL).at(At::Middle, At::Middle);

fn found(s: &Panel) -> Vec<&String> {
    let wish = s.find.text().to_lowercase();
    s.live.data.apps.iter().filter(|a| a.to_lowercase().contains(&wish)).collect()
}

fn bar(s: &Panel, ui: &mut Ui<Panel>) -> Node<Panel> {
    let Data { clock, spaces, sound, battery, .. } = &s.live.data;
    let spaces = spaces.iter().map(|w| {
        let name = w.name.clone();
        Press::chip(&w.name, w.name.clone(), w.active).tip(format!("{} windows", w.windows)).on_press(move |s: &mut Panel, _| s.link.command("space", json!(name)))
    });
    Box::row().fill().pad(space::TINY).along(Place::Apart).color(color::SURFACE)
        .child(Box::row().fill_height().gap(space::TINY).child(Press::chip("Apps", "Apps", ui.is_open(&APPS)).on_press(|_, act| act.toggle(&APPS))).children(spaces))
        .child(Text::new(format!("{}  {}", clock.date, clock.time)).style(text::VALUE))
        .child(Box::row().fill_height().gap(space::TINY)
            .child(Press::chip("Sound", if sound.muted { "Muted".into() } else { format!("Sound {:.0}%", sound.volume * 100.0) }, ui.is_open(&SOUND)).opens(&SOUND).on_wheel(|s: &mut Panel, by, _| s.link.command("volume", json!(s.live.data.sound.volume - by.signum() * 0.05))))
            .child(Press::chip("Battery", format!("{:.0}%", battery.level * 100.0), ui.is_open(&POWER)).opens(&POWER)))
        .into()
}

fn sound(s: &Panel, _: &mut Ui<Panel>) -> Node<Panel> {
    let sound = &s.live.data.sound;
    Box::column().gap(space::MEDIUM)
        .child(Box::row().along(Place::Apart).child(Text::new("Sound").style(text::HEADING)).child(Switch::new("Sound on", !sound.muted).on_change(|s: &mut Panel, on, _| s.link.command("mute", json!(!on)))))
        .child(Slider::new("Volume", sound.volume).off(sound.muted).on_change(|s: &mut Panel, v, _| s.link.command("volume", json!(v))))
        .into()
}

fn power(s: &Panel, _: &mut Ui<Panel>) -> Node<Panel> {
    let battery = &s.live.data.battery;
    Box::column().gap(space::MEDIUM)
        .child(Text::new(if battery.charging { "Charging" } else { "On battery" }).style(text::HEADING))
        .child(Progress::new("Battery", battery.level).color(if battery.level < 0.2 { color::DANGER } else { color::GOOD }))
        .into()
}

fn apps(s: &Panel, _: &mut Ui<Panel>) -> Node<Panel> {
    let names: Vec<String> = found(s).into_iter().cloned().collect();
    let rows = Choice::new("Found", names.len(), s.at).on_choose(|s: &mut Panel, i, _| s.at = i).on_open(|s: &mut Panel, i, act| {
        let name = found(s)[i].clone();
        s.link.command("start", json!(name));
        s.find.clear();
        act.close(&APPS);
    });
    Box::column().gap(space::SMALL)
        .child(Search::new("Find an app", &s.find, |s: &mut Panel| &mut s.find).hint("Find an app").focused().steers(&rows).on_change(|s, _| s.at = 0))
        .child(List::new(rows, move |_: &Panel, i| Text::new(names[i].clone()).into()).height(size::ROW.times(6)))
        .into()
}

fn fake() -> Fake<Data> {
    let space = |name: &str, active, windows| Space { name: name.into(), active, windows };
    Fake::new(Data {
        clock: Clock { time: "09:41".into(), date: "Mon 6 July".into() },
        spaces: vec![space("1", true, 2), space("2", false, 1), space("3", false, 0)],
        sound: Sound { volume: 0.6, muted: false },
        battery: Battery { level: 0.84, charging: true },
        apps: ["Browser", "Calendar", "Files", "Mail", "Music", "Notes", "Photos", "Settings", "Terminal"].map(Into::into).into(),
    }).answer(|d, what, body| {
        match what {
            "space" => d.spaces.iter_mut().for_each(|w| w.active = body == &json!(w.name)),
            "volume" => d.sound.volume = body.as_f64().unwrap_or(0.0).clamp(0.0, 1.0) as f32,
            "mute" => d.sound.muted = body == &json!(true),
            "start" => {}
            _ => return Err(format!("nothing answers {what}")),
        }
        Ok(json!(null))
    }).every(Duration::from_secs(60), |d| d.battery.level = (d.battery.level + 0.01).min(1.0))
}

fn main() {
    run::start(Shell::new("panel", |remote| {
        let from = Source::pick(Source::<Data>::runtime_socket("panel.sock"), fake);
        Panel { live: Live::default(), link: run::feed(remote, from, |s: &mut Panel| &mut s.live), find: Field::default(), at: 0 }
    }).theme(&THEMES[0]).bar(&TOP).popup(&SOUND).popup(&POWER).overlay(&APPS));
}
