use crate::{home, screen, Dome, Hearing, Lupa, Page, pages, Row, Step, Tab, chat::{Chat, Question}, look::*};
use dome_core::{Plan, front::{PERIODS, percent, plural, price, short, since}};
use rune::{Color, Cx, El, PointerEvent, ScrollSpec, TextStyle, Transition, Tx, col, el, row, secret_input, text_input};
use kit::{Face, Skin};

pub const MOST: usize = 60;
const REACH: f32 = 417.0;
pub const BAR: f32 = 44.0;
pub const PART: f32 = 84.0;
const RED: u32 = 0xffe1e1;
const BLOOD: u32 = 0x4d0d0d;

pub const FONT: &str = "SF Pro Rounded, .SF NS Rounded, Nunito, system-ui";

fn pill(s: &Lupa, k: &Look) -> Option<El> {
    let (fill, ink, say, act): (Color, Color, &str, Option<(&str, fn(&mut Lupa))>) =
        if s.seeking { (k.field, k.on, "Looking for your PC", None) }
        else if matches!(s.step, Step::Joining) { (k.field, k.on, "Pairing", Some(("Cancel", Lupa::leave))) }
        else if s.hearing != Hearing::Off { (k.field, k.on, if s.hearing == Hearing::On { "Listening" } else { "Writing it down" }, Some(("Cancel", Lupa::hush))) }
        else if s.down { (Color::srgb(RED), Color::srgb(BLOOD), "Can't reach your PC", Some(("Try again", Lupa::retry))) }
        else if s.slow { (k.field, k.on, "Slow connection", None) }
        else if s.chat.question.is_some() { (Color::WHITE, k.on, "Waiting for you", None) }
        else if s.chat.busy() { (k.field, k.on, s.chat.doing(), Some(("Stop", Lupa::stop))) }
        else { return None };
    let p = row().key("pill").role("status").min_h(40.0).py(4.0).pl(PAD).pr(if act.is_some() { 4.0 } else { PAD }).gap(PAD).center_y().max_w_full().radius(20.0).fill(fill).shadow(8.0, 24.0, k.shade).child(words(say, BODY, ink).truncate());
    Some(match act { Some((label, f)) => p.child(full("act", label, ink, fill, k).on_press(move |s: &mut Dome| f(s))), None => p })
}

fn she(face: Face, side: f32) -> El { El::from(kit::Node::<Dome>::from(face)).size(side, side) }

fn stage(s: &Lupa, k: &Look, home: bool, room: f32) -> El {
    let f = if home { room.min(440.0) } else { 200.0 };
    let why = if !s.why.is_empty() { s.why.as_str() } else if !s.chat.error.is_empty() { &s.chat.error } else if s.down && !s.seeking { "It may be off, asleep or not online. Your chat is still here." } else {
        match s.step { Step::Link => "On your PC, open Dome and make a link in Settings.", _ => "" }
    };
    let mut c = col().key("stage").w_full().items_center().gap(GAP).pt(PAD).px(PAD)
        .child(she(Face::new(&s.face, &Skin::default()).shadow(), f).key("face").inert().mt(-f * 0.26).mb(-f * 0.24));
    match pill(s, k) { Some(p) => c = c.child(p), None => {} }
    if !why.is_empty() { c = c.child(words(why, SMALL, k.ink.alpha(0.74)).wrap().max_w(NARROW).key("why")) }
    c
}

fn card(q: &Question, k: &Look) -> El {
    let mut keys = row().gap(GAP).flex_wrap();
    if q.fill { keys = keys.child(words("Type your answer below.", SMALL, k.on.alpha(0.74))) }
    else if q.choices.is_empty() {
        keys = keys.child(full("yes", "Yes", k.on, Color::WHITE, k).on_press(|s: &mut Dome| s.answer(Some(String::new()))));
    } else {
        for (i, label) in q.choices.iter().enumerate() {
            let said = label.clone();
            keys = keys.child(full(&format!("choice-{i}"), label, k.on, Color::WHITE, k).on_press(move |s: &mut Dome| s.answer(Some(said.clone()))));
        }
    }
    keys = keys.child(quiet("no", "No", k.on, k).on_press(|s: &mut Dome| s.answer(None)));
    col().key("question").w(480.0).max_w_full().mt(SPACE).padding(PAD).gap(PAD).radius(20.0).fill(Color::WHITE).shadow(8.0, 24.0, k.shade).child(words(q.q.as_str(), BODY, k.on).wrap()).child(keys)
}

#[derive(Clone, Copy, PartialEq)]
enum Side { Me, Her, Bad, Note }

fn said(s: &Chat) -> Vec<(String, Side, &str)> {
    let mut out = vec![];
    let told = |out: &mut Vec<_>, i: usize| for (n, a) in s.answered.iter().enumerate().filter(|a| a.1.0 == i) { out.push((format!("told-{n}"), Side::Her, a.1.as_str())) };
    told(&mut out, 0);
    for (i, t) in s.turns.iter().enumerate() {
        out.push((format!("me-{i}"), Side::Me, t.text.as_str()));
        told(&mut out, i + 1);
        for (j, text) in t.said.iter().enumerate() { out.push((format!("her-{i}-{j}"), if t.failed() && j + 1 == t.said.len() { Side::Bad } else { Side::Her }, text)) }
        if let Some(e) = t.ending().filter(|_| !t.failed() || t.said.is_empty()) { out.push((format!("end-{i}"), if t.failed() { Side::Bad } else { Side::Note }, e)) }
    }
    out.retain(|m| !m.2.trim().is_empty());
    out
}

fn group(all: &[(String, Side, &str)], k: &Look) -> El {
    let side = all[0].1;
    let end = |n: usize| if n == 0 || n == all.len() { 20.0 } else { 0.0 };
    let one = |n: usize, text: &str| match side {
        Side::Me => bubble(text, k.mine, k.ink, [20.0, end(n), end(n + 1), 20.0]).self_end().origin(1.0, 1.0).transition(Transition::offset(0.0, 40.0).combined(Transition::scale(0.9)).combined(Transition::opacity())),
        Side::Her | Side::Bad => {
            let (fill, ink) = if side == Side::Bad { (Color::srgb(RED), Color::srgb(BLOOD)) } else { (Color::WHITE, k.on) };
            bubble(text, fill, ink, [end(n), 20.0, 20.0, end(n + 1)]).self_start().transition(Transition::offset(0.0, PAD).combined(Transition::opacity()))
        }
        Side::Note => words(text, SMALL, k.ink.alpha(0.74)).self_end(),
    };
    let g = all.iter().enumerate().fold(col().key(format!("group-{}", all[0].0)).w_full().mt(if side == Side::Me { SPACE } else { GAP }), |g, (n, m)| g.child(one(n, m.2).key(m.0.clone())));
    if matches!(side, Side::Her | Side::Bad) { g.drop_shadow(0.0, 8.0, 24.0, k.shade) } else { g }
}

fn thread(s: &Lupa, k: &Look, room: f32, (top, low): (f32, f32)) -> El {
    let mut all = said(&s.chat);
    let asked = if s.chat.question.is_some() { all.len() } else { 0 };
    all.extend(s.chat.queue.iter().enumerate().map(|(j, t)| (format!("me-{}", s.chat.turns.len() + j), Side::Me, t.as_str())));
    let (before, after) = all.split_at(asked);
    let add = |c: El, part: &[(String, Side, &str)]| part.chunk_by(|a, b| a.1 == b.1).fold(c, |c, g| c.child(group(g, k)));
    let mut c = add(col().w(COLUMN.min(room)).pt(top).pb(low), before);
    if let Some(q) = &s.chat.question { c = c.child(card(q, k)) }
    col().key("thread").role("log").label("Chat with Lupa").w_full().h_full().absolute(0.0, 0.0).items_center().scroll(ScrollSpec::stick_bottom()).child(add(c, after))
}

fn chip(key: &str, k: &Look, art: El, label: &str, open: bool, bad: bool) -> El {
    let mut c = row().key(key.to_string()).role("button").h(32.0).px(GAP).gap(GAP).radius(16.0).center_y().focusable(true).focus_ring(2.0, 2.0, k.spot)
        .hover(k.on.alpha(0.10)).press(k.on.alpha(0.16)).child(art).child(words(label, SMALL, k.on));
    if open { c = c.fill(k.on.alpha(0.10)) }
    if bad { c = c.child(el().size(8.0, 8.0).radius(4.0).fill(Color::srgb(0xd92d32))) }
    c
}

fn tab(s: &Lupa, k: &Look, t: Tab, art: El, label: &str, bad: bool) -> El {
    let open = s.shown() == Some(t);
    chip(&format!("{t:?}"), k, art, label, open, bad).expanded(open).on_press(move |s: &mut Dome| s.toggle(t))
}

pub fn segments(key: &'static str, label: &str, names: Vec<&'static str>, on: usize, k: &Look, go: fn(&mut Dome, usize)) -> El { parts(key, label, names, on, PART, k, go) }

pub fn parts(key: &'static str, label: &str, names: Vec<&'static str>, on: usize, part: f32, k: &Look, go: fn(&mut Dome, usize)) -> El {
    let thumb = el().key("thumb").matched(key).matched_in_place().size(part, 32.0).radius(16.0).fill(k.on).inert().absolute(on as f32 * part, 0.0);
    let all = row().key(key).role("radiogroup").label(label).w(names.len() as f32 * part).h(32.0).radius(16.0).fill(k.on.alpha(0.10)).child(thumb);
    names.into_iter().enumerate().fold(all, |r, (i, name)| r.child(row().key(name).role("radio").a11y_selected(on == i).w(part).h(32.0).center().radius(16.0).focusable(true).focus_ring(2.0, 2.0, k.spot)
        .child(words(name, SMALL, if on == i { k.field } else { k.on })).on_press(move |s: &mut Dome| go(s, i))))
}

fn slider(s: &Lupa, k: &Look) -> El { segments("side", "Where the model runs", vec!["Cloud", "Local"], usize::from(s.local()), k, |s, i| s.slide(i == 1)) }

fn pick(i: usize, on: usize, k: &Look) -> El {
    let r = row().key(format!("pick-{i}")).role("button").mx(-GAP).px(GAP).h(32.0).gap(GAP).center_y().radius(16.0).hover(k.on.alpha(0.10)).press(k.on.alpha(0.16));
    if i == on { r.fill(k.on.alpha(0.10)) } else { r }
}

fn login(id: &str, name: &str, note: &str, k: &Look, end: Option<El>) -> El { row().w_full().gap(PAD).center_y().child(brand(id, name, k.on)).child(line(name, note, k, end).grow(1.0).min_w(0.0)) }

fn sure_key(s: &Lupa, k: &Look, id: &str) -> El {
    let sure = s.sure_key.as_deref() == Some(id);
    let who = id.to_string();
    if sure { button(&format!("drop-{id}"), "Remove it?", Color::srgb(0xb3261e), Color::WHITE, k) } else { quiet(&format!("drop-{id}"), "Remove", k.on, k) }.on_press(move |s: &mut Dome| if s.sure_key.as_ref() == Some(&who) { s.sure_key = None; s.drop_key(&who) } else { s.sure_key = Some(who.clone()) })
}

pub fn faint(s: impl Into<String>, k: &Look) -> El { words(s, SMALL, k.on.alpha(0.74)).wrap() }

fn sure(s: &Lupa, k: &Look, id: u64, name: &'static str, verb: &str, key: &str) -> El {
    let b = if s.sure == Some(id) { button(&format!("{key}-{id}"), &format!("{verb} it?"), Color::srgb(0xb3261e), Color::WHITE, k) } else { quiet(&format!("{key}-{id}"), verb, k.on, k) };
    b.on_press(move |s: &mut Dome| s.surely(id, name))
}

fn record(s: &Lupa, k: &Look, r: &Row, history: bool) -> El {
    let (id, pinned, one) = (r.id, r.pinned, r.clone());
    let mut c = col().key(format!("row-{id}")).w_full().child(words(r.title.as_str(), TITLE, k.on).wrap().max_lines(2));
    if !r.text.is_empty() && r.text != r.title { c = c.child(words(r.text.as_str(), SMALL, k.on).wrap().max_lines(4)) }
    if !r.note.is_empty() { c = c.child(faint(if pinned { format!("Kept. {}", r.note) } else { r.note.clone() }, k)) }
    let mut keys = row().gap(GAP).mt(GAP).flex_wrap();
    if history { let text = r.title.clone(); keys = keys.child(quiet(&format!("again-{id}"), "Ask again", k.on, k).on_press(move |s: &mut Dome| s.again(&text))) }
    keys = keys.child(quiet(&format!("keep-{id}"), if pinned { "Don't keep" } else { "Keep" }, k.on, k).on_press(move |s: &mut Dome| s.act("pin", serde_json::json!({"id": id, "pinned": !pinned}))));
    if r.editable { keys = keys.child(quiet(&format!("correct-{id}"), "Correct", k.on, k).on_press(move |s: &mut Dome| s.correct(&one))) }
    c.child(keys.child(sure(s, k, id, "forget", "Forget", "forget")))
}

fn periods(s: &Lupa, k: &Look) -> El {
    let on = PERIODS.iter().position(|p| p.0 == s.shelf.days).unwrap_or(0);
    segments("period", "Time", PERIODS.iter().map(|p| p.1).collect(), on, k, |s, i| s.period(PERIODS[i].0))
}

fn called(s: &Lupa, name: &str) -> String {
    let id = name.rsplit('/').next().unwrap_or(name);
    s.chat.models.iter().find(|m| m.id.rsplit('/').next() == Some(id)).map_or(id, |m| &m.name).to_string()
}

fn usage(s: &Lupa, k: &Look) -> Vec<El> {
    let (u, t) = (&s.shelf.usage, &s.shelf.usage.total);
    if !s.shelf.ready { return vec![faint("Looking", k)] }
    if t.tokens() == 0 { return vec![faint("Nothing used in this time.", k)] }
    let mut about = format!("{}, {}% from cache", plural(t.requests, "request"), percent(t.cached, t.input));
    if t.cost > 0.0 { about += &format!(", about {}", price(t.cost)) }
    let most = u.bars.iter().map(|b| b.tokens).max().unwrap_or(0).max(1);
    let bars = u.bars.iter().fold(row().w_full().h(96.0).gap(if u.bars.len() > 12 { 4.0 } else { GAP }).items_end(), |r, b| {
        let h = if b.tokens == 0 { 4.0 } else { (96.0 * b.tokens as f32 / most as f32).max(8.0) };
        r.child(el().grow(1.0).min_w(0.0).h(h).radius(if u.bars.len() > 12 { 2.0 } else { GAP }).fill(if b.tokens == 0 { k.on.alpha(0.10) } else if b.tokens == most { k.spot } else { k.spot.alpha(0.5) }).label(format!("{}, {} tokens", b.label, short(b.tokens))))
    });
    let ends = |b: Option<&dome_core::front::Bar>| faint(b.map_or(String::new(), |b| b.label.clone()), k);
    let mut out = vec![
        col().w_full().child(row().gap(GAP).items_baseline().child(words(short(t.tokens()), TextStyle::new(32.0, 700.0), k.on)).child(words("tokens", BODY, k.on))).child(faint(about, k)),
        col().w_full().gap(GAP).child(bars).child(row().w_full().child(ends(u.bars.first())).child(el().grow(1.0)).child(ends(u.bars.last()))),
    ];
    for m in &u.models {
        let (name, share) = (called(s, &m.name), m.tokens() as f32 / t.tokens() as f32);
        let mut note = plural(m.requests, "request");
        if m.cost > 0.0 { note += &format!(", {}", price(m.cost)) }
        let track = row().w_full().h(4.0).radius(2.0).fill(k.on.alpha(0.10)).child(el().h(4.0).w_frac(share.max(0.01)).radius(2.0).fill(k.spot));
        let top = row().w_full().gap(GAP).child(words(name.as_str(), BODY, k.on).truncate().grow(1.0).min_w(0.0)).child(words(format!("{}, {}%", short(m.tokens()), percent(m.tokens(), t.tokens())), SMALL, k.on));
        out.push(row().w_full().gap(PAD).center_y().child(mark(&name, k.on)).child(col().grow(1.0).min_w(0.0).gap(4.0).child(top).child(track).child(faint(note, k))));
    }
    out
}

pub fn line(title: &str, note: &str, k: &Look, end: Option<El>) -> El {
    let mut w = col().grow(1.0).min_w(0.0).child(words(title, TITLE, k.on).truncate());
    if !note.is_empty() { w = w.child(words(note, SMALL, k.on.alpha(0.74)).wrap()) }
    let r = row().w_full().gap(GAP).center_y().child(w);
    match end { Some(e) => r.child(e), None => r }
}

fn sheet(s: &Lupa, k: &Look, tab: Tab, tall: f32, home: bool) -> El {
    let offline = s.down;
    let (title, tip) = match tab {
        Tab::Model => ("Model", if s.local() { "Local models run on your PC. Nothing is sent away, and Lupa doesn't remember what was said." } else { "Used from your next message on." }),
        Tab::Logins => ("Logins", "Your keys are kept on the PC that runs Lupa, for your account only."), Tab::Chats => ("Earlier chats", ""), Tab::Jobs => ("Planned jobs", "To add one, tell Lupa what to do and when."), Tab::Computer => ("Computer", ""),
        Tab::Commands => ("Commands", ""),
        Tab::Memory => ("Memory", "What Lupa knows. Type to search."), Tab::History => ("History", "What you asked before. Type to search."), Tab::Usage => ("Usage", ""),
    };
    let adding = s.adding.as_ref().map(|a| format!("{} API key", a.1));
    let title = adding.as_deref().unwrap_or(title);
    let mut top = row().w_full().h(32.0).center_y().child(words(title, TITLE, k.on).grow(1.0));
    if tab == Tab::Model && s.chat.plan != Some(Plan::Off) {
        top = top.gap(GAP).child(slider(s, k)).child(quiet("logins", "Logins", k.on, k).on_press(|s: &mut Dome| s.toggle(Tab::Logins)));
    }
    if tab == Tab::Usage { top = top.gap(GAP).child(periods(s, k)) }
    if matches!(tab, Tab::Memory | Tab::History | Tab::Usage | Tab::Logins | Tab::Chats) { top = top.child(quiet("close", "Close", k.on, k).on_press(|s: &mut Dome| s.close())) }
    let mut c = col().key("sheet").role("dialog").label(title).w_full().max_h(tall).gap(PAD).px(GAP).pt(if home { PAD } else { GAP }).pb(if home { GAP } else { PAD }).scroll(ScrollSpec { stick_bottom: false }).scroll_edge_fade(SPACE).child(top);
    match tab {
        Tab::Model => {
            let found = s.found_models();
            let (mut list, mut from) = (col().w_full(), "");
            for (i, m) in found.iter().take(MOST).enumerate() {
                if m.from != from { list = list.child(row().key(format!("from-{}", m.by)).h(32.0).gap(GAP).center_y().mt(if from.is_empty() { 0.0 } else { GAP }).child(brand(&m.by, &m.from, k.on.alpha(0.74))).child(words(m.from.as_str(), SMALL, k.on.alpha(0.74)))) }
                from = &m.from;
                let (id, now) = (m.id.clone(), m.id == s.chat.model.id);
                let r = pick(i, s.pick, k).child(mark(&m.name, k.on)).child(words(m.name.as_str(), BODY, k.on).truncate().grow(1.0).min_w(0.0));
                list = list.child(if now { r.child(words("In use", SMALL, k.on.alpha(0.74))) } else { r }.on_press(move |s: &mut Dome| s.choose(&id)));
            }
            if found.is_empty() { list = list.child(faint(if !s.shelf.query.is_empty() { "Nothing found." } else if s.local() { "No local model on your PC." } else { "No cloud model yet. Log in to a provider first." }, k)) }
            if found.len() > MOST { list = list.child(faint(format!("{} more. Type to find them.", found.len() - MOST), k).mt(GAP)) }
            c = c.child(list);
        }
        Tab::Logins if s.adding.is_some() => {}
        Tab::Logins => {
            let plan = match s.chat.plan { Some(Plan::In) => Some(("Signed in", "Log out", "out")), Some(Plan::Waiting) => Some(("Finish signing in on your PC", "Cancel", "out")), Some(Plan::Out) => Some(("Use your ChatGPT plan. The browser opens on your PC", "Log in", "in")), _ => None };
            let q = s.shelf.query.to_lowercase();
            if let Some((note, label, go)) = plan.filter(|_| "chatgpt".contains(&q)) { c = c.child(login("chatgpt", "ChatGPT plan", note, k, Some(quiet("plan", label, k.on, k).on_press(move |s: &mut Dome| s.act("plan", serde_json::json!({"do": go})))))) }
            let mut all: Vec<_> = s.chat.logins.iter().filter(|l| format!("{} {}", l.name, l.id).to_lowercase().contains(&q)).collect();
            all.sort_by_key(|l| (!l.set && !l.mine, !known(&l.id)));
            for l in all.iter().take(MOST) {
                let (id, name) = (l.id.clone(), l.name.clone());
                let end = if l.mine { sure_key(s, k, &l.id) } else if l.set { row().h(32.0).center_y().child(words("On", SMALL, k.on.alpha(0.74))) } else { quiet(&format!("add-{id}"), "Add key", k.on, k).on_press(move |s: &mut Dome| s.add(&id, &name)) };
                c = c.child(login(&l.id, &l.name, if l.mine { "Your key is on your PC" } else if l.set { "Set up on your PC" } else { "" }, k, Some(end)));
            }
            if all.len() > MOST { c = c.child(faint(format!("{} more. Type to find them.", all.len() - MOST), k)) }
        }
        Tab::Chats => {
            let found = s.found_chats();
            let mut list = col().w_full();
            for (i, t) in found.iter().take(MOST).enumerate() {
                let session = t.session.clone();
                list = list.child(pick(i, s.pick, k).child(words(t.title.as_str(), BODY, k.on).truncate().grow(1.0).min_w(0.0)).child(words(since(t.at), SMALL, k.on.alpha(0.74))).on_press(move |s: &mut Dome| s.resume(&session)));
            }
            c = c.child(if found.is_empty() { faint(if s.chat.chats.is_none() { "Looking" } else { "Nothing here yet." }, k) } else { list });
        }
        Tab::Jobs => {
            let hit = |j: &&Row| s.shelf.query.is_empty() || format!("{} {}", j.title, j.note).to_lowercase().contains(&s.shelf.query);
            for j in s.jobs.iter().filter(hit) { c = c.child(line(&j.title, &j.note, k, Some(sure(s, k, j.id, "jobDrop", "Remove", "drop")))) }
            if !s.jobs.iter().any(|j| hit(&j)) { c = c.child(faint("Nothing here yet.", k)) }
        }
        Tab::Computer => if let Some(pc) = &s.pc {
            c = c.child(line(&pc.name, if offline { "Can't be reached" } else { "Connected" }, k, Some(quiet("leave", "Disconnect", k.on, k).on_press(|s: &mut Dome| s.leave()))));
        },
        Tab::Commands => {
            let found = s.matches();
            let pick = s.pick.min(found.len().saturating_sub(1));
            let mut list = col().w_full();
            for (i, (name, what)) in found.into_iter().enumerate() {
                let r = row().key(format!("command-{name}")).role("button").mx(-GAP).px(GAP).py(6.0).gap(GAP).radius(16.0).hover(k.on.alpha(0.10)).press(k.on.alpha(0.16))
                    .child(words(format!("/{name}"), SMALL, k.on).w(80.0)).child(faint(what, k).grow(1.0).min_w(0.0)).on_press(move |s: &mut Dome| { s.command(&format!("/{name}")); });
                list = list.child(if i == pick { r.fill(k.on.alpha(0.10)) } else { r });
            }
            c = c.child(list);
        }
        Tab::Memory | Tab::History => {
            if !s.shelf.said.is_empty() { c = c.child(faint(s.shelf.said.as_str(), k)) }
            else if s.shelf.rows.is_empty() { c = c.child(faint(if s.shelf.ready { "Nothing here yet." } else { "Looking" }, k)) }
            for r in &s.shelf.rows { c = c.child(record(s, k, r, tab == Tab::History)) }
        }
        Tab::Usage => {
            if !s.shelf.said.is_empty() { return c.child(faint(s.shelf.said.as_str(), k)) }
            c = usage(s, k).into_iter().fold(c, El::child);
        }
    }
    if tip.is_empty() { c } else { c.child(faint(tip, k)) }
}

fn dock(s: &Lupa, k: &Look, home: bool, room: f32, tall: f32) -> El {
    let off = matches!(s.step, Step::Joining) || s.step == Step::Ready && (s.down || s.seeking);
    let (hint, go) = match &s.step { Step::Link | Step::Joining => ("dome://", "Pair"), Step::Ready if s.chat.question.as_ref().is_some_and(|q| q.fill) => ("Your answer", "Send"), Step::Ready if s.shelf.edit.is_some() => ("Correct it", "Save"), _ if s.adding.is_some() => ("", "Save"), Step::Ready if s.browsing() => ("Type to search", ""), Step::Ready => ("Ask Lupa, or type / for commands", "Send") };
    let field = text_input(&s.text, BODY).key("text").label(hint).placeholder(hint, k.on.alpha(0.72)).color(k.on).autofocus().py(12.0).max_h(168.0).grow(1.0).min_w(0.0).disabled(off).on_edit(|s: &mut Dome| &mut s.text).on_submit(|s: &mut Dome, _: &mut Tx| s.post());
    let field = match &s.adding {
        Some((_, name)) => secret_input(&s.secret, BODY).key("secret").label(format!("API key for {name}")).placeholder(format!("Paste your {name} API key"), k.on.alpha(0.72)).color(k.on).py(12.0).grow(1.0).min_w(0.0).on_secret_edit(|s: &mut Dome| &mut s.secret).on_submit(|s: &mut Dome, _: &mut Tx| s.save_key()),
        None => field,
    };
    let send = full("send", go, k.on, k.field, k).disabled(off).on_press(|s: &mut Dome| if s.adding.is_some() { s.save_key() } else { s.post() });
    let mut bx = row().key("box").w_full().min_h(48.0).pl(PAD).pr(GAP).gap(GAP).items_end().radius(24.0).fill(k.field).child(field);
    if s.step == Step::Ready && !s.browsing() {
        let on = s.hearing == Hearing::On;
        let (fill, ink) = if on { (Color::srgb(0xb3261e), Color::WHITE) } else { (k.on.alpha(0.10), k.on) };
        let label = if on { "Stop and send" } else { "Talk to Lupa" };
        bx = bx.child(row().key("mic").role("button").label(label).size(32.0, 32.0).radius(16.0).center().focusable(true).focus_ring(2.0, 2.0, k.spot).fill(fill).hover(ink.alpha(0.10)).press(ink.alpha(0.16)).mb(GAP).disabled(off).child(icon(MIC, ink)).on_press(|s: &mut Dome| s.talk()));
    }
    if !go.is_empty() { bx = bx.child(if off { send.opacity(0.6) } else { send }.mb(GAP)) }
    let d = col().key("dock").w((if home { NARROW } else { COLUMN }).min(room)).drop_shadow(0.0, 6.0, 10.0, k.shade);
    if s.step != Step::Ready { return d.child(bx) }
    let mut left = row().grow(1.0).min_w(0.0).flex_wrap();
    let m = &s.chat.model;
    left = left.child(if m.id.is_empty() { tab(s, k, Tab::Logins, brand("", "+", k.on), "Log in to a provider", false) } else { tab(s, k, Tab::Model, mark(&m.name, k.on), &m.name, false) });
    if !s.jobs.is_empty() { left = left.child(tab(s, k, Tab::Jobs, icon(JOBS, k.on), "Planned jobs", false)) }
    let mut bar = row().key("status").role("toolbar").label("Status").w_full().gap(GAP).child(left);
    if let Some(pc) = &s.pc { bar = bar.child(tab(s, k, Tab::Computer, icon(COMPUTER, k.on), &if s.down { format!("{} offline", pc.name) } else { pc.name.clone() }, s.down)) }
    let list = s.shown().map(|t| sheet(s, k, t, tall, home));
    let r = 20.0;
    let tray = col().key("tray").mx(SPACE).padding(GAP).fill(k.tray).corners(if home { [0.0, 0.0, r, r] } else { [r, r, 0.0, 0.0] });
    let parts: Vec<El> = if home { [Some(bar), list].into_iter().flatten().collect() } else { [list, Some(bar)].into_iter().flatten().collect() };
    let tray = parts.into_iter().fold(tray, El::child);
    if home { d.child(bx).child(tray) } else { d.child(tray).child(bx) }
}

pub fn view(s: &Dome, cx: &mut Cx<Dome>) -> El {
    if let Some(plate) = s.icon {
        let (w, _) = cx.window_size();
        let side = if plate { w * 0.8047 } else { w };
        let face = she(Face::still(&Skin::default(), ((120.0 - w) / 152.0).clamp(0.0, 1.0)), if plate { side * 0.8 } else { side });
        let back = el().size(side, side).center().child(face);
        return el().size(w, w).center().child(if plate { back.radius(side * 0.225).fill(Color::srgb(VIOLET.dark)) } else { back });
    }
    let k = Look::new(&VIOLET, cx.system_dark());
    let (w, h) = cx.window_size();
    if cx.is_full_screen() && s.step == Step::Ready && let Some(all) = screen::whole(s, &k) { return all }
    let side = pages::side(s, w);
    let page = if s.step != Step::Ready || s.page() == Page::Lupa { chat(s, &k, cx, w - side, h) } else if s.page() == Page::Home { home::home(s, &k) } else if s.page() == Page::Files { crate::files::files(s, &k) } else if s.page() == Page::Screen { screen::screen(s, &k) } else if s.page() == Page::Terminal { crate::term::term(s, &k) } else { pages::settings(s, &k) };
    let main = col().key("main").grow(1.0).min_w(0.0).h_full().child(page).child(pages::bar(s, &k, side > 0.0, w - side));
    let root = row().w_full().h_full().fill(k.bg);
    if side > 0.0 { root.child(pages::sidebar(s, &k, side)).child(main) } else { root.child(main) }
}

fn chat(s: &Lupa, k: &Look, cx: &mut Cx<Dome>, w: f32, h: f32) -> El {
    let room = w - PAD * 2.0;
    let home = s.step != Step::Ready || s.chat.empty() && !s.chat.busy();
    let mut root = col().w_full().h_full().items_center().on_pointer_move_local(move |s: &mut Dome, e: PointerEvent, tx: &mut Tx| {
        tx.live_only();
        s.face.look((e.x - w / 2.0) / REACH, (if home { h * 0.4 } else { 100.0 } - e.y) / REACH);
    });
    let tall = |key: &str, first: f32| cx.layout_size(key).map_or(first, |s| s[1]);
    if !home { root = root.child(thread(s, k, room, (BAR + tall("stage", 120.0), tall("dock", 96.0) + SPACE * 2.0))) }
    root = root.child(el().w_full().h(BAR));
    if home { root = root.child(el().grow(1.0)) }
    root = root.child(stage(s, k, home, room));
    if !home { root = root.child(el().grow(1.0)) }
    root = root.child(dock(s, k, home, room, (h * 0.4).min(320.0)).mt(if home { SPACE } else { 0.0 }).mb(SPACE));
    if home { root.child(el().grow(1.0)) } else { root }
}
