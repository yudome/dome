use crate::{Dome, alpha, color, data::{Data, Sound}, motion, panel, size, space, text};
use kit::{Act, Box, Icon, Image, Key, Node, Part, Popup, Press, Slider, Stroke, Text, Ui};
use source::json;
use std::time::Duration;

pub const VOLUME: Popup<Dome> = panel::afloat(panel::popup("volume", mixer, size::SOUND)).on_key(keys).on_shift(|s, on, _| s.mixer.smooth = on).on_show(|s, on, _| { s.mixer = Mixer { open: on, heard: s.mixer.heard, ..Mixer::default() }; watch(s, on) });
pub const LEVEL: Popup<Dome> = panel::afloat(panel::popup("level", level, size::SOUND)).beside(&VOLUME).quiet().on_show(|s, on, _| watch(s, on));

const SAME: f32 = 0.004;
const BORN: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Mixer { open: bool, at: Option<usize>, over: Option<i64>, smooth: bool, held: Option<(i64, f32)>, holds: u64, heard: Option<(f32, bool, i64)>, shows: u64 }

fn watch(s: &Dome, on: bool) { s.link.command("audio", json!({ "watch": { "on": on } })) }

fn node(d: &Data, id: i64) -> Option<&Sound> { d.audio.nodes.iter().find(|n| n.id == id) }

struct Rows<'a> { main: Option<&'a Sound>, apps: Vec<&'a Sound>, outs: Vec<&'a Sound> }

fn rows(d: &Data) -> Rows<'_> {
    Rows { main: d.volume(), apps: d.audio.streams.iter().filter_map(|id| node(d, *id)).collect(), outs: d.audio.sinks.iter().filter_map(|sink| node(d, sink.id)).collect() }
}

impl Rows<'_> {
    fn count(&self) -> usize { usize::from(self.main.is_some()) + self.apps.len() + self.outs.len() }
    fn at(&self, at: usize) -> Option<&Sound> { self.main.iter().chain(&self.apps).chain(&self.outs).nth(at).copied() }
}

impl Mixer {
    fn volume(&self, n: &Sound) -> f32 { self.held.filter(|(id, _)| *id == n.id).map_or(n.volume, |(_, v)| v) }
}

pub fn changed(s: &mut Dome, act: &mut Act) {
    let d = &s.live.data;
    if s.mixer.held.is_some_and(|(id, v)| node(d, id).is_none_or(|n| (n.volume - v).abs() < SAME)) { s.mixer.held = None }
    let now = d.volume().map_or((0.0, false, d.audio.tick), |n| (n.volume, n.mute, d.audio.tick));
    let before = s.mixer.heard.replace(now);
    if before.is_none_or(|b| b == now) || s.born.elapsed() < BORN || s.mixer.open { return }
    act.open(&LEVEL);
    s.mixer.shows += 1;
    let shows = s.mixer.shows;
    s.far.after(Duration::from_millis(d.settings.volume_osd_ms), move |s, act| if s.mixer.shows == shows { act.close(&LEVEL) });
}

fn set(s: &mut Dome, id: i64, to: f32) {
    let set = &s.live.data.settings;
    let (to, wait) = (to.clamp(0.0, set.mixer_max_volume), Duration::from_millis(set.mixer_pending_ms));
    let Some(n) = node(&s.live.data, id) else { return };
    if !to.is_finite() || (s.mixer.volume(n) - to).abs() < SAME { return }
    s.mixer.held = Some((id, to));
    s.mixer.holds += 1;
    let holds = s.mixer.holds;
    s.far.after(wait, move |s, _| if s.mixer.holds == holds { s.mixer.held = None });
    s.link.command("audio", json!({ "volume": { "id": id, "level": to } }));
}

fn take(s: &Dome, id: i64) { if node(&s.live.data, id).is_some_and(|n| n.is_sink) { s.link.command("audio", json!({ "default": { "id": id } })) } }

fn keys(s: &mut Dome, k: &Stroke, _: &mut Act) -> bool {
    let all = rows(&s.live.data);
    let (count, at) = (all.count(), s.mixer.at.unwrap_or(0));
    let Some(picked) = all.at(at).map(|n| (n.id, s.mixer.volume(n), n.muted)) else { return false };
    let set_by = &s.live.data.settings;
    let step = if k.shift { set_by.mixer_shift_step } else { set_by.mixer_step };
    let letter = match &k.key { Key::Text(t) => t.as_str(), _ => "" };
    match (&k.key, letter) {
        (Key::Up, _) | (_, "h") => s.mixer.at = Some(s.mixer.at.map_or(0, |at| at.saturating_sub(1))),
        (Key::Down, _) | (_, "l") => s.mixer.at = Some(s.mixer.at.map_or(0, |at| (at + 1).min(count - 1))),
        (Key::Right, _) | (_, "k") => { s.mixer.at = Some(at); set(s, picked.0, picked.1 + step) }
        (Key::Left, _) | (_, "j") => { s.mixer.at = Some(at); set(s, picked.0, picked.1 - step) }
        (_, "m") => s.link.command("audio", json!({ "mute": { "id": picked.0, "muted": !picked.2 } })),
        (Key::Enter, _) => take(s, picked.0),
        _ => return false,
    }
    true
}

fn row(s: &Dome, n: &Sound, at: usize, inside: Box<Dome>) -> Press<Dome> {
    let id = n.id;
    let picked = s.mixer.at == Some(at);
    Press::new(n.description.as_str(), inside.height(size::BAND).pad_x(space::ROW_INSET).gap(space::LIST_GAP).color(if picked { color::PICKED } else { color::CLEAR }))
        .hover_color(if picked { color::PICKED } else { color::HOVER }).held_color(if picked { color::PICKED } else { color::HOVER }).motion(motion::TOGGLE).pointer_only().key(format!("sound {at}"))
        .on_hover(move |s: &mut Dome, on, _| if on { s.mixer.over = Some(id) } else if s.mixer.over == Some(id) { s.mixer.over = None })
        .on_press(move |s: &mut Dome, _| { s.mixer.at = None; take(s, id) })
}

fn fader(s: &Dome, n: &Sound, at: usize) -> Node<Dome> {
    let set_by = &s.live.data.settings;
    let (id, steps, most) = (n.id, set_by.mixer_step_count.max(1), set_by.mixer_max_volume.max(0.01));
    let share = (s.mixer.volume(n) / most).clamp(0.0, 1.0);
    let lit = (share * steps as f32).round() as usize;
    let hot = s.mixer.over == Some(id) || s.mixer.at == Some(at);
    let ink = if n.muted && !hot { color::FAINT } else { color::TEXT };
    let bar: Box<Dome> = if s.mixer.smooth {
        Box::row().fill_width().height(size::FADER).color(color::DIM).child(Box::row().height(size::FADER).width_share(share).color(ink))
    } else {
        Box::row().fill_width().height(size::FADER).gap(space::STEP).children((0..steps).map(|i| Box::row().weight(1.0).height(size::FADER).color(if i < lit { ink } else { color::DIM }).motion(motion::STEP).key(format!("step {id} {i}"))))
    };
    let count = steps as f32;
    let slider = Slider::new(n.description.as_str(), share).face(Box::row().fill().child(bar)).pointer_only()
        .pick(move |at, smooth| if smooth { at } else { ((at * (count - 0.1)).floor().min(count - 1.0) + 1.0) / count })
        .on_change(move |s: &mut Dome, to, _| { s.mixer.at = None; set(s, id, to * most) });
    Box::row().grow().fill_height().pad_right(space::LIST_GAP).child(slider.fill()).into()
}

fn channel(s: &Dome, n: &Sound, at: usize) -> Press<Dome> {
    let set = &s.live.data.settings;
    let picture = if n.is_stream { s.picture(&n.icon) } else { None };
    let icon: Node<Dome> = match picture {
        Some(p) => Image::new(&p).square(size::SOUND_ICON).into(),
        None => Icon::glyph(if n.is_stream { set.icon_app.as_str() } else { set.icon_volume_high.as_str() }).size(size::SOUND_ICON).into(),
    };
    let lead = Box::row().center().square(size::LEAD).alpha(if n.muted { alpha::DISABLED } else { alpha::FULL }).child(icon);
    row(s, n, at, Box::row().child(lead).child(fader(s, n, at)))
}

fn device(s: &Dome, n: &Sound, at: usize) -> Press<Dome> {
    let (back, ink) = if n.is_default { (color::TEXT, color::SURFACE) } else { (color::CLEAR, color::TEXT) };
    let lead = Box::row().center().square(size::LEAD).color(back).child(Icon::glyph(s.live.data.settings.icon_output.as_str()).size(size::GLYPH).color(ink));
    row(s, n, at, Box::row().child(lead).child(Text::new(if n.description.is_empty() { &n.name } else { &n.description }.as_str()).style(text::LABEL).grow()))
}

fn mixer(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let all = rows(&s.live.data);
    let head = |title: &str| Box::row().height(size::LABEL).child(panel::label(title));
    let (first, second) = (usize::from(all.main.is_some()), usize::from(all.main.is_some()) + all.apps.len());
    let mut page = Box::column().pad(space::PANEL_PAD).gap(space::CHANNEL);
    if all.count() > 0 { page = page.child(head("Sound")) }
    page = page.children(all.main.map(|n| channel(s, n, 0))).children(all.apps.iter().enumerate().map(|(i, n)| channel(s, n, first + i)));
    if !all.apps.is_empty() && !all.outs.is_empty() { page = page.child(Box::row().height(size::UNIT).color(color::RULE)) }
    if !all.outs.is_empty() { page = page.child(head("Output")) }
    page.children(all.outs.iter().enumerate().map(|(i, n)| device(s, n, second + i))).into()
}

fn level(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    Box::column().pad(space::PANEL_PAD).children(s.live.data.volume().map(|n| channel(s, n, 0))).into()
}
