use kit::{Bar, Box, Node, Part, Place, Popup, Press, Shell, Text, Ui};
use source::{Fake, Link, Live, Source, json};

kit::theme!("theme.toml");

source::data! {
    pub parts Data { clock: Clock, light: Light }
    pub struct Clock { time: String, date: String }
    pub struct Light { on: bool }
}

struct Mine { live: Live<Data>, link: Link }

const TOP: Bar<Mine> = Bar::new("bar", bar);
const DAY: Popup<Mine> = Popup::new("day", day).width(size::FIELD);

fn bar(s: &Mine, ui: &mut Ui<Mine>) -> Node<Mine> {
    let Data { clock, light } = &s.live.data;
    Box::row().fill().pad(space::TINY).along(Place::Apart).color(color::SURFACE)
        .child(Press::chip("Light", format!("Light {}", if light.on { "on" } else { "off" }), light.on).tip("Turn the light on or off").on_press(|s: &mut Mine, _| s.link.command("light", json!(!s.live.data.light.on))))
        .child(Press::chip("Clock", clock.time.clone(), ui.is_open(&DAY)).opens(&DAY))
        .into()
}

fn day(s: &Mine, _: &mut Ui<Mine>) -> Node<Mine> {
    let clock = &s.live.data.clock;
    Box::column().gap(space::SMALL).child(Text::new(clock.time.clone()).style(text::CLOCK)).child(Text::new(clock.date.clone()).color(color::MUTED)).into()
}

fn fake() -> Fake<Data> {
    Fake::new(Data { clock: Clock { time: "09:41".into(), date: "Monday 6 July".into() }, light: Light { on: false } }).answer(|d, what, body| {
        if what != "light" { return Err(format!("nothing answers {what}")) }
        d.light.on = body == &json!(true);
        Ok(json!(null))
    })
}

fn shell() -> Shell<Mine> {
    Shell::new("my-shell", |remote| {
        let from = Source::pick(Source::<Data>::runtime_socket("my-shell.sock"), fake);
        Mine { live: Live::default(), link: run::feed(remote, from, |s: &mut Mine| &mut s.live) }
    }).theme(&THEMES[0]).bar(&TOP).popup(&DAY)
}

fn main() { run::start(shell()) }

#[cfg(test)]
mod tests {
    use super::*;
    use kit::Room;
    use std::time::Duration;

    #[test]
    fn the_light_turns_on_and_the_clock_opens() {
        let mut s = run::headless(shell(), Room::default(), 1.0);
        let wait = Duration::from_secs(2);
        assert!(s.wait(wait, |s| s.live.up && !s.live.data.clock.time.is_empty()));
        s.press_name("button", "Light");
        assert!(s.wait(wait, |s| s.live.data.light.on));
        s.press_name("button", "Clock");
        assert!(s.rect("surface-day").is_some());
    }
}
