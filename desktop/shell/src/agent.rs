use crate::{Dome, color, data::{Job, Ring}, effect, line, mood, motion, panel, size, space, text, widgets};
use kit::{Act, Box, Color, Face, FaceMotion, Field, Icon, Image, Input, Key, Node, Part, Picture, Place, Popup, Press, Shader, Size, Text, Ui};
use source::json;
use std::{cell::RefCell, collections::HashMap};

pub const AGENT: Popup<Dome> = panel::popup("agent", agent, size::AGENT).stands(panel::last).on_show(shown);

const ROWS: usize = 3;
const FRAMES: [&str; 10] = ["\u{280b}", "\u{2819}", "\u{2839}", "\u{2838}", "\u{283c}", "\u{2834}", "\u{2826}", "\u{2827}", "\u{2807}", "\u{280f}"];

macro_rules! marks { ($($name:literal)*) => { fn mark(name: &str) -> Option<&'static [u8]> { match name { $($name => Some(include_bytes!(concat!("../assets/providers/", $name, ".svg"))),)* _ => None } } } }
marks!("alibabacloud" "amazonaws" "anthropic" "claude" "codex" "cursor" "deepseek" "githubcopilot" "google" "huggingface" "kimi" "microsoftazure" "mistralai" "nvidia" "ollama" "openai" "opencode" "openrouter" "perplexity" "vercel" "x");

#[derive(Default)]
pub struct Agent { pub face: FaceMotion, open: bool, up: bool, plan: bool, name: Field, known: String, dismissed: String, from: [usize; 2], marks: RefCell<HashMap<(String, u32), Option<Picture>>> }

fn title(s: &Dome) -> String {
    let d = &s.live.data;
    if d.agent_name.is_empty() { d.settings.agent_panel_title.clone() } else { d.agent_name.clone() }
}

fn shown(s: &mut Dome, on: bool, _: &mut Act) {
    s.agent.open = on;
    s.link.say(json!({ "gaze": on }));
    if on { s.link.say(json!({ "refresh": true })) } else { rename(s) }
}

pub fn changed(s: &mut Dome) {
    if s.live.up && !std::mem::replace(&mut s.agent.up, s.live.up) && s.agent.open { s.link.say(json!({ "gaze": true })) }
    s.agent.up = s.live.up;
    let d = &s.live.data;
    s.agent.face.feel(mood(d.state()));
    for (from, all) in s.agent.from.iter_mut().zip([&d.opencode.working, &d.opencode.done]) { *from = (*from).min(all.len().saturating_sub(ROWS)) }
    let now = title(s);
    if now != s.agent.known { s.agent.name.set(&now); s.agent.known = now }
}

fn rename(s: &mut Dome) {
    let now = title(s);
    if s.agent.name.text() != now { s.link.command("agentName", json!({ "set": s.agent.name.text() })) }
    s.agent.name.set(&now);
}

pub fn logo(s: &Dome, ui: &Ui<Dome>, name: &str, size: Size, across: f32) -> Option<Image> {
    let pixels = (across * ui.scale()).round() as u32;
    let made = s.agent.marks.borrow_mut().entry((name.into(), pixels)).or_insert_with(|| Picture::decode(mark(name)?, pixels).map_err(|why| eprintln!("{why}")).ok()).clone();
    made.map(|p| Image::new(&p).square(size))
}

fn spinner() -> Text { Text::moving(motion::SPIN, |n| FRAMES[n as usize % FRAMES.len()].into()).style(text::LABEL) }

fn cross(s: &Dome, key: String) -> Press<Dome> {
    panel::sign("Dismiss", &s.live.data.settings.icon_close, size::AGENT_CLOSE, size::AGENT_CROSS, color::MUTED, true).key(key)
}

fn row(s: &Dome, ui: &Ui<Dome>, job: &Job, done: bool) -> Node<Dome> {
    let set = &s.live.data.settings;
    let ink = if done { color::MUTED } else if job.working { color::TEXT } else { color::URGENT };
    let glyph = if done { &set.agent_icon_done } else if job.question { &set.agent_icon_question } else { &set.agent_icon_close };
    let sign: Node<Dome> = if job.working && !done { spinner().into() } else { Icon::glyph(glyph.as_str()).size(size::GLYPH).color(ink).into() };
    let logo = logo(s, ui, &job.icon, size::AGENT_MARK, 15.0);
    let gap = if logo.is_some() { space::AGENT_GAP } else { space::AGENT_WORK };
    let id = job.id.clone();
    let away = (done || job.failed && !job.working && !job.question).then(|| Box::row().pad_left(space::AGENT_GAP).child(cross(s, format!("dismiss {id}")).on_press(move |s: &mut Dome, _| s.link.say(json!({ "dismiss": id })))));
    Box::row().fill_width().height(size::AGENT_LINE).child(Box::row().center().width(size::AGENT_SIGN).height(size::AGENT_LINE).child(sign)).children(logo.map(|l| Box::row().pad_left(space::AGENT_TITLE).child(l)))
        .child(Box::row().grow().pad_left(gap).child(panel::label(job.title.as_str()).color(ink).grow())).children(away).key(format!("job {}", job.id)).into()
}

fn list(s: &Dome, ui: &Ui<Dome>, title: &str, all: &[Job], which: usize) -> Press<Dome> {
    let last = all.len().saturating_sub(ROWS);
    let rows = all.iter().skip(s.agent.from[which].min(last)).take(ROWS).map(|j| row(s, ui, j, which == 1));
    let inside = Box::column().fill_width().gap(space::AGENT_TITLE).child(Box::row().height(size::LABEL).child(panel::label(title).color(color::MUTED))).child(Box::column().fill_width().height(size::AGENT_LIST).along(Place::Start).gap(space::AGENT_ROW).children(rows));
    Press::bare(title, inside).pointer_only().on_notch(move |s: &mut Dome, by, _| s.agent.from[which] = s.agent.from[which].saturating_add_signed(by as isize).min(last))
}

fn ring(s: &Dome, ui: &Ui<Dome>, r: &Ring) -> Box<Dome> {
    let set = &s.live.data.settings;
    let ink = if r.percent >= set.agent_ring_alarm_percent { color::URGENT } else { color::WARN };
    let arc = Shader::new(effect::RING).color(ink).values([r.percent / 100.0, set.agent_ring_width, 0.0, 0.0]).fill();
    let logo = logo(s, ui, &r.icon, size::RING_MARK, (set.agent_ring_size / 2.0).round());
    Box::layers().square(size::RING).child(Box::row().fill().border(line::RING, color::DIM)).child(arc).child(Box::row().fill().center().children(logo)).key(format!("ring {}", r.title))
}

fn tasks(s: &Dome, ui: &Ui<Dome>) -> Box<Dome> {
    let (d, set) = (&s.live.data, &s.live.data.settings);
    let rings = (!d.subscriptions.rings.is_empty()).then(|| Box::row().pad_bottom(space::AGENT_WORK).gap(space::RING_GAP).children(d.subscriptions.rings.iter().map(|r| ring(s, ui, r))));
    Box::column().fill_width().children(rings).child(list(s, ui, &set.agent_working_text, &d.opencode.working, 0)).child(Box::column().fill_width().pad_top(space::AGENT_GAP).child(list(s, ui, &set.agent_done_title, &d.opencode.done, 1)))
}

fn line(inside: impl Into<Node<Dome>>) -> Box<Dome> { Box::row().fill_width().height(size::LABEL).child(inside) }

fn plans(s: &Dome, ui: &Ui<Dome>) -> Box<Dome> {
    let d = &s.live.data;
    let mut all = Box::column().fill_width().gap(space::AGENT_GAP);
    for p in &d.subscriptions.plans {
        all = all.child(line(Box::row().fill_width().gap(space::AGENT_GAP).children(logo(s, ui, &p.icon, size::PLAN_MARK, 18.0)).child(panel::label(p.title.as_str()).grow())));
        if !p.failure.is_empty() { all = all.child(line(panel::label(p.failure.as_str()).color(color::MUTED).grow())) }
        for l in &p.limits {
            let full = l.percent >= 90.0;
            let (ink, words) = if full { (color::URGENT, color::URGENT) } else { (color::TEXT, color::MUTED) };
            let meter = Box::row().grow().pad_left(space::LIMIT_GAP).pad_right(space::LIMIT_FAR).child(panel::meter(l.percent / 100.0, ink));
            all = all.child(line(Box::row().fill_width().child(panel::label(l.title.as_str()).width(size::LIMIT_NAME)).child(meter).child(panel::value(format!("{:.0}%", l.percent.round())).color(words).width(size::LIMIT_SHARE)).child(Box::row().pad_left(space::AGENT_GAP).child(panel::value(l.left.as_str()).color(color::MUTED).width(size::LIMIT_LEFT)))));
        }
    }
    let why = if d.opencode.usage_error.is_empty() { &d.codex.failure } else { &d.opencode.usage_error };
    let why = (d.subscriptions.plans.is_empty() && !why.is_empty() && why != "expired").then(|| line(panel::label(why.as_str()).color(color::MUTED).grow()));
    all.children(why)
}

fn tab(s: &Dome, words: &str, plan: bool) -> Press<Dome> {
    let (on, at) = (s.agent.plan == plan, usize::from(plan));
    let ink = if on || s.slot == Some(("agent", at)) { color::TEXT } else { color::MUTED };
    let under = Box::column().fill().along(Place::End).child(Box::row().fill_width().height(size::TAB_UNDER).color(if on { color::TEXT } else { color::CLEAR }));
    Press::new(words, Box::layers().height(size::BAND).child(panel::label(words).color(ink)).child(under)).hover_color(color::CLEAR).held_color(color::CLEAR)
        .on_hover(move |s: &mut Dome, on, _| if on { s.slot = Some(("agent", at)) } else if s.slot == Some(("agent", at)) { s.slot = None })
        .on_press(move |s: &mut Dome, _| s.agent.plan = plan)
}

fn head(s: &Dome, ui: &Ui<Dome>) -> Box<Dome> {
    let (d, set) = (&s.live.data, &s.live.data.settings);
    let state = d.state();
    let words = match state { "listening" => &set.lupa_listening, "thinking" => &set.lupa_thinking, "working" => &set.agent_working_text, "blocked" => &set.agent_blocked_text, "error" => &set.agent_error_text, "done" => &set.lupa_done, "controlling" => &set.lupa_controlling, _ => &set.agent_idle_text };
    let ink: Color = if state == "error" { color::URGENT } else { color::MUTED };
    let skin = widgets::skin(s);
    let face = Face::new(&s.agent.face, &skin);
    let face = match &d.gaze { Some(at) => { let (x, y) = ui.corner(); face.watches(at.x - x, at.y - y) } None => face };
    let name = Input::new("Agent name", &s.agent.name, |s: &mut Dome| &mut s.agent.name).bare().style(text::LABEL).on_submit(|s, _| rename(s)).on_leave(|s, _| rename(s)).on_key(|_, key, act| { let out = *key == Key::Escape; if out { act.blur() } out });
    let row = || Box::row().fill_width().height(size::AGENT_LINE);
    let detail = (!d.opencode.detail.is_empty() && d.opencode.detail != s.agent.dismissed).then(|| {
        let away = cross(s, "dismiss detail".into()).on_press(|s: &mut Dome, _| {
            s.agent.dismissed = s.live.data.opencode.detail.clone();
            s.link.command("opencode", json!({ "dismissFailure": s.agent.dismissed }));
        });
        row().gap(space::AGENT_GAP).child(panel::label(d.opencode.detail.as_str()).color(color::MUTED).shrink()).child(away)
    });
    let state = row().gap(space::AGENT_SPIN).children((state == "working").then(spinner)).child(panel::label(words.as_str()).color(ink).grow());
    let names = Box::column().grow().least_height(size::AGENT_FACE).along(Place::Middle).gap(space::AGENT_ROW).child(row().child(name)).child(state).children(detail);
    Box::row().fill_width().across(Place::Start).gap(space::AGENT_FACE).child(Box::row().square(size::AGENT_FACE).child(face.fill())).child(names)
}

fn agent(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let (d, set) = (&s.live.data, &s.live.data.settings);
    let tabs = Box::column().fill_width().pad_top(space::AGENT_TABS).child(Box::row().gap(space::CHIP).child(tab(s, &set.agent_tasks_title, false)).child(tab(s, &set.agent_plan_title, true))).child(Box::row().fill_width().height(size::HAIR).color(color::DIM));
    let count = d.subscriptions.plans.iter().map(|p| 1 + usize::from(!p.failure.is_empty()) + p.limits.len()).sum::<usize>();
    let work = if s.agent.plan {
        let rings = (!d.subscriptions.rings.is_empty()).then(|| Box::column().pad_bottom(space::AGENT_WORK).child(Box::row().height(size::RING)));
        let list = || Box::column().gap(space::AGENT_TITLE).child(Box::row().height(size::LABEL)).child(Box::row().height(size::AGENT_LIST));
        Box::row().fill_width().across(Place::Start).child(Box::column().children(rings).child(list()).child(Box::column().pad_top(space::AGENT_GAP).child(list()))).child(plans(s, ui))
    } else {
        Box::row().fill_width().across(Place::Start).child(Box::column().gap(space::AGENT_GAP).children((0..count).map(|_| Box::row().height(size::LABEL)))).child(tasks(s, ui))
    };
    Box::column().pad(space::PANEL_PAD).child(head(s, ui)).child(tabs).child(Box::column().fill_width().pad_top(space::AGENT_WORK).child(work)).into()
}
