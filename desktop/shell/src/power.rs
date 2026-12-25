use crate::{Dome, color, data::Data, effect, look::step, motion, panel, size, space, text};
use kit::{Act, Box, Icon, Key, Node, Part, Popup, Press, Shader, Slider, Stroke, Text, Ui};
use source::json;

pub const POWER: Popup<Dome> = panel::popup("power", power, size::POWER).on_key(keys).on_show(|s, _, _| s.scale = Scale::default());

const MODES: [&str; 3] = ["off", "auto", "on"];

#[derive(Default)]
pub struct Scale { drag: Option<usize>, held: Option<(usize, String)>, over: bool, engaged: bool, slot: Option<usize> }

fn hash(a: f32, b: f32, c: f32) -> f32 {
    let h = (f64::from(a) * 12.9898 + f64::from(b) * 78.233 + f64::from(c) * 37.719).sin() * 43_758.545_3;
    (h - h.floor()) as f32
}

fn letter(name: &str, column: usize, row: usize, time: f32) -> char {
    if name.contains("save") {
        let at = column as f32 + (time * if row == 0 { 7.0 } else { 5.0 }).floor();
        return if hash(at, row as f32, 0.0) <= 0.82 { ' ' } else if hash(at, row as f32, 1.0) > 0.5 { 'z' } else { 'Z' };
    }
    let rush = name.contains("perf");
    match (column as f32 + row as f32 * 2.0 - time * if rush { 10.0 } else { 4.0 }).rem_euclid(4.0) {
        p if p < 1.0 => '>',
        p if p < 2.0 => if rush { '>' } else { '-' },
        _ => ' ',
    }
}

fn mode(d: &Data) -> usize { d.system.awake.as_ref().and_then(|a| MODES.iter().position(|m| *m == a.mode)).unwrap_or(1) }

fn stay(s: &Dome, mode: &str) { s.link.command("system", json!({ "keepAwake": mode })) }

fn keys(s: &mut Dome, k: &Stroke, _: &mut Act) -> bool {
    let mine = k.key == Key::Enter || matches!(&k.key, Key::Text(t) if t == " ");
    if mine { stay(s, MODES[(mode(&s.live.data) + 1) % MODES.len()]) }
    mine
}

fn govern(s: &Dome) -> Node<Dome> {
    let (set, system) = (&s.live.data.settings, &s.live.data.system);
    let stops = &system.governors;
    let real = stops.iter().position(|g| *g == system.governor).unwrap_or(0);
    let now = s.scale.drag.or(s.scale.held.as_ref().filter(|(_, from)| *from == system.governor).map(|h| h.0)).unwrap_or(real);
    let last = stops.len().saturating_sub(1).max(1) as f32;
    let share = now as f32 / last;
    let (knob, pad, font) = (set.step_bar_knob_width, set.step_bar_lens_pad, set.step_bar_glyph_size);
    let columns = ((share * (set.power_tooltip_width - knob) - pad) / step(font)).floor().max(0.0) as usize;
    let dragging = s.scale.drag.is_some();
    let drawn = Shader::new(effect::SCALE).color(color::TEXT).color(color::DIM).color(color::WELL)
        .values([2.0 * font + 2.0 * pad, knob, set.step_bar_dot_gap, pad]).values([set.step_bar_glyph_fill, set.step_bar_gap, 0.0, 0.0]).values([stops.len() as f32, 2.0 * pad, set.step_bar_dot, 0.0])
        .eased([share, 0.0, 0.0, 0.0], if dragging { motion::NONE } else { motion::SETTLE_ON }).eased([if dragging || s.scale.over { 1.15 } else { 1.0 }, 0.0, 0.0, 0.0], motion::SETTLE_ON)
        .fill_width().height(size::SCALE_ALL).shift_up(space::SCALE_OVER).key("scale");
    let name = stops.get(now).cloned().unwrap_or_default().to_lowercase();
    let tick = set.step_bar_glyph_tick / 1000.0;
    let words = |row: usize| { let name = name.clone(); Text::moving(motion::LETTERS, move |n| (0..columns).map(|c| letter(&name, c, row, (n + 1) as f32 * tick)).collect()).style(text::LETTERS).within(size::LETTER).key(format!("letters {row}")) };
    let letters = Box::column().fill().pad(space::SCALE_PAD).children((columns > 0).then(|| words(0))).children((columns > 0).then(|| words(1)));
    let from = system.governor.clone();
    Slider::new(set.power_governor_title.as_str(), now as f32).range(0.0, last).step(1.0).no_wheel(!s.scale.engaged)
        .face(Box::layers().fill().height(size::SCALE).child(Box::column().fill().child(drawn)).child(letters))
        .pick(move |at, _| (at * last).round())
        .on_hover(|s: &mut Dome, on, _| { s.scale.over = on; s.scale.engaged &= on })
        .on_change(|s: &mut Dome, to, _| { s.scale.drag = Some(to as usize); s.scale.engaged = true })
        .on_done(move |s: &mut Dome, to, _| {
            s.scale.drag = None;
            let to = to as usize;
            if to == real { s.scale.held = None; return }
            let Some(name) = s.live.data.system.governors.get(to) else { return };
            s.link.command("system", json!({ "governor": name }));
            s.scale.held = Some((to, from.clone()));
        }).height(size::SCALE).key("governor").into()
}

fn pill(s: &Dome, now: usize) -> Box<Dome> {
    let set = &s.live.data.settings;
    let signs = [&set.icon_awake_off, &set.icon_awake_auto, &set.icon_awake_on];
    let slots = signs.into_iter().zip(names(s)).enumerate().map(|(i, (sign, name))| {
        let tone = if i == now { color::PILL_INK } else if s.scale.slot == Some(i) { color::TEXT } else { color::PILL_FADED };
        let hover = if i == now { color::CLEAR } else { color::PICKED };
        Press::new(name, Box::row().center().square(size::PILL_KNOB).child(Icon::glyph(sign.as_str()).size(size::PILL_GLYPH).color(tone))).hover_color(hover).held_color(hover).motion(motion::TOGGLE).pointer_only().key(format!("awake {i}"))
            .on_hover(move |s: &mut Dome, on, _| if on { s.scale.slot = Some(i) } else if s.scale.slot == Some(i) { s.scale.slot = None })
            .on_press(move |s: &mut Dome, _| stay(s, MODES[i]))
    });
    let knob = Box::row().fill().child(Box::row().width(size::PILL_KNOB.times(now as u16))).child(Box::row().square(size::PILL_KNOB).color(color::TEXT).motion(motion::SETTLE_ON).key("awake knob"));
    Box::row().height(size::PILL).pad_x(space::PILL_PAD).color(color::HOVER).child(Box::layers().width(size::PILL_KNOB.times(3)).height(size::PILL_KNOB).child(knob).child(Box::row().fill().children(slots)))
}

fn names(s: &Dome) -> [&str; 3] { let set = &s.live.data.settings; [&set.power_awake_off, &set.power_awake_auto, &set.power_awake_on] }

fn power(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let d = &s.live.data;
    let (set, now) = (&d.settings, mode(d));
    let ink = if now == 0 { color::DIM } else { color::TEXT };
    let dragged = s.scale.drag.and_then(|i| d.system.governors.get(i));
    let total = dragged.unwrap_or(&d.system.governor);
    let river = d.battery().map(|b| {
        let way = match b.state.as_str() { "Charging" => 1.0, "Discharging" => -1.0, _ => 0.0 };
        let river = Shader::new(effect::RIVER).color(color::TEXT).color(color::DIM).values([way, b.watts, b.pct / 100.0, 0.0]).fill_width().height(size::RIVER).key("river");
        panel::inset(if way == 0.0 { river.values([0.0; 4]) } else { river.beat(motion::FLOW) })
    });
    let awake = Box::row().height(size::AWAKE).gap(space::PAIR)
        .child(Box::row().grow().gap(space::AWAKE_GAP).child(Box::row().center().square(size::AWAKE_ICON).child(Icon::glyph(set.icon_awake.as_str()).size(size::AWAKE_ICON).color(ink))).child(panel::label(names(s)[now]).color(ink).grow()))
        .child(pill(s, now));
    panel::page(&set.power_governor_title, if total.is_empty() { "0%" } else { total }, "").children(river)
        .child(panel::inset(govern(s))).child(panel::inset(Box::row().height(size::UNIT).color(color::DIM))).child(panel::inset(awake)).into()
}

#[cfg(test)]
mod tests {
    use super::letter;

    #[test]
    fn the_letters_run_by_the_name_of_the_governor() {
        let line = |name: &str, row, time| (0..8).map(|c| letter(name, c, row, time)).collect::<String>();
        assert_eq!((line("performance", 0, 0.0).as_str(), line("schedutil", 0, 0.0).as_str(), line("schedutil", 1, 0.0).as_str()), (">>  >>  ", ">-  >-  ", "  >-  >-"));
        assert_eq!(line("performance", 0, 0.1), " >>  >> ");
        assert!((0..200).any(|c| letter("powersave", c, 0, 0.0) != ' ') && (0..200).all(|c| "zZ ".contains(letter("powersave", c, 0, 0.0))));
    }
}
