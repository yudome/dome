use kit::{Bar, Box, Node, Part, Place, Press, Shell, Text, Ui, color, radius, space, text};
use source::{Fake, Link, Live, Source, json};
use std::time::Duration;

source::data! {
    pub parts Data { clock: Clock, audio: Audio }
    pub struct Clock { time: String, ticks: u64 }
    pub struct Audio { volume: f64, muted: bool }
}

struct Demo { live: Live<Data>, link: Link }

const TOP: Bar<Demo> = Bar::new("live-bar", bar);

fn chip(name: &str, label: String) -> Press<Demo> {
    Press::new(name, Box::row().pad_x(space::SMALL).fill_height().center().radius(radius::SMALL).color(color::RAISED).child(Text::new(label)))
}

fn bar(s: &Demo, _: &mut Ui<Demo>) -> Node<Demo> {
    let Data { clock, audio } = &s.live.data;
    let state = if s.live.up { "Connected" } else { "Waiting for the source" };
    Box::row().fill().color(color::SURFACE).pad(space::TINY).along(Place::Apart).across(Place::Middle)
        .child(Text::new(s.live.trouble.as_deref().unwrap_or(state)))
        .child(Text::new(format!("{} tick {}", clock.time, clock.ticks)).style(text::VALUE))
        .child(Box::row().fill_height().gap(space::TINY)
            .child(chip("Louder", format!("Volume {:.0}%", audio.volume * 100.0)).on_press(|s: &mut Demo, _| s.link.command("audio", json!({ "step": 0.1 }))))
            .child(chip("Mute", if audio.muted { "Muted" } else { "Sound on" }.into()).on_press(|s: &mut Demo, _| s.link.command("audio", json!({ "mute": true })))))
        .into()
}

fn fake() -> Fake<Data> {
    Fake::sample().every(Duration::from_secs(1), |d: &mut Data| d.clock.ticks += 1).answer(|d, what, body| {
        if what == "audio" && let Some(by) = body["step"].as_f64() { d.audio.volume = (d.audio.volume + by).min(1.0) }
        if what == "audio" && body["mute"] == true { d.audio.muted = !d.audio.muted }
        Ok(json!(null))
    })
}

fn main() {
    run::start(Shell::new("live", |remote| {
        let from = Source::pick(Source::<Data>::runtime_socket("tiny.sock"), fake);
        Demo { live: Live::default(), link: run::feed(remote, from, |s: &mut Demo| &mut s.live) }
    }).bar(&TOP));
}
