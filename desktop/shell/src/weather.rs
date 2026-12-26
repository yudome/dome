use crate::{Dome, color, data::{Forecast, Place as Spot}, motion, panel, size, space, text};
use kit::{Act, Box, Field, Icon, Input, Key, Node, Part, Place, Popup, Press, Size, Stroke, Text, Ui};
use source::json;
use std::time::{Duration, Instant};

pub const WEATHER: Popup<Dome> = panel::afloat(panel::popup("weather", weather, size::WEATHER)).on_key(keys).on_show(|s, on, _| if on { hold(s) } else { stop(s) });

const HOLD: Duration = Duration::from_millis(1800);
const DAYS: usize = 7;

#[derive(Default)]
pub struct Card { over: bool, place: String, until: Option<Instant>, asks: Option<Ask>, find: Field, pick: usize, named: bool }

#[derive(Clone, Copy, PartialEq)]
enum Ask { Change, Add }

fn hold(s: &mut Dome) {
    s.card.until = Some(Instant::now() + HOLD);
    s.far.after(HOLD, |_, _| {});
}

pub fn changed(s: &mut Dome) {
    s.card.pick = s.card.pick.min(s.live.data.weather.rows.len().saturating_sub(1));
    let place = &s.live.data.weather.place_name;
    if s.card.place == *place { return }
    s.card.place.clone_from(place);
    hold(s);
}

fn query(s: &mut Dome) {
    s.card.pick = 0;
    s.link.command("weather", json!({ "query": s.card.find.text() }));
}

fn ask(s: &mut Dome, how: Ask) {
    s.card.asks = Some(how);
    s.card.find.set(if how == Ask::Change { &s.live.data.weather.place_name } else { "" });
    s.card.find.select_all();
    query(s);
}

fn stop(s: &mut Dome) {
    if s.card.asks.take().is_none() { return }
    s.card.find.clear();
    query(s);
}

fn choose(s: &mut Dome, at: usize) {
    let Some(row) = s.live.data.weather.rows.get(at).cloned() else { return };
    let how = if s.card.asks == Some(Ask::Add) { "add" } else { "choose" };
    stop(s);
    let label = [row.label.trim(), row.name.trim()].into_iter().find(|w| !w.is_empty()).unwrap_or_default();
    if !label.is_empty() { s.link.command("weather", json!({ how: { "label": label, "lat": row.lat, "lon": row.lon } })) }
}

fn shift(s: &Dome, by: i64) { s.link.command("weather", json!({ "shift": by })) }

fn keys(s: &mut Dome, k: &Stroke, _: &mut Act) -> bool {
    if s.card.asks.is_some() { return false }
    match &k.key {
        Key::Enter => ask(s, Ask::Change),
        Key::Left => shift(s, -1),
        Key::Right => shift(s, 1),
        Key::Text(t) if t == "h" => shift(s, -1),
        Key::Text(t) if t == "l" => shift(s, 1),
        _ => return false,
    }
    true
}

fn rest(s: &Dome) -> String {
    let typed = s.card.find.text();
    let name = s.live.data.weather.rows.first().map_or("", |r| r.name.as_str());
    let starts = !typed.is_empty() && name.chars().count() > typed.chars().count() && name.to_lowercase().starts_with(&typed.to_lowercase());
    if starts && s.card.find.at_end() { name.chars().skip(typed.chars().count()).collect() } else { String::new() }
}

fn typed(s: &mut Dome, k: &Key, _: &mut Act) -> bool {
    let last = s.live.data.weather.rows.len().saturating_sub(1);
    match k {
        Key::Escape => stop(s),
        Key::Up => s.card.pick = s.card.pick.saturating_sub(1),
        Key::Down => s.card.pick = (s.card.pick + 1).min(last),
        Key::Tab => {
            let Some(name) = (!rest(s).is_empty()).then(|| s.live.data.weather.rows[0].name.clone()) else { return false };
            s.card.find.set(&name);
            query(s);
        }
        _ => return false,
    }
    true
}

fn header(s: &Dome) -> Node<Dome> {
    let set = &s.live.data.settings;
    let place = |words: &str| Text::new(words).style(text::PLACE).within(size::PLACE);
    if s.card.asks.is_some() {
        let ghost = Box::row().fill_width().height(size::PLACE).child(place(s.card.find.text()).color(color::CLEAR)).child(place(&rest(s)).color(color::DIM));
        let input = Input::new("Place", &s.card.find, |s: &mut Dome| &mut s.card.find).bare().style(text::PLACE).focused().on_key(typed).on_change(|s, _| query(s)).on_submit(|s, _| choose(s, s.card.pick));
        return Box::layers().fill_width().height(size::PLACE).child(ghost).child(Box::row().fill().child(input)).into();
    }
    let shown = s.card.over || s.card.until.is_some_and(|t| Instant::now() < t);
    let sign = |glyph: &str, name: &str| panel::sign(name, glyph, size::PLACE, size::PLACE_GLYPH, color::DIM, shown);
    let name = Box::row().height(size::PLACE).most_width(size::PLACE_MOST).child(Text::new(s.live.data.weather.place_name.as_str()).style(text::PLACE).color(if s.card.named { color::TEXT } else { color::MUTED }));
    Box::row().height(size::PLACE).fill_width()
        .child(Box::row().grow().gap(space::PLACE_GAP)
            .child(Press::bare("Place", name).reach(space::REACH).pointer_only().on_hover(|s: &mut Dome, on, _| s.card.named = on).on_press(|s: &mut Dome, _| ask(s, Ask::Change)))
            .child(sign(&set.weather_icon_left, "Previous place").on_press(|s: &mut Dome, _| shift(s, -1)))
            .child(sign(&set.weather_icon_right, "Next place").on_press(|s: &mut Dome, _| shift(s, 1))))
        .child(sign(&set.weather_icon_add, "Add a place").on_press(|s: &mut Dome, _| ask(s, Ask::Add))).into()
}

fn hero(s: &Dome) -> Box<Dome> {
    let (w, set) = (&s.live.data.weather, &s.live.data.settings);
    let now = w.slots.get(w.index).cloned().unwrap_or_default();
    let known = !now.temp_value.is_empty();
    let glyph = if known && !now.glyph.is_empty() { &now.glyph } else if known { &set.weather_icon } else { &set.weather_loading_icon };
    let or = |words: &str| if words.is_empty() { "--".to_string() } else { words.to_string() };
    let stat = |label: &str, value: &str| Box::column().grow().gap(space::STAT_ROWS)
        .child(Box::row().height(size::STAT_LABEL).child(Text::new(label).style(text::STAT_LABEL).color(color::MUTED)))
        .child(Box::row().height(size::STAT_VALUE).child(Text::new(or(value)).style(text::STAT_VALUE)));
    let stats = Box::column().width(size::STATS).gap(space::PLACE_GAP).child(header(s))
        .child(Box::row().gap(space::CARD_GAP).child(stat("FEELS", &now.feels)).child(stat("WIND", &now.wind)).child(stat("HUMID", &now.humidity)));
    let unit = known.then(|| Text::new(now.temp_unit.as_str()).style(text::HERO_UNIT).within(size::HERO_UNIT));
    Box::row().fill_width().height(size::HERO).across(Place::Start)
        .child(Box::row().width(size::HERO_LEFT).height(size::HERO_BASE).across(Place::End).along(Place::Start).child(Icon::glyph(glyph.as_str()).size(size::HERO_GLYPH).resting()))
        .child(Box::column().pad_top(space::HERO_TOP).child(Text::new(if known { now.temp_value.as_str() } else { "--" }).style(text::HERO).within(size::HERO_NUMBER)))
        .child(Box::column().grow().across(Place::Start).pad_top(space::HERO_TOP).children(unit))
        .child(stats)
}

fn day(s: &Dome, d: Option<&Forecast>) -> Box<Dome> {
    let set = &s.live.data.settings;
    let glyph = match d { None => &set.weather_loading_icon, Some(d) if d.glyph.is_empty() => &set.weather_icon, Some(d) => &d.glyph };
    let line = |words: Option<&str>, tall: Size, style, ink| Box::row().center().height(tall).child(Text::new(words.unwrap_or_default()).style(style).color(ink).across(Place::Middle));
    Box::column().weight(1.0).pad_y(space::FORECAST).gap(space::FORECAST).color(color::RAISED)
        .child(line(d.map(|d| d.day.as_str()), size::FORECAST_DAY, text::FORECAST_DAY, color::TEXT))
        .child(Box::row().center().height(size::FORECAST_SIGN).child(Icon::glyph(glyph.as_str()).size(size::FORECAST_GLYPH)))
        .child(line(d.map(|d| d.high.as_str()), size::FORECAST, text::FORECAST, color::TEXT))
        .child(line(d.map(|d| d.low.as_str()), size::FORECAST, text::FORECAST, color::MUTED))
        .child(line(d.map(|d| d.precip.as_str()), size::FORECAST, text::FORECAST, color::MUTED))
}

fn found(s: &Dome, at: usize, p: &Spot) -> Press<Dome> {
    let back = if at == s.card.pick { color::PICKED } else { color::HOVER };
    let row = Box::row().height(size::BAND).pad_x(space::ROW_INSET).gap(space::LIST_GAP).color(if at == s.card.pick { color::PICKED } else { color::CLEAR }).motion(motion::TOGGLE)
        .child(panel::label(p.name.as_str()).grow()).children((!p.region.is_empty()).then(|| Box::row().most_width(size::REGION).child(Text::new(p.region.as_str()).style(text::REGION).color(color::MUTED))));
    Press::new(p.name.as_str(), row).pointer_only().motion(motion::TOGGLE).hover_color(back).held_color(back).key(format!("place {at}"))
        .on_hover(move |s: &mut Dome, on, _| if on { s.card.pick = at }).on_press(move |s: &mut Dome, _| choose(s, at))
}

fn weather(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let w = &s.live.data.weather;
    let days = w.slots.get(w.index).map_or(&[][..], |now| &now.days);
    let count = if days.is_empty() { DAYS } else { days.len().min(DAYS) };
    let rows = s.card.asks.is_some().then(|| w.rows.iter().enumerate().map(|(at, p)| found(s, at, p))).into_iter().flatten();
    let card = Box::column().pad(space::PANEL_PAD).gap(space::CARD_GAP).child(hero(s)).children(rows)
        .child(Box::row().height(size::UNIT).color(color::RULE))
        .child(Box::row().across(Place::Stretch).gap(space::FORECAST).children((0..count).map(|at| day(s, days.get(at)))));
    Press::bare("Weather", card).pointer_only().on_hover(|s: &mut Dome, on, _| s.card.over = on).into()
}
