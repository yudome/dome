use crate::{Dome, color, data::Peer, panel, size, space, text};
use kit::{Act, Box, Icon, Image, Node, Part, Place, Popup, Radius, Size, Text, Ui, radius};
use source::{Value, json};
use std::time::Duration;

pub const TAILSCALE: Popup<Dome> = panel::popup("tailscale", tailscale, size::TAIL).stands(panel::last).on_show(|s, on, _| if on { s.tail = Tail { times: s.tail.times, ..Tail::default() } });

const NAME: &str = "Tailscale";
const HIDDEN: &str = "\u{2022}\u{2022}\u{2022}\u{2022}";
const ROUND: Radius = radius::ROUND;

#[derive(Default)]
pub struct Tail { shown: bool, copied: String, times: u32 }

fn tell(s: &Dome, body: Value) { s.link.command("tailscale", body) }

fn copy(s: &mut Dome, ip: &str) {
    if ip.is_empty() { return }
    tell(s, json!({ "copy": ip }));
    s.tail.copied = ip.into();
    s.tail.times += 1;
    let times = s.tail.times;
    s.far.after(Duration::from_millis(s.live.data.settings.confirm_ms), move |s, _| if s.tail.times == times { s.tail.copied.clear() });
}

fn peer(s: &Dome, p: &Peer) -> Node<Dome> {
    let set = &s.live.data.settings;
    let name = if p.name.is_empty() { &p.ip } else { &p.name };
    let copied = !p.ip.is_empty() && s.tail.copied == p.ip;
    let words = if copied { "copied" } else if s.tail.shown { p.ip.as_str() } else { HIDDEN };
    let room = if s.tail.shown { size::IP } else if copied { size::COPIED } else { size::MASK };
    let dot = Box::row().center().square(size::LEAD).child(Box::row().square(size::PEER).radius(ROUND).color(if p.online { color::ONLINE } else { color::DIM }));
    let own = p.own.then(|| Icon::glyph(set.icon_monitor.as_str()).size(size::OWN).color(color::MUTED));
    let who = Box::row().grow().gap(space::PAIR).child(panel::label(name.as_str()).color(if p.online { color::TEXT } else { color::MUTED }).shrink()).children(own);
    let ip = p.ip.clone();
    panel::stripe(name, false, Box::row().fill_width().child(dot).child(who).child(panel::value(words).width(room))).key(format!("peer {} {}", p.name, p.ip)).on_press(move |s: &mut Dome, _| copy(s, &ip)).into()
}

fn profile(s: &Dome) -> Box<Dome> {
    let (t, set) = (&s.live.data.tailscale, &s.live.data.settings);
    let u = &t.user;
    let state = match t.state.as_str() { "running" => "Connected", "starting" => "Starting", "needsLogin" => "Needs login", "stopped" => "Stopped", _ => "Off" };
    let small = |words: &str| Box::row().fill_width().height(size::CAPTION).child(Text::new(words).style(text::CAPTION).color(color::MUTED));
    let known = !(u.name.is_empty() && u.login.is_empty() && u.avatar.is_empty());
    let picture = known.then(|| {
        let inside: Node<Dome> = match s.photo(&u.avatar) { Some(p) => Image::new(&p).cover().square(size::PORTRAIT).into(), None => Icon::glyph(set.icon_user.as_str()).size(size::PORTRAIT_SIGN).into() };
        Box::row().center().square(size::PORTRAIT).color(color::RAISED).child(inside)
    });
    let who = if u.login.is_empty() { &t.tailnet } else { &u.login };
    let names = Box::column().grow().gap(space::MEDIA_LINE).children((!u.name.is_empty()).then(|| Box::row().fill_width().height(size::LABEL).child(panel::label(u.name.as_str())))).children((!who.is_empty()).then(|| small(who))).child(small(state));
    let on = matches!(t.state.as_str(), "running" | "starting");
    let switch = panel::toggle(NAME, on).on_press(move |s: &mut Dome, _: &mut Act| tell(s, if on { json!({ "down": true }) } else { json!({ "up": true }) }));
    Box::row().fill_width().across(Place::Middle).least_height(size::PILL).gap(space::BAR_GAP).children(picture).child(names).child(switch)
}

fn alone(tall: Size, words: Option<&str>, act: Option<(&'static str, fn(&Dome))>) -> Box<Dome> {
    let button = act.map(|(name, f)| panel::primary(name).on_press(move |s: &mut Dome, _| f(s)));
    Box::column().fill_width().height(tall).center().gap(space::HANG).children(words.map(|w| Box::row().height(size::LABEL).child(panel::label(w)))).children(button)
}

fn tailscale(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let (t, set) = (&s.live.data.tailscale, &s.live.data.settings);
    let needs = t.state == "needsLogin";
    let runs = t.service.is_empty() || t.service == "running";
    let login: (&'static str, fn(&Dome)) = ("Log in", |s| tell(s, json!({ "login": true })));
    if !runs {
        let inside = if needs { alone(size::LOGIN_ALL, None, Some(login)) } else if t.service == "missing" { alone(size::LOGIN_ALL, Some("Tailscale is not installed"), None) } else { alone(size::LOGIN_ALL, Some("Tailscale is not running"), Some(("Start", |s| tell(s, json!({ "service": "start" }))))) };
        return Box::column().pad_y(space::PANEL_PAD).child(inside).into()
    }
    let step = set.font_size * 0.6;
    let room = set.tailscale_panel_width - NAME.len() as f32 * step - set.app_chip_height - set.step_bar_dot * 2.0 - set.gaps_in * 6.0;
    let page = panel::page(NAME, if t.tailnet.chars().count() as f32 * step <= room { &t.tailnet } else { "" }, "");
    if needs { return page.child(alone(size::LOGIN, None, Some(login))).into() }
    let shown = s.tail.shown;
    let (glyph, name) = if shown { (&set.icon_eye_off, "Hide IP addresses") } else { (&set.icon_eye, "Show IP addresses") };
    let eye = panel::sign(name, glyph, size::BAND, size::GLYPH, color::TEXT, true).key("eye").on_press(|s: &mut Dome, _| s.tail.shown = !s.tail.shown);
    let band = (!t.peers.is_empty()).then(|| Box::layers().fill_width().height(size::BAND).child(panel::band("Peers")).child(Box::row().fill().along(Place::End).pad_x(space::EYE).child(eye)));
    page.child(panel::inset(profile(s))).children(band).children((!t.peers.is_empty()).then(|| panel::inset(Box::column().children(t.peers.iter().map(|p| peer(s, p)))))).into()
}
