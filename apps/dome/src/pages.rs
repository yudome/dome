use crate::{Device, Dome, Lupa, Step, look::*, screen::MODES, view::{BAR, PART, faint, line, parts, segments}};
use dome_remote::rights::{Preset, Right};
use rune::{Color, El, ScrollSpec, TextEdit, Tx, col, el, row, text_input};
use serde_json::json;

const SIDE: f32 = 224.0;
const RAIL: f32 = 80.0;
const WIDE: f32 = 760.0;
const LIGHTS: f32 = 80.0;
pub const RED: u32 = 0xb3261e;

const PRESETS: [(Preset, &str); 4] = [(Preset::Stats, "Stats"), (Preset::View, "View"), (Preset::Terminal, "Terminal"), (Preset::Full, "Full")];

fn named(r: Right) -> &'static str {
    match r {
        Right::Resources => "Resources and alerts", Right::Screen => "See the screen", Right::Sound => "Hear the sound", Right::Input => "Mouse and keyboard", Right::Hide => "Hide my screen",
        Right::Clipboard => "Clipboard", Right::Terminal => "Terminal", Right::ReadFiles => "Read files", Right::ChangeFiles => "Change files", Right::EndProcesses => "End processes",
        Right::Power => "Power", Right::Lupa => "Talk to Lupa", Right::Answer => "Answer Lupa's questions",
    }
}

pub fn side(s: &Dome, w: f32) -> f32 { if s.pcs.len() < 2 && s.step != Step::Ready { 0.0 } else if w >= WIDE { SIDE } else { RAIL } }

fn state(p: &Lupa) -> &'static str {
    match p.step {
        Step::Link => "Not paired yet",
        Step::Joining => "Pairing",
        _ if p.seeking => "Looking for it",
        _ if p.down => "Can't be reached",
        _ if p.own => "This computer",
        _ if p.slow => "Slow connection",
        _ => "Connected",
    }
}

pub fn sidebar(s: &Dome, k: &Look, wide: f32) -> El {
    let mut all = col().key("computers").role("navigation").label("Computers").w(wide).h_full().px(GAP).pb(PAD).gap(4.0).fill(k.ink.alpha(0.05)).child(el().w_full().h(BAR).window_drag());
    for (i, p) in s.pcs.iter().enumerate() {
        let name = p.pc.as_ref().map_or("New computer", |pc| &pc.name);
        let off = p.down && !p.seeking;
        let mut r = row().key(format!("pc-{i}")).role("button").label(format!("{name}, {}", state(p))).w_full().px(GAP).py(GAP).gap(GAP).center_y().radius(PAD).focusable(true).focus_ring(2.0, 2.0, k.spot).hover(k.ink.alpha(0.08)).press(k.ink.alpha(0.12))
            .child(icon(COMPUTER, k.ink));
        r = if wide < SIDE { r.justify_center() } else { r.child(col().grow(1.0).min_w(0.0).child(words(name, SMALL, k.ink).truncate()).child(words(state(p), SMALL, k.ink.alpha(if off { 0.5 } else { 0.74 })).truncate())) };
        if i == s.at { r = r.fill(k.ink.alpha(0.12)) }
        all = all.child(r.on_press(move |s: &mut Dome| s.choose_pc(i)));
    }
    all.child(el().grow(1.0)).child(quiet("add", if wide < SIDE { "Add" } else { "Add a computer" }, k.ink, k).label("Add a computer").on_press(|s: &mut Dome| s.add_pc()))
}

pub fn bar(s: &Dome, k: &Look, beside: bool, w: f32) -> El {
    let mut b = row().key("bar").w_full().h(BAR).absolute(0.0, 0.0).center().window_drag();
    if !beside { b = b.pl(LIGHTS) }
    let all = s.pages();
    if all.len() < 2 { return b }
    let on = all.iter().position(|p| p.0 == s.page()).unwrap_or(0);
    b.child(row().radius(PAD).fill(k.field).child(parts("page", "Page", all.iter().map(|p| p.1).collect(), on, PART.min((w - GAP * 2.0) / all.len() as f32), k, |s, i| if let Some(p) = s.pages().get(i) { s.page = p.0 })))
}

pub fn card(key: &str, k: &Look) -> El { col().key(key.to_string()).w_full().padding(PAD).gap(PAD).radius(20.0).fill(k.field) }

fn switch(key: &str, label: &str, on: bool, k: &Look) -> El {
    row().key(key.to_string()).role("switch").label(label).a11y_selected(on).size(48.0, 32.0).padding(4.0).radius(PAD).center_y().focusable(true).focus_ring(2.0, 2.0, k.spot).fill(if on { k.spot } else { k.on.alpha(0.16) })
        .child(el().size(24.0, 24.0).radius(12.0).fill(Color::WHITE).ml(if on { PAD } else { 0.0 }))
}

pub fn ago(at: u64) -> String {
    let past = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs()).saturating_sub(at);
    let (n, unit) = match past { 0..60 => return "just now".into(), 60..3600 => (past / 60, "minute"), 3600..86400 => (past / 3600, "hour"), _ => (past / 86400, "day") };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

fn device(s: &Dome, k: &Look, d: &Device) -> El {
    let here = s.remote.sessions.iter().any(|x| x.id == d.id);
    let (open, sure) = (s.opened.as_deref() == Some(&d.id), s.sure_pc.as_deref() == Some(&d.id));
    let at = PRESETS.iter().position(|p| p.0.name() == d.preset);
    let note = format!("{}{}", at.map_or("Custom rights", |i| ["Stats only", "View only", "Stats and terminal", "Full control"][i]), if here { ", connected now".into() } else if d.seen > 0 { format!(", last here {}", ago(d.seen)) } else { String::new() });
    let (one, two) = (d.id.clone(), d.id.clone());
    let remove = if sure { button(&format!("remove-{}", d.id), "Remove it?", Color::srgb(RED), Color::WHITE, k) } else { quiet(&format!("remove-{}", d.id), "Remove", k.on, k) }
        .on_press(move |s: &mut Dome| if s.sure_pc.as_ref() == Some(&one) { s.change("remote.remove", json!({"id": one})) } else { s.sure_pc = Some(one.clone()) });
    let rights = quiet(&format!("rights-{}", d.id), if open { "Done" } else { "Rights" }, k.on, k).on_press(move |s: &mut Dome| s.opened = if open { None } else { Some(two.clone()) });
    let mut c = col().key(format!("device-{}", d.id)).w_full().gap(GAP).child(line(&d.name, &note, k, Some(row().gap(GAP).child(rights).child(remove))));
    if !open { return c }
    let mut keys = row().gap(GAP).flex_wrap();
    for (i, (p, name)) in PRESETS.into_iter().enumerate() {
        let id = d.id.clone();
        let key = format!("preset-{}", p.name());
        keys = keys.child(if at == Some(i) { full(&key, name, k.on, k.field, k) } else { quiet(&key, name, k.on, k) }.on_press(move |s: &mut Dome| s.change("remote.rights", json!({"id": id, "rights": [p.name()]}))));
    }
    c = c.child(keys);
    for r in Right::ALL {
        let (on, id) = (d.may.has(r), d.id.clone());
        let name = serde_json::to_value(r).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        let word = format!("{}{name}", if on { "-" } else { "+" });
        c = c.child(line(named(r), "", k, Some(switch(&format!("right-{name}"), named(r), on, k).on_press(move |s: &mut Dome| s.change("remote.rights", json!({"id": id, "rights": [word]}))))));
    }
    c.child(faint("Mouse and keyboard, terminal, changing files or answering Lupa each allow almost anything on this computer. They are not a wall between a guest and your account.", k))
}

fn own(s: &Dome, k: &Look) -> Vec<El> {
    let r = &s.remote;
    let note = match r.state.as_str() { "on" => "Paired computers can reach this one. It doesn't go to sleep.", "starting" => "Starting", "offline" => "No connection to the internet", "failed" => r.trouble.as_str(), _ => "No other computer can connect." };
    let on = r.on;
    let mut out = vec![card("remote", k).child(line("Remote access", note, k, Some(switch("remote-on", "Remote access", on, k).on_press(move |s: &mut Dome| s.change("remote.set", json!({"on": !on}))))))];
    if on {
        let make = quiet("make-link", if r.link.is_some() { "New link" } else { "Make a link" }, k.on, k).on_press(|s: &mut Dome| s.change("remote.link", json!({})));
        let mut c = card("link", k).child(line("Pair a computer", "The link works once, for 5 minutes. A new computer can only look.", k, Some(make)));
        if let Some(p) = &r.link { c = c.child(row().w_full().gap(PAD).center_y().child(words(p.link.as_str(), SMALL, k.on).wrap_anywhere().selectable(true).grow(1.0).min_w(0.0)).child(quiet("copy-link", "Copy", k.on, k).on_press(|s: &mut Dome, tx: &mut Tx| if let Some(p) = &s.remote.link { tx.copy(p.link.as_str()) }))) }
        out.push(c);
    }
    if on {
        let relay = &r.relay;
        let own = if relay.is_empty() { "The free iroh relays help two computers find each other. They see who connects to whom, never what is sent." } else { relay.as_str() };
        let mut c = card("relay", k);
        c = match &s.relay {
            None => { let now = relay.clone(); c.child(line("Relay", own, k, Some(quiet("relay-edit", "Use my own", k.on, k).on_press(move |s: &mut Dome| s.relay = Some(TextEdit::new(&now)))))) }
            Some(t) => c.child(line("Relay", "The address of your own iroh relay. Leave it empty for the free ones.", k, None)).child(row().w_full().gap(GAP)
                .child(row().h(32.0).px(PAD).radius(PAD).fill(k.on.alpha(0.10)).center_y().grow(1.0).min_w(0.0).child(text_input(t, SMALL).key("relay-text").label("Relay address").placeholder("https://", k.on.alpha(0.72)).color(k.on).grow(1.0).min_w(0.0).on_edit(|s: &mut Dome| s.relay.get_or_insert_default()).on_submit(|s: &mut Dome, _: &mut Tx| s.keep_relay())))
                .child(full("relay-save", "Save", k.on, k.field, k).on_press(|s: &mut Dome| s.keep_relay()))),
        };
        out.push(c);
    }
    let mut c = card("devices", k).child(words("Paired computers", TITLE, k.on));
    if r.devices.is_empty() { c = c.child(faint("None yet.", k)) }
    for d in &r.devices { c = c.child(device(s, k, d)) }
    out.push(c);
    let mut c = card("alerts", k).child(line("Alerts", "Computers that may see the resources are told about these while Dome runs there.", k, None));
    if s.problems.is_empty() { c = c.child(faint("Nothing is wrong.", k)) }
    for p in &s.problems { c = c.child(row().w_full().gap(PAD).child(words(p.text.as_str(), SMALL, k.on).wrap().grow(1.0).min_w(0.0)).child(words(ago(p.at / 1000), SMALL, k.on.alpha(0.74)))) }
    out.push(c);
    let mut c = card("log", k).child(line("What happened here", "Connections, changed rights, power and ended processes. Never what was typed or seen.", k, Some(quiet("log-show", if s.log.is_some() { "Close" } else { "Show" }, k.on, k).on_press(|s: &mut Dome| s.show_log()))));
    if let Some(all) = &s.log {
        if all.is_empty() { c = c.child(faint("Nothing yet.", k)) }
        for n in all.iter().rev().take(100) { c = c.child(row().w_full().gap(PAD).child(words(format!("{} {}", n.who, n.what), SMALL, k.on).truncate().grow(1.0).min_w(0.0)).child(words(ago(n.at), SMALL, k.on.alpha(0.74)))) }
    }
    out.push(c);
    out
}

fn guest(s: &Dome, k: &Look) -> Vec<El> {
    let name = s.pc.as_ref().map_or("", |p| &p.name);
    let may: Vec<_> = Right::ALL.into_iter().filter(|r| s.rights.has(*r)).map(named).collect();
    let v = &s.screen;
    let mut here = vec![];
    if s.rights.has(Right::Screen) { here.push(line("Picture", "Fast suits most work. Sharp has more detail, Smooth has more pictures a second.", k, Some(segments("mode", "Picture", MODES.iter().map(|m| m.0).collect(), v.mode.unwrap_or(1), k, Dome::choose_mode)))) }
    if s.rights.has(Right::Sound) { let on = !v.mute; here.push(line("Sound", "Play its sound here while you watch its screen.", k, Some(switch("sound-on", "Sound", on, k).on_press(move |s: &mut Dome| s.choose_sound(!on))))) }
    if s.rights.has(Right::Clipboard) { let on = v.clip; here.push(line("Clipboard", "Share what you copy, both ways, with this computer only. Off again after a restart.", k, Some(switch("clipboard-on", "Clipboard", on, k).on_press(move |s: &mut Dome| s.choose_clip(!on))))) }
    if s.rights.has(Right::Input) && cfg!(target_os = "macos") { here.push(line("Command key", "What the Command key is on that computer.", k, Some(segments("command", "The Command key is", vec!["⌘ is Ctrl", "⌘ is Super"], v.hands.command as usize, k, Dome::choose_command)))) }
    let mut out = vec![
        card("computer", k).child(line(name, state(s), k, Some(quiet("leave", "Disconnect", k.on, k).on_press(|s: &mut Dome| s.leave())))),
        card("may", k).child(words("What you may do here", TITLE, k.on)).child(faint(if may.is_empty() { "Nothing.".into() } else { may.join(", ") }, k)).child(faint("Only that computer can change this, in its own settings.", k)),
    ];
    if !here.is_empty() { out.insert(1, here.into_iter().fold(card("choices", k), El::child)) }
    out
}

pub fn settings(s: &Dome, k: &Look) -> El {
    let all = if s.own { own(s, k) } else { guest(s, k) };
    let mut all = all;
    if !s.chat.error.is_empty() { all.push(words(s.chat.error.as_str(), SMALL, k.ink).wrap()) }
    scrolled("settings", all)
}

pub fn scrolled(key: &str, all: Vec<El>) -> El {
    let list = all.into_iter().fold(col().w_full().max_w(COLUMN).gap(PAD), El::child);
    col().key(key.to_string()).w_full().h_full().items_center().px(PAD).pt(BAR + PAD).pb(SPACE).scroll(ScrollSpec { stick_bottom: false }).child(list)
}
