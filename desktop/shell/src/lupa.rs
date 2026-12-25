use crate::{Dome, alpha, color, data::{Lupa as Told, Pointer, Spot}, mood, motion, radius, shadow, size, space, text, widgets};
use kit::{Act, At, Board, Box, Face, FaceMotion, Field, Input, Key, Node, Overlay, Part, Picture, Press, Screen, Shader, Stroke, Text, Ui, Walk, Icon, Image, Enter};
use source::{Value, json};
use std::{cell::RefCell, collections::HashMap, path::PathBuf, time::Duration};

pub const LUPA: Overlay<Dome> = Overlay::new("lupa-window", window).known_as("lupa").full().motion(motion::POPUP).holds(|s, _| holds(s)).stays().on_key(keys).on_super(|s, on, _| s.lupa.lifted = on);
pub const GUIDE: Overlay<Dome> = Overlay::new("lupa-guide", guide).full().motion(motion::NONE).on_every_screen().stays().holds(|s, screen| boxed(s).is_some_and(|b| inside(screen, b))).on_key(|s, k, _| { let out = k.key == Key::Escape; if out { answer(s, false, "") } out });

const WIDE: f32 = 0.52;
const TALL: f32 = 0.46;
const LOW: f32 = 0.72;
const AIM: f32 = 0.6;
const BARS: [f32; 5] = [0.45, 0.8, 1.0, 0.7, 0.4];

#[derive(Default)]
pub struct Lupa {
    shown: bool, stays: bool, hushed: bool, over: bool, held: bool, touched: bool, lifted: bool, resting: bool, dragging: bool, told: bool,
    rest: Option<(f32, f32)>, place: Option<(f32, f32)>, from: (f32, f32),
    hush: u64, sleep: u64, strokes: u64,
    typed: Field, fill: Field, face: FaceMotion, was: Told, hands: RefCell<HashMap<(String, u32), Option<Picture>>>,
}

fn told(s: &Dome) -> &Told { &s.live.data.lupa }
fn listens(d: &Told) -> bool { d.state == "listening" }
fn notes(s: &Dome) -> bool { !s.lupa.hushed && told(s).confirm.is_none() && told(s).bubble.as_ref().is_some_and(|b| !b.text.is_empty()) }

fn centred(s: &Dome) -> bool {
    let d = told(s);
    match &d.confirm {
        Some(c) => c.r#box.is_none() && !(c.want == "pick" && c.loose.is_empty() && !d.line.is_empty()),
        None => notes(s) && d.bubble.as_ref().is_some_and(|b| b.r#box.is_none()),
    }
}

fn holds(s: &Dome) -> bool {
    let (d, l) = (told(s), &s.lupa);
    if !l.shown { false } else if d.confirm.is_some() { centred(s) } else if matches!(d.state.as_str(), "acting" | "looking") && !l.held { false } else if d.busy && !listens(d) { l.touched } else { l.stays || l.touched || listens(d) }
}

fn boxed(s: &Dome) -> Option<&Spot> {
    let c = told(s).confirm.as_ref()?;
    if c.want != "pick" { return c.r#box.as_ref() }
    c.placed.first().filter(|_| c.loose.is_empty()).and_then(|p| p.bubble.as_ref())
}

fn inside(screen: &Screen, spot: &Spot) -> bool {
    let (x, y) = (spot.x + spot.w / 2.0 - screen.x, spot.y + spot.h / 2.0 - screen.y);
    x >= 0.0 && x < screen.width && y >= 0.0 && y < screen.height
}

fn hand(s: &Dome) -> Option<Pointer> {
    if let Some(p) = &s.live.data.input.pointer { return Some(p.clone()) }
    let b = told(s).bubble.as_ref().filter(|b| b.guide && notes(s))?;
    b.target.as_ref().map(|t| Pointer { x: t.x + t.w * AIM, y: t.y + t.h * AIM, shape: "left_ptr".into() })
}

fn call(s: &Dome, method: &str, args: Value) { s.link.call("lupa", method, args, |_| {}) }
fn listen(s: &Dome, mode: &str) { call(s, "listen", json!({ "mode": mode })) }
fn answer(s: &Dome, yes: bool, text: &str) { if let Some(c) = &told(s).confirm { call(s, "confirm", json!({ "id": c.id, "yes": yes, "text": text })) } }

fn hover(s: &mut Dome) {
    let on = s.lupa.over && s.lupa.shown || s.lupa.dragging;
    if std::mem::replace(&mut s.lupa.told, on) != on { call(s, "over", json!({ "on": on })) }
}

pub fn toggle(s: &mut Dome, act: &mut Act) {
    if s.lupa.shown && s.lupa.stays { dismiss(s, act); return }
    call(s, "open", json!({}));
    s.lupa.stays = true;
    reveal(s, act);
    sleep(s);
}

fn reveal(s: &mut Dome, act: &mut Act) {
    if !s.lupa.shown {
        let keeps = s.live.data.settings.lupa_move != "forget";
        s.lupa.place = told(s).place.as_ref().filter(|_| keeps).map(|p| (p.x, p.y));
    }
    s.lupa.shown = true;
    act.open(&LUPA);
}

fn dismiss(s: &mut Dome, act: &mut Act) {
    if told(s).confirm.is_some() { answer(s, false, ""); return }
    if listens(told(s)) { listen(s, "keep") }
    let l = &mut s.lupa;
    (l.shown, l.stays, l.over, l.held, l.touched, l.rest) = (false, false, false, false, false, None);
    act.close(&LUPA);
    hover(s);
    sleep(s);
}

fn sleep(s: &mut Dome) {
    let d = told(s);
    let rests = s.lupa.shown && !s.lupa.stays && !d.busy && !listens(d) && d.confirm.is_none() && !s.lupa.held;
    if std::mem::replace(&mut s.lupa.resting, rests) == rests { return }
    s.lupa.sleep += 1;
    let turn = s.lupa.sleep;
    if rests { s.far.after(Duration::from_millis(s.live.data.settings.lupa_bubble_ms), move |s, act| if s.lupa.sleep == turn { dismiss(s, act) }) }
}

pub fn changed(s: &mut Dome, act: &mut Act) {
    let now = told(s).clone();
    let was = std::mem::replace(&mut s.lupa.was, now.clone());
    s.lupa.face.feel(mood(&now.face));
    s.lupa.face.hear(now.level);
    if now.bubble != was.bubble {
        s.lupa.hushed = false;
        s.lupa.hush += 1;
        if now.bubble.as_ref().and_then(|b| b.to.as_ref()).is_some() { s.lupa.strokes += 1 }
        let turn = s.lupa.hush;
        s.far.after(Duration::from_millis(s.live.data.settings.lupa_bubble_ms), move |s, act| if s.lupa.hush == turn { s.lupa.hushed = true; point(s, act) });
    }
    if listens(&now) && !listens(&was) || now.confirm.is_some() && now.confirm != was.confirm || now.busy && !was.busy { reveal(s, act) }
    if now.confirm.as_ref().map(|c| c.id) != was.confirm.as_ref().map(|c| c.id) { s.lupa.fill.clear() }
    if now.face != was.face && now.face == "idle" && s.lupa.shown && !s.lupa.stays && !notes(s) && !s.lupa.held { dismiss(s, act) }
    if now.draft != was.draft && !now.draft.is_empty() && s.lupa.typed.text().is_empty() { s.lupa.typed.set(&now.draft) }
    point(s, act);
    sleep(s);
}

fn point(s: &Dome, act: &mut Act) {
    let d = told(s);
    let marks = !d.marks.is_empty() && (d.confirm.is_some() || notes(s));
    let bubbles = d.confirm.as_ref().is_some_and(|c| c.r#box.is_some() || !c.placed.is_empty()) || notes(s) && d.bubble.as_ref().is_some_and(|b| b.r#box.is_some());
    if marks || bubbles || hand(s).is_some() { act.open(&GUIDE) } else { act.close(&GUIDE) }
}

fn keys(s: &mut Dome, k: &Stroke, act: &mut Act) -> bool {
    let hears = listens(told(s));
    match &k.key {
        Key::Escape => dismiss(s, act),
        Key::Enter if hears => listen(s, "toggle"),
        Key::Text(t) if hears && !t.is_empty() => { let heard = told(s).heard.clone(); s.lupa.typed.set(&heard); listen(s, "keep") }
        _ => return false,
    }
    true
}

fn send(s: &mut Dome, _: &mut Act) {
    let text = s.lupa.typed.text().to_string();
    if text.trim().is_empty() { return }
    let (far, sent) = (s.far.clone(), text.clone());
    s.link.call("lupa", "send", json!({ "text": text }), move |r| if r.is_ok() { far.change(move |s: &mut Dome, _| if s.lupa.typed.text() == sent { s.lupa.typed.clear() }) });
    s.lupa.stays = false;
    sleep(s);
}

fn more(s: &mut Dome, _: &mut Act) {
    let far = s.far.clone();
    s.link.call("apps", "launch", json!({ "app": "lupa" }), move |r| if r.is_ok() { far.change(dismiss) });
}

#[derive(Clone, Copy, PartialEq)]
enum Tone { Filled, Soft, Plain }

struct Seen { ink: kit::Color, over: kit::Color }

type Piece = (f32, f32, Node<Dome>);

fn high(s: &Dome) -> f32 { let set = &s.live.data.settings; set.lupa_bubble_height - 3.0 * set.gaps_in }

fn key(s: &Dome, ui: &Ui<Dome>, label: &str, glyph: Option<&str>, tone: Tone, seen: &Seen, off: bool, f: impl Fn(&mut Dome, &mut Act) + 'static) -> Piece {
    let tall = high(s);
    let front = if tone == Tone::Filled { seen.over } else { seen.ink };
    let soft = seen.ink.at(alpha::LUPA_SOFT);
    let (back, over) = match tone { Tone::Filled => (seen.ink, seen.ink), Tone::Soft => (soft, soft), Tone::Plain => (color::CLEAR, soft) };
    let words: Node<Dome> = match glyph { Some(g) => Icon::glyph(g).size(size::LUPA_ICON).color(front).into(), None => Text::new(label).style(text::LUPA).color(front).into() };
    let wide = if glyph.is_some() { tall } else { ui.room(label, text::LUPA, f32::MAX).0 + tall };
    let press = Press::new(label, Box::row().fill().center().radius(radius::LUPA_KEY).color(back).child(words)).hover_color(over).held_color(over).motion(motion::NONE).ring(crate::line::LUPA_MARK, space::NONE, seen.ink).off(off).key(format!("lupa {label}")).fill().on_press(f);
    (wide, tall, press.into())
}

fn wave(s: &Dome, seen: &Seen) -> Piece {
    let (d, set) = (told(s), &s.live.data.settings);
    let (own, tall) = (set.lupa_mark_width + 1.0, set.lupa_text_size + set.gaps_in);
    let level = if d.paused { 0.0 } else { d.level };
    let bars = BARS.iter().enumerate().fold(Board::new(), |b, (i, n)| {
        let long = (tall * (0.2 + level * n).min(1.0)).max(own);
        b.glides(format!("lupa bar {i}"), [i as f32 * 2.0 * own, (tall - long) / 2.0, own, long], motion::POPUP, Box::row().fill().radius(radius::LUPA_BAR).color(seen.ink))
    });
    let (paused, name) = (d.paused, if d.paused { &set.lupa_resume } else { &set.lupa_pause });
    let press = Press::new(name.as_str(), Box::row().fill().child(bars.fill()).alpha(if paused { alpha::DISABLED } else { alpha::FULL })).hover_color(color::CLEAR).held_color(color::CLEAR).key("lupa wave").fill()
        .on_press(move |s: &mut Dome, _| s.link.call("speech", if paused { "resume" } else { "pause" }, json!({}), |_| {}));
    (9.0 * own, tall, press.into())
}

fn along(x: f32, y: f32, tall: f32, gap: f32, all: Vec<Piece>) -> Board<Dome> {
    all.into_iter().fold((x, Board::new()), |(x, b), (wide, high, node)| (x + wide + gap, b.over([x, y + (tall - high) / 2.0, wide, high], node))).1
}

fn long(gap: f32, all: &[Piece]) -> f32 { all.iter().map(|p| p.0).sum::<f32>() + gap * all.len().saturating_sub(1) as f32 }

fn capsule(fill: kit::Color, round: kit::Radius) -> Box<Dome> { Box::row().fill().radius(round).color(fill).shadow(shadow::LUPA) }

struct Pill { wide: f32, fill: kit::Color, parts: Vec<Piece>, shown: bool }

fn pill(s: &Dome, ui: &Ui<Dome>) -> Pill {
    let (d, set) = (told(s), &s.live.data.settings);
    let (half, face) = (set.lupa_pill_height / 2.0, if d.face.is_empty() { "idle" } else { d.face.as_str() });
    let (ready, waits, hears) = (face == "idle" && !d.busy, face == "blocked", listens(d));
    let seen = if waits { Seen { ink: color::LUPA_INK, over: color::LUPA_SAY } } else { Seen { ink: color::LUPA_DARK, over: color::LUPA_PILL } };
    let own = match face { "listening" => if d.paused { &set.lupa_paused } else { &set.lupa_listening }, "thinking" => &set.lupa_thinking, "working" => &set.lupa_working, "controlling" => &set.lupa_controlling, "blocked" => &set.lupa_waiting, "error" => &set.lupa_failed, _ => "" };
    let words = if d.line.is_empty() { own } else { &d.line };
    let mut parts: Vec<Piece> = vec![];
    if ready {
        let field = Input::new(set.lupa_prompt.as_str(), &s.lupa.typed, |s: &mut Dome| &mut s.lupa.typed).bare().style(text::LUPA).hint(set.lupa_prompt.as_str()).inked(seen.ink, seen.over).focused()
            .on_change(|s, _| { s.lupa.stays = true; sleep(s) }).on_submit(send)
            .on_key(|s, k, act| match k {
                Key::Escape => { dismiss(s, act); true }
                Key::Up if s.lupa.typed.text().is_empty() && !told(s).last.is_empty() => { let last = told(s).last.clone(); s.lupa.typed.set(&last); true }
                _ => false,
            });
        parts.push((set.lupa_field_width, set.lupa_pill_height, Box::row().fill().child(field).into()));
        parts.push(key(s, ui, &set.lupa_listen, Some(&set.icon_input), Tone::Plain, &seen, false, |s, _| listen(s, "toggle")));
        parts.push(key(s, ui, &set.lupa_more, Some(&set.icon_more), Tone::Plain, &seen, false, more));
        parts.push(key(s, ui, &set.lupa_send, Some(&set.icon_return), Tone::Filled, &seen, false, send));
    } else {
        let most = set.lupa_width - 3.0 * set.lupa_pill_height;
        let line = Text::new(words).style(text::LUPA).color(seen.ink);
        parts.push((ui.room(words, text::LUPA, most).0.min(most), set.lupa_pill_height, Box::row().fill().child(if hears { line.cut_start() } else { line }).into()));
        if hears { parts.push(wave(s, &seen)) }
        if hears || matches!(face, "thinking" | "working" | "controlling") { parts.push(key(s, ui, &set.lupa_stop, Some(&set.icon_close), Tone::Filled, &seen, false, |s, _| call(s, "stop", json!({})))) }
    }
    Pill { wide: long(set.gaps_out, &parts) + half + if waits || face == "error" { half } else { set.gaps_out }, fill: seen.over, parts, shown: ready || !words.is_empty() }
}

struct Say<'a> { text: &'a str, want: &'a str, picks: Vec<&'a str>, retry: bool, room: f32, from: At, first: bool }

fn talk(s: &Dome, ui: &Ui<Dome>, say: &Say) -> Piece {
    let set = &s.live.data.settings;
    let (out, seen) = (set.gaps_out, Seen { ink: color::LUPA_INK, over: color::LUPA_SAY });
    let side = set.lupa_bubble_height / 2.0 - set.gaps_in / 2.0;
    let has = !say.text.is_empty();
    let natural = if has { ui.room(say.text, text::LUPA, f32::MAX).0 } else { 0.0 };
    let mut acts: Vec<Piece> = vec![];
    match say.want {
        "yes" => {
            acts.push(key(s, ui, &set.lupa_yes, None, Tone::Filled, &seen, false, |s, _| answer(s, true, "")));
            acts.push(key(s, ui, &set.lupa_no, None, Tone::Soft, &seen, false, |s, _| answer(s, false, "")));
        }
        "pick" => for pick in &say.picks { let own = pick.to_string(); acts.push(key(s, ui, pick, None, Tone::Soft, &seen, false, move |s, _| answer(s, true, &own))) },
        "fill" => {
            let give = |s: &mut Dome, _: &mut Act| { let text = s.lupa.fill.text().trim().to_string(); if !text.is_empty() { answer(s, true, &text) } };
            let field = Input::new(set.lupa_type.as_str(), &s.lupa.fill, |s: &mut Dome| &mut s.lupa.fill).bare().style(text::LUPA).hint(set.lupa_type.as_str()).inked(seen.ink, seen.over).on_submit(give).on_key(|s, k, _| { let out = *k == Key::Escape; if out { answer(s, false, "") } out });
            acts.push((set.lupa_field_width, high(s), Box::row().fill().child(if say.first { field.focused() } else { field }).into()));
            acts.push(key(s, ui, &set.lupa_send, Some(&set.icon_return), Tone::Filled, &seen, s.lupa.fill.text().trim().is_empty(), give));
        }
        _ if say.retry => acts.push(key(s, ui, &set.lupa_retry, None, Tone::Filled, &seen, false, |s, _| call(s, "retry", json!({})))),
        _ => {}
    }
    let gap = if has && !acts.is_empty() { set.spacing } else { 0.0 };
    let mut across = long(out, &acts);
    let stacked = !acts.is_empty() && has && side * 2.0 + natural + gap + across > say.room;
    let wide = if has { natural.min(say.room - side * 2.0 - if stacked { 0.0 } else { gap + across }).max(1.0) } else { 0.0 };
    if stacked && say.want == "fill" { acts[0].0 = set.lupa_field_width.max(wide - set.lupa_bubble_height); across = long(out, &acts) }
    let most = if say.want.is_empty() { 5 } else { 8 };
    let lines = if has { ui.room(say.text, text::LUPA, wide).1.clamp(1, most) } else { 0 };
    let tall = lines as f32 * size::LUPA_LINE.px();
    let (w, h) = if stacked { (say.room.min(side * 2.0 + wide.max(across)), tall + high(s) + out * 3.0) } else { ((if has { side } else { out }) + wide + gap + across + if acts.is_empty() { side } else { out }, set.lupa_bubble_height.max(tall + out * 2.0)) };
    let words = has.then(|| Text::new(say.text).style(text::LUPA).color(seen.ink).lines(most));
    let (x, y) = if stacked { (side, out + tall + out) } else { (w - across - out, (h - high(s)) / 2.0) };
    let row = along(x, y, high(s), out, acts).fill();
    let card = Board::new().over([0.0, 0.0, w, h], capsule(color::LUPA_SAY, radius::LUPA_TALK)).over([side, if stacked { out } else { (h - tall) / 2.0 }, wide, tall], Box::column().fill().children(words)).over([0.0, 0.0, w, h], row).fill();
    (w, h, Box::row().fill().child(card).enter(Enter::Pop(say.from), motion::LUPA_POP).key("lupa card").into())
}

struct Seat { x: f32, y: f32, size: f32 }

impl Seat {
    fn wide(&self) -> f32 { self.size * WIDE }
    fn tall(&self) -> f32 { self.size * TALL }
}

fn clamped((x, y): (f32, f32), size: f32, under: f32, screen: &Screen) -> (f32, f32) {
    (x.min(screen.width - size * WIDE).max(0.0), y.min(screen.height - size * TALL - under).max(0.0))
}

fn seat(s: &Dome, screen: &Screen, pill: f32) -> Seat {
    let (d, set) = (told(s), &s.live.data.settings);
    let (full, tuck, under, gap, out) = (set.lupa_face_size, set.lupa_tucked_size, set.lupa_pill_height, set.spacing, set.gaps_out);
    let top = size::BAR.px() + gap;
    let (x, y) = s.lupa.place.map_or((((screen.width - full * WIDE) / 2.0).round(), top), |at| clamped(at, full, under, screen));
    let home = Seat { x, y, size: full };
    if s.lupa.dragging { return home }
    let point = s.live.data.input.pointer.as_ref().map(|p| Spot { x: p.x, y: p.y, w: 1.0, h: 1.0, ..Spot::default() });
    let bubble = d.bubble.iter().flat_map(|b| [&b.r#box, &b.to]);
    let asked = d.confirm.iter().flat_map(|c| std::iter::once(&c.r#box).chain(c.placed.iter().map(|p| &p.bubble)));
    let spots: Vec<&Spot> = d.marks.iter().chain(&point).chain(bubble.chain(asked).flatten()).collect();
    let free = |at: &Seat| {
        let (reach, middle, top) = (at.wide().max(pill) / 2.0 + gap, screen.x + at.x + at.wide() / 2.0, screen.y + at.y - gap);
        let bottom = top + at.tall() + under + gap * 2.0;
        !spots.iter().any(|p| p.x < middle + reach && p.x + p.w.max(1.0) > middle - reach && p.y < bottom && p.y + p.h.max(1.0) > top)
    };
    if free(&home) { return home }
    let side = pill / 2.0 + out;
    let (left, right, low) = (side - tuck * WIDE / 2.0, screen.width - side - tuck * WIDE / 2.0, screen.height - tuck * TALL - under - out * 2.0);
    let all = [(right, low), (left, low), (right, top), (left, top)].map(|(x, y)| Seat { x, y, size: tuck });
    let at = all.iter().position(free).unwrap_or(0);
    all.into_iter().nth(at).unwrap_or(home)
}

fn moved(s: &mut Dome, (dx, dy): (f32, f32), ends: bool) {
    let to = (s.lupa.from.0 + dx, s.lupa.from.1 + dy);
    s.lupa.place = Some(to);
    s.lupa.dragging = !ends;
    hover(s);
}

fn window(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let (d, set, screen) = (told(s), &s.live.data.settings, ui.screen().clone());
    let pill = pill(s, ui);
    let at = seat(s, &screen, pill.wide);
    let (wide, tall, under, out) = (at.wide(), at.tall(), set.lupa_pill_height, set.gaps_out);
    let within = |own: f32| ((wide - own) / 2.0).min(screen.width - out - own - at.x).max(out - at.x);
    let point = hand(s).map(|p| (p.x, p.y)).or_else(|| d.marks.first().filter(|_| d.confirm.is_some() || notes(s)).map(|m| (m.x + m.w / 2.0, m.y + m.h / 2.0)));
    let top = at.size * (TALL - LOW);
    let (eye_x, eye_y) = (screen.x + at.x + wide / 2.0, screen.y + at.y + top + at.size / 2.0);
    let (look_x, look_y) = point.map_or((0.0, 0.0), |(x, y)| (((x - eye_x) / set.lupa_gaze).tanh(), -((y - eye_y) / (set.lupa_gaze * 2.0)).tanh()));
    s.lupa.face.look(look_x, look_y);
    let mut inside = Board::new().over([(wide - at.size) / 2.0, top, at.size, at.size], Face::new(&s.lupa.face, &widgets::skin(s)).shadow().fill());
    if pill.shown {
        let row = Box::row().fill().clip().child(along(under / 2.0, 0.0, under, out, pill.parts).fill());
        let card = Board::new().over([0.0, 0.0, pill.wide, under], row).fill();
        inside = inside.glides("lupa pill", [within(pill.wide), tall, pill.wide, under], motion::POPUP, Box::layers().fill().child(capsule(pill.fill, radius::LUPA_PILL)).child(card));
    }
    if centred(s) {
        let (text, want, picks) = match (&d.confirm, &d.bubble) {
            (Some(c), _) => (if c.want == "pick" && !d.line.is_empty() { "" } else { c.text.as_str() }, c.want.as_str(), c.loose.iter().map(|l| l.label.as_str()).collect()),
            (None, Some(b)) => (b.text.as_str(), "", vec![]),
            _ => ("", "", vec![]),
        };
        let (w, h, card) = talk(s, ui, &Say { text, want, picks, retry: d.confirm.is_none() && d.retry, room: set.lupa_width, from: At::Middle, first: true });
        let below = tall + under + set.spacing;
        inside = inside.over([within(w), if at.y + below + h > screen.height { -h - set.spacing } else { below }, w, h], card);
    }
    if s.lupa.lifted || s.lupa.dragging {
        let from = (at.x, at.y);
        let ends = move |s: &mut Dome, by: (f32, f32), _: &mut Act| {
            moved(s, by, true);
            if s.live.data.settings.lupa_move != "forget" && let Some((x, y)) = s.lupa.place { call(s, "place", json!({ "x": x.round() as i64, "y": y.round() as i64 })) }
        };
        let grip = Press::bare("Move", Box::row().fill()).key("lupa grip").fill().on_drag(move |s: &mut Dome, by, _| { if !s.lupa.dragging { s.lupa.from = from } moved(s, by, false) }).on_drop(ends);
        inside = inside.over([within(pill.wide).min(0.0), 0.0, wide.max(pill.wide), tall + under], grip);
    }
    let whole = Press::bare("Lupa", Box::row().fill().child(inside.fill())).key("lupa").fill()
        .on_hover(|s: &mut Dome, on, _| { (s.lupa.over, s.lupa.held, s.lupa.rest) = (on, false, None); s.lupa.touched &= on; hover(s); sleep(s) })
        .on_hold(|s: &mut Dome, on, _| if on { s.lupa.touched = true })
        .on_point(|s: &mut Dome, at, _| { if s.lupa.rest.replace(at).is_some_and(|was| was != at) && !s.lupa.held { s.lupa.held = s.lupa.over; sleep(s) } });
    Box::row().fill().motion(motion::NONE).child(Board::new().over([at.x, at.y, wide, tall + under], whole).fill()).into()
}

fn bubble(s: &Dome, ui: &Ui<Dome>, screen: &Screen, spot: &Spot, say: &Say, key: String) -> ([f32; 4], Node<Dome>) {
    let (w, h, card) = talk(s, ui, say);
    let (x, y) = (spot.x - screen.x, spot.y - screen.y);
    let x = match spot.side.as_str() { "left" => x + spot.w - w, "above" | "below" => x + (spot.w - w) / 2.0, _ => x };
    let y = match spot.side.as_str() { "below" => y, "above" => y + spot.h - h, _ => y + (spot.h - h) / 2.0 };
    ([x, y, w, h], Box::row().fill().child(card).key(key).into())
}

fn guide(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let (d, set, screen) = (told(s), &s.live.data.settings, ui.screen().clone());
    let mut all = Board::new();
    let from = |spot: &Spot| if spot.side == "left" { At::End } else { At::Start };
    if d.confirm.is_some() || notes(s) {
        let reach = set.lupa_mark_gap + set.lupa_mark_width + 1.0;
        for (i, m) in d.marks.iter().enumerate().filter(|(_, m)| inside(&screen, m)) {
            let ring = Box::row().fill().radius(radius::LUPA_MARK).border(crate::line::HAIR, color::LUPA_SAY).pad(space::LUPA_HAIR).child(Box::row().fill().radius(radius::LUPA_MARK).border(crate::line::LUPA_MARK, color::LUPA_MARK));
            all = all.over([m.x - screen.x - reach, m.y - screen.y - reach, m.w + reach * 2.0, m.h + reach * 2.0], ring.enter(Enter::Fade, motion::LUPA_FADE).key(format!("lupa mark {i}")));
        }
    }
    if let Some(c) = &d.confirm {
        for (i, p) in c.placed.iter().enumerate() {
            let Some(spot) = p.bubble.as_ref().filter(|b| inside(&screen, b)) else { continue };
            let (at, card) = bubble(s, ui, &screen, spot, &Say { text: "", want: "pick", picks: vec![&p.label], retry: false, room: spot.w, from: from(spot), first: false }, format!("lupa pick {i}"));
            all = all.over(at, card);
        }
    }
    let (spot, text, want) = match (&d.confirm, &d.bubble) { (Some(c), _) => (c.r#box.as_ref().filter(|_| c.want != "pick"), c.text.as_str(), c.want.as_str()), (None, Some(b)) if notes(s) => (b.r#box.as_ref(), b.text.as_str(), ""), _ => (None, "", "") };
    if let Some(spot) = spot.filter(|b| !text.is_empty() && inside(&screen, b)) {
        let (at, card) = bubble(s, ui, &screen, spot, &Say { text, want, picks: vec![], retry: d.confirm.is_none() && d.retry, room: spot.w, from: from(spot), first: true }, "lupa bubble".into());
        all = all.over(at, card);
    }
    let Some(hand) = hand(s).filter(|p| inside(&screen, &Spot { x: p.x, y: p.y, ..Spot::default() })) else { return all.fill().into() };
    let (x, y) = (hand.x - screen.x, hand.y - screen.y);
    let stroke = d.bubble.as_ref().filter(|b| notes(s) && b.guide).and_then(|b| Some((b.target.as_ref()?, b.to.as_ref()?))).map(|(a, b)| ((a.x + a.w / 2.0 - screen.x, a.y + a.h / 2.0 - screen.y), (b.x + b.w / 2.0 - screen.x, b.y + b.h / 2.0 - screen.y)));
    if let Some((a, b)) = stroke {
        let half = set.lupa_stroke_width / 2.0 + 1.0;
        let (left, top) = ((a.0.min(b.0) - half).floor(), (a.1.min(b.1) - half).floor());
        let line = Shader::new(crate::effect::STROKE).color(color::LUPA_MARK.at(alpha::LUPA_STROKE)).values([a.0 - left, a.1 - top, b.0 - left, b.1 - top]).values([set.lupa_stroke_width, 0.0, 0.0, 0.0]).play_from([0.0; 4], s.lupa.strokes, vec![([1.0, 0.0, 0.0, 0.0], motion::LUPA_STROKE)]);
        all = all.over([left, top, (a.0.max(b.0) + half).ceil() - left, (a.1.max(b.1) + half).ceil() - top], line.key(format!("lupa stroke {}", s.lupa.strokes)).fill());
    }
    let (own, spot) = (set.lupa_cursor_size, set.lupa_cursor_hotspot);
    let picture = cursor(s, &hand.shape, (own * ui.scale()).round() as u32).map(|p| Image::new(&p).fill());
    let (wide, high) = (ui.room(&set.lupa_name, text::LUPA_NAME, f32::MAX).0 + 2.0 * set.text_pill_small_padding_x, size::LUPA_NAME.px());
    let flips = |at: f32, long: f32, room: f32| if at + own / 2.0 + long > room { -own / 2.0 - long } else { own / 2.0 };
    let name = Box::row().fill().center().radius(radius::LUPA_NAME).color(color::RAISED).shadow(shadow::LUPA_NAME).child(Text::new(set.lupa_name.as_str()).style(text::LUPA_NAME));
    let inside = Board::new().over([-spot, -spot, own, own], Box::row().fill().children(picture)).over([flips(x, wide, screen.width), flips(y, high, screen.height), wide, high], name).key("lupa hand");
    let mut walk = Walk::new(inside, x, y, motion::LUPA_HAND).trail(set.lupa_trail_count, crate::line::LUPA_TRAIL, color::TEXT.at(alpha::LUPA_TRAIL), motion::POPUP);
    if let Some((a, b)) = stroke { walk = walk.along(s.lupa.strokes, (b.0 - a.0, b.1 - a.1), motion::LUPA_STROKE) }
    all.over([0.0, 0.0, screen.width, screen.height], walk.key("lupa walk").fill()).fill().into()
}

fn cursor(s: &Dome, shape: &str, pixels: u32) -> Option<Picture> {
    s.lupa.hands.borrow_mut().entry((shape.into(), pixels)).or_insert_with(|| {
        let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
        Picture::file(&data.join("yudae/lupa-cursors").join(&s.live.data.settings.lupa_cursor_variant).join(format!("{shape}.png")), pixels).map_err(|why| eprintln!("{why}")).ok()
    }).clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Asked, Choice, Hint};
    use kit::{Room, Stage, Surface};

    fn stage() -> Stage<Dome> {
        source::pretend();
        source::still();
        let mut s = Stage::shell(crate::shell(), Room::default(), 1.0);
        assert!(s.wait(Duration::from_secs(5), |s| s.live.data.settings.lupa_face_size > 0.0));
        s
    }

    fn tell(s: &mut Stage<Dome>, f: impl FnOnce(&mut Told) + 'static) { s.act(|s, act| { f(&mut s.live.data.lupa); changed(s, act) }); s.settle() }

    #[test]
    fn it_opens_takes_words_and_leaves() {
        let mut s = stage();
        s.act(toggle);
        s.settle();
        assert!(s.is_open(LUPA.id()));
        s.type_text("hello");
        assert_eq!(s.state().lupa.typed.text(), "hello");
        s.key(Key::Escape);
        assert!(!s.is_open(LUPA.id()));
    }

    #[test]
    fn a_question_is_centred_and_escape_answers_it() {
        let mut s = stage();
        tell(&mut s, |l| { l.state = "acting".into(); l.busy = true; l.face = "blocked".into(); l.confirm = Some(Asked { id: 3, text: "Go on?".into(), want: "yes".into(), ..Asked::default() }) });
        assert!(s.is_open(LUPA.id()) && s.rect("lupa Yes").is_some() && s.rect("lupa card").is_some());
        s.key(Key::Escape);
        assert!(s.is_open(LUPA.id()), "it waits for the answer to come back");
        assert!(holds(s.state()));
    }

    #[test]
    fn it_moves_out_of_the_way_of_what_it_points_at() {
        let mut s = stage();
        s.act(toggle);
        s.settle();
        let home = s.rect("lupa").unwrap();
        tell(&mut s, |l| {
            l.marks = vec![Spot { x: 600.0, y: 80.0, w: 80.0, h: 40.0, ..Spot::default() }];
            l.bubble = Some(Hint { text: "Here".into(), guide: true, r#box: Some(Spot { x: 700.0, y: 60.0, w: 200.0, h: 80.0, side: "right".into() }), target: Some(l.marks[0].clone()), to: None });
        });
        let away = s.rect("lupa").unwrap();
        assert!(away[2] < home[2] && away[1] > home[1], "{home:?} {away:?}");
        assert!(s.is_open(GUIDE.id()) && s.rect("lupa bubble").is_some() && s.rect("lupa mark 0").is_some() && s.rect("lupa hand").is_some());
        tell(&mut s, |l| { l.marks = vec![]; l.bubble = None });
        assert!(!s.is_open(GUIDE.id()));
    }

    #[test]
    fn placed_choices_are_answered_where_they_stand() {
        let mut s = stage();
        let spot = Spot { x: 300.0, y: 500.0, w: 200.0, h: 80.0, side: "below".into() };
        tell(&mut s, move |l| { l.busy = true; l.face = "blocked".into(); l.confirm = Some(Asked { id: 4, want: "pick".into(), text: "Which?".into(), placed: vec![Choice { label: "Buy".into(), bubble: Some(spot) }], ..Asked::default() }) });
        let at = s.rect("lupa Buy").unwrap();
        assert!(at[0] > 300.0 && at[0] < 500.0 && at[1] >= 500.0, "{at:?}");
    }

    #[test]
    fn super_moves_it() {
        let mut s = stage();
        s.act(toggle);
        s.settle();
        let [x, y, ..] = s.rect("lupa").unwrap();
        s.lift(true);
        s.hold(x + 40.0, y + 40.0);
        s.move_to(x - 60.0, y + 140.0);
        s.release(x - 60.0, y + 140.0);
        s.lift(false);
        assert_eq!(s.rect("lupa").map(|r| (r[0], r[1])), Some((x - 100.0, y + 100.0)));
    }
}
