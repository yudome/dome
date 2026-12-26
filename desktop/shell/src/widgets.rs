use crate::{Dome, agent, calendar, color, data::{Entry, TrayItem}, effect, github, look::{high, rgb, step}, media, motion, net, notes, power, size, sound, tail, tray, space, system, text, weather};
use kit::{Box, Color, Face, Icon, Image, Motion, Node, Part, Place, Press, Screen, Shader, Skin, Text};
use source::json;
use std::time::Duration;

const SHAPES: [(f32, Option<f32>, Option<f32>); 10] = [(4.0, None, None), (2.0, Some(9.0), Some(0.16)), (2.0, Some(3.0), Some(0.28)), (2.0, Some(4.0), Some(0.28)), (2.0, Some(5.0), Some(0.45)), (8.0, None, Some(0.0)), (1.4, None, Some(0.0)), (8.0, Some(4.0), Some(0.45)), (1.0, None, Some(0.0)), (8.0, Some(8.0), Some(0.12))];

pub struct Here { pub covered: bool, ink: Option<(Color, Color)>, fade: Motion }

impl Here {
    pub fn new(s: &Dome, screen: &Screen) -> Self {
        let d = &s.live.data;
        let long = Duration::from_secs_f32(d.settings.wallpaper_transition_ms / 1000.0);
        let own = d.ink.verdicts.get(&screen.name).map(|c| if c == "black" { (color::INK_DARK, color::INK_LIGHT) } else { (color::INK_LIGHT, color::INK_DARK) });
        Self { covered: d.workspaces.fullscreen.contains(&screen.name), ink: own.filter(|_| d.ink.bare), fade: if s.seen.changed.is_some_and(|at| at.elapsed() < long) { motion::INK } else { motion::NONE } }
    }
    fn pick(&self, normal: Color) -> Color { self.ink.map_or(normal, |i| i.0) }
    fn turned(&self) -> Color { self.ink.map_or(color::INVERSE, |i| i.1) }
}

fn slot(name: &'static str, inside: impl Into<Node<Dome>>) -> Press<Dome> {
    Press::bare(name, Box::row().center().width(size::SLOT).height(size::LINE).child(inside)).reach(space::REACH).key(name)
}

fn stat(name: &'static str, glyph: &str, ink: Color, here: &Here) -> Press<Dome> { slot(name, Icon::glyph(glyph).color(ink).motion(here.fade).key(format!("{name} icon"))) }

pub fn draw(s: &Dome, e: &Entry, here: &Here) -> Option<Node<Dome>> {
    let d = &s.live.data;
    let set = &d.settings;
    let plain = here.pick(color::TEXT);
    let part = match e.id.as_str() {
        "workspaces" => workspaces(s, here),
        "clock" => Press::bare("Clock", Box::row().child(Text::new(d.bar.clock.clone()).style(text::VALUE).within(size::DIGIT).plain_edges().color(plain).motion(here.fade).key("clock text"))).opens(&calendar::CALENDAR).reach(space::REACH).key("clock").into(),
        "weather" => {
            let sky = d.weather.slots.get(d.weather.index).filter(|w| w.code >= 0);
            let glyph = sky.map_or(&set.weather_loading_icon, |w| if w.glyph.is_empty() { &set.weather_icon } else { &w.glyph });
            slot("Weather", Icon::glyph(glyph.as_str()).size(size::SKY).color(plain).motion(here.fade).key("weather icon")).opens(&weather::WEATHER).into()
        }
        "notify" => stat("Notifications", &set.icon_bell, plain, here).opens(&notes::NOTES).into(),
        "github" => stat("Contributions", &set.icon_github, color::TEXT, here).opens(&github::GITHUB).into(),
        "cpu" => stat("Processor", &set.icon_cpu, plain, here).opens(&system::CPU).into(),
        "memory" => stat("Memory", &set.icon_memory, plain, here).opens(&system::MEMORY).into(),
        "media" => stat("Media", &set.icon_app, plain, here).opens(&media::MEDIA).into(),
        "network" => stat("Network", network(s), plain, here).opens(&net::NETWORK).into(),
        "volume" => {
            let level = d.volume().map_or(0.0, |v| v.volume * 100.0);
            stat("Volume", if level >= 67.0 { &set.icon_volume_high } else if level >= 34.0 { &set.icon_volume_mid } else { &set.icon_volume_low }, plain, here).opens(&sound::VOLUME).into()
        }
        "caffeine" => stat("Caffeine", &set.icon_awake, color::TEXT, here).on_press(|s: &mut Dome, _| s.link.command("system", json!({ "caffeine": "toggle" }))).into(),
        "tailscale" => slot("Tailscale", tailscale(s, here)).opens(&tail::TAILSCALE).into(),
        "power" => match d.battery() {
            None => stat("Power", &set.icon_power_plug, color::TEXT, here).opens(&power::POWER).into(),
            Some(b) => {
                let way = match b.state.as_str() { "Charging" => 1.0, "Discharging" => -1.0, _ => 0.0 };
                let flow = Shader::new(effect::FLOW).color(color::TEXT).color(color::DIM).values([way, b.watts, 0.0, 0.0]).key("power flow").width(size::BATTERY).height(size::ICON);
                slot("Power", if way == 0.0 || here.covered { flow.values([0.0; 4]) } else { flow.beat(motion::FLOW) }).opens(&power::POWER).into()
            }
        },
        "agent" => slot("Lupa", Face::new(&s.face, &skin(s)).paused(here.covered).width(size::FACE).height(size::ICON)).opens(&agent::AGENT).into(),
        "tray" => tray(s, here),
        "spacer" => Box::row().width(size::UNIT.times(if e.size > 0.0 { e.size as u16 } else { 12 })).into(),
        _ => return None,
    };
    let shown = match e.id.as_str() {
        "media" => d.media.wanted,
        "caffeine" => d.system.awake.as_ref().is_some_and(|a| a.mode == "on"),
        "tray" => !d.tray.is_empty(),
        _ => true,
    };
    shown.then_some(part)
}

fn network(s: &Dome) -> &str {
    let (net, set) = (&s.live.data.network, &s.live.data.settings);
    match net.kind.as_str() {
        "wifi" => net::bars(set, net.bars),
        kind if net.has_wifi && (!net.connected || kind.is_empty()) => &set.icon_wifi_off,
        _ => &set.icon_ethernet,
    }
}

pub fn skin(s: &Dome) -> Skin {
    let look = &s.live.data.lupa.look;
    let own = Skin::default();
    Skin { top: rgb(&look.top).unwrap_or(own.top), low: rgb(&look.low).unwrap_or(own.low), spot: rgb(&look.spot).unwrap_or(own.spot), dark: rgb(&look.dark).unwrap_or(own.dark), tint: rgb(&look.say).filter(|_| look.tinted) }
}

fn tailscale(s: &Dome, here: &Here) -> Shader {
    let (tail, high) = (&s.live.data.tailscale, s.live.data.settings.icon_size);
    let dot = (high * 0.24).round().max(2.0);
    let gap = ((high - 3.0 * dot) / 2.0).floor().max(1.0);
    let waving = tail.busy || tail.state == "starting";
    let sign = |on: bool| if on { 1.0 } else { 0.0 };
    let dots = Shader::new(effect::DOTS).color(color::TEXT).color(color::DIM).values([dot, gap, sign(waving), sign(tail.state == "running")]).square(size::ICON).key("tailscale dots");
    if waving && !here.covered { dots.beat(motion::WAVE) } else { dots.values([0.0; 4]) }
}

fn workspaces(s: &Dome, here: &Here) -> Node<Dome> {
    let (work, set) = (&s.live.data.workspaces, &s.live.data.settings);
    let ink = here.pick(color::TEXT);
    let mut at = 0.0_f32;
    Box::row().gap(space::WORKSPACE_GAP).key("workspaces").children(work.ids.iter().map(|&id| {
        let version = work.versions.get(id).copied().unwrap_or(1).max(1);
        let versioned = version > 1;
        let marked = versioned || work.focused_slot == id as i64;
        let (power, lobes, scallop) = SHAPES.get(version - 1).copied().unwrap_or(SHAPES[0]);
        let wide = id.to_string().len() as f32 * step(set.font_size);
        let from = at.round();
        at += wide + 8.0 + set.workspace_spacing;
        let more = at.round() - from - set.workspace_spacing > (wide + 8.0).floor();
        let own = match (id > 9, more) { (false, false) => size::WORKSPACE, (false, true) => size::WORKSPACE_MORE, (true, false) => size::WORKSPACE_WIDE, (true, true) => size::WORKSPACE_WIDE_MORE };
        let tall = high(set.font_size);
        let pad = if versioned { [8.0, 6.0] } else { [4.0, 2.0] };
        let rest = [if versioned { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0];
        let steps = if versioned { vec![([0.0; 4], motion::MORPH_OUT), (rest, motion::MORPH)] } else { vec![(rest, motion::MORPH)] };
        let figure = Shader::new(effect::FIGURE).color(ink).values([wide / 2.0 + pad[0], tall / 2.0 + pad[1], lobes.unwrap_or(set.figure_lobes), scallop.unwrap_or(set.figure_scallop)])
            .play(version as u64, steps).eased([power, 0.0, 0.0, 0.0], motion::SETTLE)
            .width(size::FIGURE_WIDE).height(size::FIGURE_HIGH).key(format!("figure {id}")).hidden(!marked);
        let digit = Text::new(id.to_string()).style(text::VALUE).within(size::DIGIT).plain_edges().color(if marked { here.turned() } else { ink }).key(format!("digit {id}"));
        Press::bare(format!("Workspace {id}"), Box::layers().width(own).height(size::DIGIT).child(Box::row().fill()).child(figure).child(Box::row().fill().pad_left(space::WORKSPACE_PAD).across(Place::End).child(digit))).reach(space::REACH).key(format!("workspace {id}"))
            .on_press(move |s: &mut Dome, _| s.link.command("workspaces", json!({ "focus": id })))
    })).into()
}

fn tray(s: &Dome, here: &Here) -> Node<Dome> {
    let ink = here.pick(color::TEXT);
    let open = s.tray.open;
    let arrow = Box::row().center().width(size::TRAY_GROUP).height(size::DIGIT).child(Icon::glyph(s.live.data.settings.icon_chevron.as_str()).size(size::CHEVRON).color(ink).motion(here.fade).turned(open).key("tray arrow"));
    let items = s.live.data.tray.iter().filter(|_| open).map(|t| tray_item(s, t, ink, here));
    Box::row().gap(space::TRAY_GAP).key("tray").child(Press::bare("Tray", arrow).reach(space::REACH).key("tray open").on_press(tray::turn)).children(items).into()
}

fn tray_item(s: &Dome, t: &TrayItem, ink: Color, here: &Here) -> Press<Dome> {
    let picture = s.picture(&t.picture).map(|p| Image::new(&p).square(size::TRAY));
    let drawn: Node<Dome> = match picture {
        Some(p) if t.picture.contains("-symbolic") => Shader::over::<Dome>(effect::TINT, p).eased_color(ink, here.fade).square(size::TRAY).key(format!("tray ink {}", t.key)).into(),
        p => p.into(),
    };
    let send = |button: i32, menu: bool| { let t = t.clone(); move |s: &mut Dome, act: &mut kit::Act<'_>| tray::use_item(s, &t, button, menu, act) };
    let item = Press::bare(if t.title.is_empty() { &t.id } else { &t.title }.clone(), Box::row().center().across(Place::Middle).width(size::TRAY).height(size::DIGIT).child(drawn)).reach(space::REACH).key(format!("tray {}", t.key))
        .on_press(send(0, t.item_is_menu)).on_middle(send(1, false)).on_right(send(0, true));
    if t.key == s.tray.key { item.anchors(&tray::MENU) } else { item }
}
