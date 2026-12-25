use crate::{Dome, color, data::{Network, Settings, Wifi}, effect, motion, panel::{self, Tone}, size, space, text};
use kit::{Act, Box, Drawer, Field, Icon, Input, Key, Node, Part, Picture, Place, Popup, Scroll, Secret, Shader, Stand, Stroke, Text, Ui};
use source::{Value, json};

pub const NETWORK: Popup<Dome> = panel::popup("network", network, size::NETWORK).stands(|s, screen, _| if panel::covered(s, screen) { Stand::Screen(None, panel::free(s).1) } else { Stand::End })
    .on_key(keys).on_show(|s, on, _| { s.net = Net { tested: testing(&s.live.data.network), asked: std::mem::take(&mut s.net.asked), ..Net::default() }; if on { tell(s, json!({ "scan": true })) } });

const DOTS: usize = 4;

#[derive(Clone, Debug, PartialEq)]
enum Stop { Lan, Wifi, Ssid(String), Others, Dns, Run }

#[derive(Default)]
pub struct Net { at: Option<Stop>, typing: bool, dns: Field, word: Secret, target: String, asked: String, list: bool, others: bool, tested: bool, over: bool, hot: bool }

fn tell(s: &Dome, body: Value) { s.link.command("network", body) }

fn testing(n: &Network) -> bool { !n.speed.stage.is_empty() }

pub fn changed(s: &mut Dome) {
    let n = &s.live.data.network;
    s.net.tested |= testing(n);
    if s.net.asked != n.wifi_ask {
        s.net.asked = n.wifi_ask.clone();
        if !n.wifi_ask.is_empty() { (s.net.target, s.net.list, s.net.others) = (n.wifi_ask.clone(), true, true) }
    }
    if s.net.at.as_ref().is_some_and(|at| !stops(s).contains(at)) { s.net.at = None }
}

pub fn test(s: &Dome) { tell(s, if testing(&s.live.data.network) { json!({ "speedCancel": true }) } else { json!({ "speed": true }) }) }

fn others(s: &Dome) -> bool { s.net.others || s.live.data.network.wifi_known.is_empty() }

fn has_dns(n: &Network) -> bool { !n.dns.is_empty() || !n.dns_error.is_empty() }

fn stops(s: &Dome) -> Vec<Stop> {
    let n = &s.live.data.network;
    let mut all = vec![];
    if n.has_wifi {
        if n.ethernet.is_some() { all.push(Stop::Lan) }
        all.push(Stop::Wifi);
        if n.radio != Some(false) && s.net.list {
            all.extend(n.wifi_known.iter().map(|w| Stop::Ssid(w.ssid.clone())));
            if !n.wifi_other.is_empty() && !n.wifi_known.is_empty() { all.push(Stop::Others) }
            if others(s) { all.extend(n.wifi_other.iter().map(|w| Stop::Ssid(w.ssid.clone()))) }
        }
    }
    if has_dns(n) { all.push(Stop::Dns) }
    all.push(Stop::Run);
    all
}

fn go(s: &mut Dome, by: isize) {
    let all = stops(s);
    let at = s.net.at.as_ref().and_then(|at| all.iter().position(|x| x == at));
    s.net.at = Some(all[at.map_or(0, |at| at.saturating_add_signed(by).min(all.len() - 1))].clone());
}

fn take(s: &mut Dome, stop: &Stop) {
    match stop {
        Stop::Lan => tell(s, json!({ "use": { "kind": "ethernet" } })),
        Stop::Wifi => {
            let n = &s.live.data.network;
            if n.wifi_adapter.as_ref().is_some_and(|a| a.connected && !a.active) { tell(s, json!({ "use": { "kind": "wifi" } })) }
            if n.radio != Some(false) { s.net.list = !s.net.list }
        }
        Stop::Ssid(name) => tell(s, json!({ "connect": { "ssid": name, "password": "" } })),
        Stop::Others => s.net.others = !s.net.others,
        Stop::Dns => {
            s.net.at = Some(Stop::Dns);
            s.net.typing = true;
            s.net.dns = Field::new(&s.live.data.network.dns);
            s.net.dns.select_all();
            tell(s, json!({ "dns": { "action": "show", "server": "" } }));
        }
        Stop::Run => test(s),
    }
}

fn keys(s: &mut Dome, k: &Stroke, _: &mut Act) -> bool {
    let letter = match &k.key { Key::Text(t) => t.as_str(), _ => "" };
    if !letter.is_empty() && letter == s.live.data.settings.network_speed_cancel_key && testing(&s.live.data.network) { test(s); return true }
    match (&k.key, letter) {
        (Key::Up, _) | (_, "k") => go(s, -1),
        (Key::Down, _) | (_, "j") => go(s, 1),
        (Key::Left, _) | (_, "h") => if s.net.at == Some(Stop::Wifi) { radio(s, 0) },
        (Key::Right, _) | (_, "l") => if s.net.at == Some(Stop::Wifi) { radio(s, 1) },
        (Key::Enter, _) | (_, " ") => if let Some(at) = s.net.at.clone() { take(s, &at) },
        _ => return false,
    }
    true
}

fn radio(s: &mut Dome, on: usize) { tell(s, json!({ "radio": { "on": on == 1 } })) }

pub fn bars(set: &Settings, bars: u8) -> &str { match bars { 0 | 1 => &set.icon_wifi1, 2 => &set.icon_wifi2, 3 => &set.icon_wifi3, _ => &set.icon_wifi4 } }

fn stop(s: &Dome, stop: Stop, name: &str, glyph: &str, tone: Tone, tail: impl IntoIterator<Item = Node<Dome>>) -> Node<Dome> {
    panel::row(name, glyph, Tone { picked: tone.picked || s.net.at.as_ref() == Some(&stop), ..tone }, tail).key(format!("stop {stop:?}")).on_press(move |s: &mut Dome, _| take(s, &stop)).into()
}

fn wifi(s: &Dome, w: &Wifi) -> Vec<Node<Dome>> {
    let (n, set) = (&s.live.data.network, &s.live.data.settings);
    let asks = !s.net.target.is_empty() && s.net.target == w.ssid;
    let tail: Option<Node<Dome>> = if n.wifi_pending == w.ssid { Some(panel::label(set.network_wifi_connecting.as_str()).into()) } else {
        w.locked.then(|| Box::row().center().square(size::LEAD).child(Icon::glyph(set.icon_lock.as_str()).size(size::GLYPH)).into())
    };
    let mut all = vec![stop(s, Stop::Ssid(w.ssid.clone()), &w.ssid, bars(set, w.bars), Tone { picked: asks, on: w.in_use, ..Tone::default() }, tail)];
    if !asks { return all }
    let close = |s: &mut Dome| { s.net.target.clear(); s.net.word.clear() };
    let input = Input::secret("Password", &s.net.word, |s: &mut Dome| &mut s.net.word).bare().style(text::LABEL).hint(set.network_password_hint.as_str()).focused()
        .on_key(move |s: &mut Dome, k, _| { let mine = *k == Key::Escape; if mine { close(s) } mine })
        .on_submit(move |s: &mut Dome, _| {
            let word = s.net.word.read(str::to_string);
            tell(s, json!({ "connect": { "ssid": s.net.target, "password": word } }));
            close(s);
        });
    all.push(Box::row().fill_width().height(size::BAND).pad_x(space::ROW_INSET).gap(space::LIST_GAP).color(color::SURFACE).child(Box::row().center().square(size::LEAD).child(Icon::glyph(set.icon_lock.as_str()).size(size::AWAKE_ICON))).child(input.grow()).into());
    if !n.wifi_error.is_empty() { all.push(panel::label(n.wifi_error.as_str()).lines(2).into()) }
    all
}

fn links(s: &Dome) -> Box<Dome> {
    let (n, set) = (&s.live.data.network, &s.live.data.settings);
    let on = n.radio != Some(false);
    let lan = n.ethernet.as_ref().map(|a| {
        let name = if a.connected && !a.connection.is_empty() { &a.connection } else { &set.network_ethernet_label };
        stop(s, Stop::Lan, name, &set.icon_ethernet, Tone { on: a.active, dim: !a.connected, ..Tone::default() }, None)
    });
    let a = n.wifi_adapter.as_ref();
    let linked = a.is_some_and(|a| a.connected);
    let name = match a { _ if !on => &set.network_wifi_off, Some(a) if a.connected => if a.connection.is_empty() { &set.network_wifi_label } else { &a.connection }, _ => &set.network_wifi_idle };
    let glyph = if on { bars(set, if n.wifi_bars > 0 { n.wifi_bars } else { 4 }) } else { &set.icon_wifi_off };
    let arrow = on.then(|| panel::chip("Networks", if s.net.list { &set.icon_up } else { &set.icon_down }, s.net.list, s.net.over).on_hover(|s: &mut Dome, on, _| s.net.over = on).on_press(|s: &mut Dome, _| s.net.list = !s.net.list).into());
    let switch = panel::pill(s, "radio", &[(&set.icon_wifi_off, "Off"), (&set.icon_wifi4, "On")], usize::from(on), radio).into();
    let wire = stop(s, Stop::Wifi, name, glyph, Tone { on: a.is_some_and(|a| a.active), dim: !on || !linked, ..Tone::default() }, arrow.into_iter().chain([switch]));
    let more = (!n.wifi_other.is_empty() && !n.wifi_known.is_empty()).then(|| stop(s, Stop::Others, &set.network_other_label, if s.net.others { &set.icon_up } else { &set.icon_down }, Tone::default(), None));
    let rest: &[Wifi] = if others(s) { &n.wifi_other } else { &[] };
    let all = Box::column().gap(space::NET_ROW).children(n.wifi_known.iter().flat_map(|w| wifi(s, w))).children(more).children(rest.iter().flat_map(|w| wifi(s, w)));
    let list = Drawer::new(on && s.net.list, Box::column().pad_y(space::ROW_INSET).color(color::RAISED).child(Scroll::down(all).key("networks"))).most(size::NET_LIST).motion(motion::SETTLE_ON).key("wifi list").shown();
    Box::column().gap(space::NET_ROW).children(lan).child(wire).children(list)
}

pub fn waves(set: &Settings, n: &Network) -> Option<Picture> {
    let columns = n.graph.up.len().max(n.graph.down.len()).min((set.network_tooltip_width / pitch(set)).ceil() as usize);
    let mut all = vec![0; columns * 2 * DOTS * 4];
    let mut lit = |column: usize, row: usize| all[(row * columns + column) * 4..][..4].copy_from_slice(&[255; 4]);
    for (i, v) in n.graph.up.iter().take(columns).enumerate() { for row in 0..(*v as usize).min(DOTS) { lit(i, row) } }
    for (i, v) in n.graph.down.iter().take(columns).enumerate() { for row in 0..(*v as usize).min(DOTS) { lit(i, 2 * DOTS - 1 - row) } }
    Picture::from_rgba(columns as u32, 2 * DOTS as u32, all).ok()
}

fn pitch(set: &Settings) -> f32 { (set.network_graph_height / (2 * DOTS) as f32).max(1.0) }

fn gauge(s: &Dome) -> Box<Dome> {
    let (n, set) = (&s.live.data.network.speed, &s.live.data.settings);
    let runs = !n.stage.is_empty();
    let value = if runs { n.live } else if s.net.tested { n.down } else { 0.0 };
    let words = if (runs || s.net.tested) && !n.text.is_empty() { n.text.as_str() } else { "0" };
    let share = if n.ceiling > 0.0 { (value / n.ceiling).clamp(0.0, 1.0) } else { 0.0 };
    let ring = Shader::new(effect::GAUGE).color(color::TEXT).color(color::TRACK).values([set.speed_ring_segs, set.speed_ring_width, set.speed_ring_gap, f32::from(u8::from(value > 0.0))]).values([set.speed_needle_base, set.speed_needle_len, set.speed_needle_width, 0.0]).eased([share, 0.0, 0.0, 0.0], motion::NEEDLE).fill().key("gauge");
    let read = Box::column().fill().center().gap(space::SPEED).child(Box::row().center().height(size::SPEED).child(Text::new(words).style(text::SPEED))).child(Box::row().center().height(size::UNIT_WORD).child(Text::new(set.network_speed_unit.as_str()).style(text::CAPTION)));
    let way = match n.stage.as_str() { "down" => Some("\u{2193}"), "up" => Some("\u{2191}"), _ => None };
    let sign = Box::row().fill().along(Place::Start).across(Place::Start).children(way.map(|w| Box::row().height(size::SPEED_ARROW).child(Text::new(w).style(text::SPEED_ARROW))));
    Box::layers().square(size::GAUGE).child(Box::row().fill().child(ring)).child(read).child(sign)
}

fn dns(s: &Dome) -> Node<Dome> {
    let n = &s.live.data.network;
    let live = s.net.typing || n.dns_pending;
    let line = Box::row().fill_width().height(size::LABEL).gap(space::DNS).child(panel::label("dns"));
    if live {
        let send = |s: &mut Dome| { s.net.typing = false; tell(s, json!({ "dns": { "action": "set", "server": s.net.dns.text() } })) };
        let mut input = Input::new("DNS", &s.net.dns, |s: &mut Dome| &mut s.net.dns).bare().style(text::LABEL).across(Place::End)
            .on_key(|s: &mut Dome, k, _| { let mine = *k == Key::Escape; s.net.typing &= !mine; mine }).on_submit(move |s: &mut Dome, _| send(s));
        if s.net.typing { input = input.focused() }
        return line.child(input.grow()).into()
    }
    let words = if n.dns_error.is_empty() { &n.dns } else { &n.dns_error };
    panel::spot("dns", line, words, s.net.at == Some(Stop::Dns) || s.net.hot).on_hover(|s: &mut Dome, on, _| s.net.hot = on).on_press(|s: &mut Dome, _| take(s, &Stop::Dns)).into()
}

fn network(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let (n, set) = (&s.live.data.network, &s.live.data.settings);
    let rule = || Box::row().fill_width().height(size::UNIT).color(color::DIM);
    let rates = Box::row().height(size::LABEL).gap(space::RATES).child(panel::label(format!("\u{2193} {}", n.down_text))).child(panel::label(format!("\u{2191} {}", n.up_text)));
    let (pitch, dot) = (pitch(set), (pitch(set) * 0.6).round().max(1.0));
    let spare = ((pitch - dot) / 2.0).round();
    let graph = s.waves.as_ref().map(|p| Shader::new(effect::GRAPH).color(color::TEXT).color(color::CLEAR).values([dot, pitch, 2.0 * DOTS as f32, 0.0]).values([spare, 2.0 * set.network_graph_height, spare, 0.0]).picture(p).fill().key("waves"));
    let details = n.details.iter().map(|d| Box::row().fill_width().height(size::LABEL).gap(space::DNS).child(panel::label(d.label.as_str())).child(panel::value(if d.text.is_empty() { &set.network_wired_nothing } else { &d.text }.as_str()).grow()));
    let words = match n.speed.stage.as_str() {
        "down" => set.network_speed_testing_down.clone(),
        "" if s.net.tested && n.speed.down > 0.0 => format!("\u{2193} {}  \u{2191} {}", n.speed.down_text, n.speed.up_text),
        "" => set.network_speed_none.clone(),
        _ => set.network_speed_testing_up.clone(),
    };
    let run = panel::button("Speed test", &words, s.net.at == Some(Stop::Run)).on_press(|s: &mut Dome, _| test(s));
    let page = Box::column().gap(space::VIZ).children(n.has_wifi.then(|| links(s))).children(n.has_wifi.then(rule)).child(rates).child(Box::row().fill_width().height(size::WAVES).children(graph)).child(rule())
        .children(details).children(has_dns(n).then(|| dns(s))).child(Box::row().fill_width().center().child(gauge(s))).child(Box::row().fill_width().center().child(run));
    panel::page(&set.network_title, "", "").child(panel::inset(page)).into()
}
