use crate::{Dome, color, data::{Day, Meter}, effect, line, panel, size, space, text};
use kit::{Act, Box, Icon, Key, Node, Part, Place, Popup, Press, Shader, Stroke, Text, Ui};
use source::json;
use std::time::{Duration, Instant};

pub const CALENDAR: Popup<Dome> = panel::afloat(panel::popup("calendar", calendar, size::CALENDAR)).on_key(keys).on_show(|s, on, _| if on { hold(s) });

const HOLD: Duration = Duration::from_millis(1800);

#[derive(Default)]
pub struct Page { over: bool, title: String, until: Option<Instant> }

fn hold(s: &mut Dome) {
    s.page.until = Some(Instant::now() + HOLD);
    s.far.after(HOLD, |_, _| {});
}

pub fn changed(s: &mut Dome) {
    let title = &s.live.data.calendar.month;
    if s.page.title == *title { return }
    s.page.title.clone_from(title);
    hold(s);
}

fn send(s: &Dome, what: &str, by: i64) { s.link.command("calendar", json!({ what: by })) }

fn keys(s: &mut Dome, k: &Stroke, _: &mut Act) -> bool {
    match &k.key {
        Key::Left => send(s, "days", -1),
        Key::Right => send(s, "days", 1),
        Key::Up => send(s, "days", -7),
        Key::Down => send(s, "days", 7),
        Key::Text(t) => match t.to_lowercase().as_str() {
            "h" => send(s, "days", -1),
            "l" => send(s, "days", 1),
            "k" => send(s, "days", -7),
            "j" => send(s, "days", 7),
            "s" => send(s, "months", -1),
            "d" => send(s, "months", 1),
            "a" => send(s, "years", -1),
            "f" => send(s, "years", 1),
            "w" => send(s, "weekStart", match s.live.data.calendar.weekdays.first().map(String::as_str) { Some("Sat") => 1, Some("Mon") => 0, _ => 6 }),
            "r" => s.link.command("calendar", json!({ "reset": true })),
            _ => return false,
        },
        _ => return false,
    }
    true
}

fn day(d: &Day) -> Box<Dome> {
    let ink = if !d.outside || d.today || d.cursor { color::TEXT } else { color::DIM };
    Box::layers().width(size::DAY).height(size::DAY_HIGH)
        .children(d.today.then(|| Box::row().fill().color(color::RAISED)))
        .children(d.cursor.then(|| Box::row().fill().border(line::DAY, color::TEXT)))
        .child(Text::new(d.day.to_string()).style(text::DAY).within(size::DAY_HIGH).color(ink))
        .key(d.key.as_str())
}

fn dial(s: &Dome) -> Box<Dome> {
    let (set, now) = (&s.live.data.settings, &s.live.data.calendar);
    let (wide, ring, glyph) = (set.calendar_dial_size, set.calendar_dial_ring_width, set.calendar_dial_glyph_size);
    let radius = wide / 2.0 - ring / 2.0 - 2.0;
    let over = ((glyph / 2.0 - ring / 2.0).max(0.0)).ceil();
    let angle = (180.0 - now.hour * 7.5).to_radians();
    let (x, y) = (over + wide / 2.0 + angle.cos() * radius - glyph / 2.0, over + radius + ring / 2.0 - angle.sin() * radius - glyph / 2.0 - if now.daylight { 0.0 } else { set.calendar_dial_moon_lift });
    let [night, red, orange, yellow, cream, noon, day] = [color::NIGHT, color::DIAL_RED, color::DIAL_ORANGE, color::DIAL_YELLOW, color::DIAL_CREAM, color::NOON, color::DIAL_DAY];
    let band = [night, red, orange, yellow, cream, noon, day].into_iter().fold(Shader::new(effect::DIAL), Shader::color).values([ring, radius, 0.0, 0.0]).fill_width().height(size::DIAL_HIGH);
    let mark = Icon::glyph(if now.daylight { set.icon_sun.as_str() } else { &set.icon_moon }).size(size::DIAL_GLYPH);
    let far = |at: f32| size::UNIT.times(at.round().max(0.0) as u16);
    Box::layers().width(size::DIAL_ROOM).height(size::DIAL_TALL)
        .child(Box::column().fill().pad(space::DIAL_OVER).child(band))
        .child(Box::column().fill().child(Box::row().height(far(y))).child(Box::row().along(Place::Start).child(Box::row().width(far(x))).child(mark)))
}

fn meter(m: &Meter) -> Box<Dome> {
    Box::row().height(size::METER_ROW)
        .child(Box::row().width(size::METER_LABEL).child(Text::new(format!("{} {}", m.icon, m.label)).style(text::METER_LABEL).within(size::METER_ROW)))
        .child(Box::row().grow().height(size::METER).color(color::DIM).child(Box::row().height(size::METER).width_share(m.pct / 100.0).color(color::TEXT)))
        .child(Box::row().width(size::METER_VALUE).along(Place::End).child(Text::new(format!("{}%", m.pct)).style(text::METER_VALUE).within(size::METER_ROW)))
}

fn calendar(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let (c, set) = (&s.live.data.calendar, &s.live.data.settings);
    let shown = s.page.over || s.page.until.is_some_and(|t| Instant::now() < t);
    let arrow = |glyph: &str, name: &str, by: i64| {
        panel::sign(name, glyph, size::CALENDAR_ARROW_BOX, size::CALENDAR_ARROW, color::TEXT, shown).reach(space::CALENDAR_REACH).on_press(move |s: &mut Dome, _| send(s, "months", by))
    };
    let title = |words: &str| Text::new(words).style(text::MONTH).within(size::MONTH);
    let head = Press::bare("Month", Box::row().fill_width().height(size::MONTH)
        .child(Box::row().grow().pad_left(space::MONTH_LEFT).gap(space::MONTH_GAP).child(title(&c.month).from_ink()).child(title(&c.year)))
        .child(Box::row().gap(space::ARROW_GAP).child(arrow(&set.icon_prev, "Previous month", -1)).child(arrow(&set.icon_next, "Next month", 1))))
        .pointer_only().on_hover(|s: &mut Dome, on, _| s.page.over = on);
    let names = Box::row().children(c.weekdays.iter().map(|d| Box::row().center().width(size::DAY).height(size::DAY_HIGH).child(Text::new(d.as_str()).style(text::WEEKDAY).within(size::DAY_HIGH))));
    let days = Box::column().children(c.rows.iter().map(|week| Box::row().children(week.iter().map(day))));
    let meters = Box::column().grow().gap(space::METER_GAP).children(c.meters.iter().map(meter));
    Box::column().pad_y(space::PANEL_PAD).gap(space::CARD_GAP)
        .child(Box::column().pad_x(space::PANEL_PAD).gap(space::MONTH_ROWS).child(head).child(names).child(days))
        .child(Box::row().pad_left(space::DIAL_SIDE).pad_right(space::PANEL_PAD).gap(space::DIAL_GAP).child(dial(s)).child(meters)).into()
}
