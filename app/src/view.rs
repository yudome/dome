use crate::{Hearing, Lupa, Row, Step, Tab, chat::Question, face, look::*};
use dome_core::{Plan, front::{PERIODS, percent, plural, price, short}};
use rune::{Color, Cx, El, PointerEvent, ScrollSpec, Tx, col, el, row, text_input};

pub const FONT: &str = "SF Pro Rounded, .SF NS Rounded, Nunito, system-ui";

fn pill(s: &Lupa, k: &Look) -> Option<El> {
    let bad = Color::srgb(0x4d0d0d);
    let (fill, ink, say, act): (Color, Color, &str, Option<(&str, fn(&mut Lupa))>) =
        if s.seeking { (k.field, k.on, "Looking for your PC", None) }
        else if matches!(s.step, Step::Joining(_)) { (k.field, k.on, "Pairing", None) }
        else if s.hearing != Hearing::Off { (k.field, k.on, if s.hearing == Hearing::On { "Listening" } else { "Writing it down" }, Some(("Cancel", Lupa::hush))) }
        else if s.chat.lost { (Color::srgb(0xffe1e1), bad, "Can't reach your PC", Some(("Try again", Lupa::retry))) }
        else if s.chat.question.is_some() { (Color::WHITE, k.on, "Waiting for you", None) }
        else if s.chat.busy() { (k.field, k.on, s.chat.doing(), Some(("Stop", Lupa::stop))) }
        else { return None };
    let p = row().key("pill").role("status").min_h(40.0).py(4.0).pl(PAD).pr(if act.is_some() { 4.0 } else { PAD }).gap(PAD).center_y().max_w_full().radius(20.0).fill(fill).shadow(8.0, 24.0, k.shade).child(words(say, BODY, ink).truncate());
    Some(match act { Some((label, f)) => p.child(full("act", label, ink, fill, k).on_press(f)), None => p })
}

fn stage(s: &Lupa, k: &Look, home: bool, room: f32) -> El {
    let f = if home { room.min(440.0) } else { 200.0 };
    let why = if !s.why.is_empty() { s.why.as_str() } else if !s.chat.error.is_empty() { &s.chat.error } else if s.chat.lost && !s.seeking { "It may be off, asleep or not online. Your chat is still here." } else {
        match s.step { Step::Address => "Which PC does Lupa live on? Type its address.", Step::Code(_) => "On your PC, run \"lupa pair\" and type the code here.", _ => "" }
    };
    let mut c = col().key("stage").w_full().items_center().gap(GAP).pt(PAD).px(PAD)
        .child(s.face.draw(f, &VIOLET).key("face").inert().mt(-f * 0.26).mb(-f * 0.24));
    match pill(s, k) { Some(p) => c = c.child(p), None if !home => c = c.child(el().h(40.0)), None => {} }
    if !why.is_empty() { c = c.child(words(why, SMALL, k.ink.alpha(0.74)).wrap().max_w(NARROW).key("why")) }
    c
}

fn card(q: &Question, k: &Look) -> El {
    let mut keys = row().gap(GAP).flex_wrap();
    if q.fill { keys = keys.child(words("Type your answer below.", SMALL, k.on.alpha(0.74))) }
    else if q.choices.is_empty() {
        keys = keys.child(full("yes", "Yes", k.on, Color::WHITE, k).on_press(|s: &mut Lupa| s.answer(Some(String::new()))));
    } else {
        for (i, label) in q.choices.iter().enumerate() {
            let said = label.clone();
            keys = keys.child(full(&format!("choice-{i}"), label, k.on, Color::WHITE, k).on_press(move |s: &mut Lupa| s.answer(Some(said.clone()))));
        }
    }
    keys = keys.child(quiet("no", "No", k.on, k).on_press(|s: &mut Lupa| s.answer(None)));
    col().key("question").w(480.0).max_w_full().mt(SPACE).padding(PAD).gap(PAD).radius(20.0).fill(Color::WHITE).shadow(8.0, 24.0, k.shade).child(words(q.q.as_str(), BODY, k.on).wrap()).child(keys)
}

fn thread(s: &Lupa, k: &Look, room: f32) -> El {
    let her = |t: &str| bubble(t, Color::WHITE, k.on).self_start().shadow(8.0, 24.0, k.shade);
    let me = |t: &str| bubble(t, k.mine, k.ink).self_end().mt(SPACE);
    let mut c = col().w(COLUMN.min(room)).grow(1.0).justify_end().py(SPACE);
    let told = |c: El, i: usize| s.chat.answered.iter().filter(|a| a.0 == i).fold(c, |c, a| c.child(her(&a.1).mt(GAP)));
    c = told(c, 0);
    for (i, t) in s.chat.turns.iter().enumerate() {
        if !t.text.trim().is_empty() { c = c.child(me(&t.text)) }
        c = told(c, i + 1);
        for said in t.said.iter().filter(|t| !t.trim().is_empty()) { c = c.child(her(said).mt(GAP)) }
        if let Some(e) = t.ending() { c = c.child(words(e, SMALL, k.ink.alpha(0.74)).self_end().mt(GAP)) }
    }
    if let Some(q) = &s.chat.question { c = c.child(card(q, k)) }
    for t in &s.chat.queue { c = c.child(me(t)) }
    col().key("thread").role("log").label("Chat with Lupa").w_full().grow(1.0).min_h(0.0).mt(PAD).items_center().scroll(ScrollSpec::stick_bottom()).scroll_edge_fade(SPACE).child(c)
}

fn chip(key: &str, k: &Look, art: &'static [&'static str], label: &str, open: bool, bad: bool) -> El {
    let mut c = row().key(key.to_string()).role("button").h(32.0).px(GAP).gap(GAP).radius(16.0).center_y().focusable(true).focus_ring(2.0, 2.0, k.spot)
        .hover(k.on.alpha(0.10)).press(k.on.alpha(0.16)).child(icon(art, k.on)).child(words(label, SMALL, k.on));
    if open { c = c.fill(k.on.alpha(0.10)) }
    if bad { c = c.child(el().size(8.0, 8.0).radius(4.0).fill(Color::srgb(0xd92d32))) }
    c
}

fn tab(s: &Lupa, k: &Look, t: Tab, art: &'static [&'static str], label: &str, bad: bool) -> El {
    let open = s.shown() == Some(t);
    chip(&format!("{t:?}"), k, art, label, open, bad).expanded(open).on_press(move |s: &mut Lupa| s.toggle(t))
}

fn faint(s: impl Into<String>, k: &Look) -> El { words(s, SMALL, k.on.alpha(0.74)).wrap() }

fn sure(s: &Lupa, k: &Look, id: u64, name: &'static str, verb: &str, key: &str) -> El {
    let b = if s.sure == Some(id) { button(&format!("{key}-{id}"), &format!("{verb} it?"), Color::srgb(0xb3261e), Color::WHITE, k) } else { quiet(&format!("{key}-{id}"), verb, k.on, k) };
    b.on_press(move |s: &mut Lupa| s.surely(id, name))
}

fn record(s: &Lupa, k: &Look, r: &Row, history: bool) -> El {
    let (id, pinned, one) = (r.id, r.pinned, r.clone());
    let mut c = col().key(format!("row-{id}")).w_full().child(words(r.title.as_str(), TITLE, k.on).wrap().max_lines(2));
    if !r.text.is_empty() && r.text != r.title { c = c.child(words(r.text.as_str(), SMALL, k.on).wrap().max_lines(4)) }
    if !r.note.is_empty() { c = c.child(faint(if pinned { format!("Kept. {}", r.note) } else { r.note.clone() }, k)) }
    let mut keys = row().gap(GAP).mt(GAP).flex_wrap();
    if history { let text = r.title.clone(); keys = keys.child(quiet(&format!("again-{id}"), "Ask again", k.on, k).on_press(move |s: &mut Lupa| s.again(&text))) }
    keys = keys.child(quiet(&format!("keep-{id}"), if pinned { "Don't keep" } else { "Keep" }, k.on, k).on_press(move |s: &mut Lupa| s.act("pin", serde_json::json!({"id": id, "pinned": !pinned}))));
    if r.editable { keys = keys.child(quiet(&format!("correct-{id}"), "Correct", k.on, k).on_press(move |s: &mut Lupa| s.correct(&one))) }
    c.child(keys.child(sure(s, k, id, "forget", "Forget", "forget")))
}

fn fact(name: &str, main: String, more: String, k: &Look) -> El {
    row().w_full().gap(GAP).child(faint(name, k).w(96.0)).child(col().grow(1.0).min_w(0.0).child(words(main, TITLE, k.on)).child(faint(more, k)))
}

fn usage(s: &Lupa, k: &Look) -> Vec<El> {
    let (u, days) = (&s.shelf.usage, s.shelf.days);
    let t = &u.total;
    let mut out = vec![PERIODS.iter().fold(row().gap(GAP).flex_wrap(), |r, (d, name)| {
        let (d, key) = (*d, format!("days-{d}"));
        r.child(if d == days { full(&key, name, k.on, k.field, k) } else { quiet(&key, name, k.on, k) }.on_press(move |s: &mut Lupa| s.period(d)))
    })];
    if !s.shelf.ready { return out }
    if t.requests == 0 { out.push(faint("Nothing used in this time.", k)); return out }
    out.push(fact("Tokens", short(t.tokens()), format!("{} in, {} out", short(t.input), short(t.output)), k));
    out.push(fact("From cache", format!("{}%", percent(t.cached, t.input)), format!("{} of what went in", short(t.cached)), k));
    out.push(fact("Requests", short(t.requests), format!("{}% finished, {}, {} retried", percent(t.finished, t.requests), plural(t.calls, "model call"), short(t.retries)), k));
    if t.cost > 0.0 { out.push(fact("Cost", price(t.cost), "About, for models with a known price".into(), k)) }
    let most = u.bars.iter().map(|b| b.tokens).max().unwrap_or(0).max(1);
    out.push(words(if days == 1 { "Tokens by hour" } else { "Tokens by day" }, TITLE, k.on));
    let bars = u.bars.iter().fold(row().w_full().h(96.0).gap(if u.bars.len() > 12 { 2.0 } else { GAP }).items_end(), |r, b| {
        let h = if b.tokens == 0 { 2.0 } else { (96.0 * b.tokens as f32 / most as f32).max(4.0) };
        r.child(el().grow(1.0).min_w(0.0).h(h).radius(4.0).fill(k.on.alpha(if b.tokens == 0 { 0.16 } else { 0.74 })).label(format!("{}, {} tokens", b.label, short(b.tokens))))
    });
    let ends = |b: Option<&dome_core::front::Bar>| faint(b.map_or(String::new(), |b| b.label.clone()), k);
    out.push(col().w_full().gap(GAP).child(bars).child(row().w_full().child(ends(u.bars.first())).child(faint(format!("Most: {}", short(most)), k).grow(1.0).align(rune::Align::Center)).child(ends(u.bars.last()))));
    out.push(words("Models", TITLE, k.on));
    for m in &u.models {
        let share = percent(m.tokens(), t.tokens());
        let mut more = format!("{}, {}% finished, {}% cached", plural(m.requests, "request"), percent(m.finished, m.requests), percent(m.cached, m.input));
        if m.finished > 0 { more += &format!(", {} tokens each", short(m.tokens() / m.finished)) }
        if m.cost > 0.0 { more += &format!(", {}", price(m.cost)) }
        out.push(line(&m.name, &more, k, Some(words(format!("{}, {share}%", short(m.tokens())), SMALL, k.on))));
    }
    out
}

fn line(title: &str, note: &str, k: &Look, end: Option<El>) -> El {
    let mut w = col().grow(1.0).min_w(0.0).child(words(title, TITLE, k.on).truncate());
    if !note.is_empty() { w = w.child(words(note, SMALL, k.on.alpha(0.74)).wrap()) }
    let r = row().w_full().gap(GAP).center_y().child(w);
    match end { Some(e) => r.child(e), None => r }
}

fn sheet(s: &Lupa, k: &Look, tab: Tab, tall: f32, home: bool) -> El {
    let offline = s.chat.lost;
    let (title, tip) = match tab {
        Tab::Model => ("Model", "Used from your next message on."), Tab::Jobs => ("Planned jobs", "To add one, tell Lupa what to do and when."), Tab::Computer => ("Computer", "To add another computer, run \"lupa pair\" on your PC."),
        Tab::Commands => ("Commands", "Return sends, Shift and Return makes a new line, Up brings back older requests, Escape stops Lupa or says no."),
        Tab::Memory => ("Memory", "What Lupa knows. Type to search."), Tab::History => ("History", "What you asked before. Type to search."), Tab::Usage => ("Usage", ""),
    };
    let mut top = row().w_full().h(32.0).center_y().child(words(title, TITLE, k.on).grow(1.0));
    if matches!(tab, Tab::Memory | Tab::History | Tab::Usage) { top = top.child(quiet("close", "Close", k.on, k).on_press(Lupa::close)) }
    let mut c = col().key("sheet").role("dialog").label(title).w_full().max_h(tall).gap(PAD).px(GAP).pt(if home { PAD } else { GAP }).pb(if home { GAP } else { PAD }).scroll(ScrollSpec { stick_bottom: false }).scroll_edge_fade(SPACE).child(top);
    match tab {
        Tab::Model => {
            for m in &s.chat.models {
                let name = m.clone();
                c = c.child(line(m, "", k, Some(if *m == s.chat.model { row().h(32.0).center_y().child(words("In use", SMALL, k.on.alpha(0.74))) } else { quiet(&format!("use-{m}"), "Use", k.on, k).on_press(move |s: &mut Lupa| s.choose(&name)) })));
            }
            if s.chat.local { c = c.child(line("Local model", if s.chat.loaded { "Loaded, ready to answer" } else { "Not loaded" }, k, Some(if s.chat.loaded { quiet("unload", "Unload", k.on, k).on_press(|s: &mut Lupa| { s.command("/unload"); }) } else { quiet("load", "Load", k.on, k).on_press(|s: &mut Lupa| { s.command("/load"); }) }))) }
            c = c.child(line("Private", "Only a local model, nothing sent away", k, Some(quiet("private-switch", if s.private { "Turn off" } else { "Turn on" }, k.on, k).on_press(|s: &mut Lupa| s.private = !s.private))));
            let plan = match s.chat.plan { Some(Plan::In) => Some(("Signed in", "Log out", "out")), Some(Plan::Waiting) => Some(("Finish signing in on your PC", "Cancel", "out")), Some(Plan::Out) => Some(("Use your ChatGPT plan. The browser opens on your PC", "Log in", "in")), _ => None };
            if let Some((note, label, go)) = plan { c = c.child(line("ChatGPT", note, k, Some(quiet("plan", label, k.on, k).on_press(move |s: &mut Lupa| s.act("plan", serde_json::json!({"do": go})))))) }
            if s.chat.tokens > 0 { c = c.child(line("Today", &format!("{} tokens", short(s.chat.tokens)), k, Some(quiet("usage", "Usage", k.on, k).on_press(|s: &mut Lupa| { s.command("/usage"); })))) }
        }
        Tab::Jobs => {
            let hit = |j: &&Row| s.shelf.query.is_empty() || format!("{} {}", j.title, j.note).to_lowercase().contains(&s.shelf.query);
            for j in s.jobs.iter().filter(hit) { c = c.child(line(&j.title, &j.note, k, Some(sure(s, k, j.id, "jobDrop", "Remove", "drop")))) }
            if !s.jobs.iter().any(|j| hit(&j)) { c = c.child(faint("Nothing here yet.", k)) }
        }
        Tab::Computer => if let Some(pc) = &s.pc {
            c = c.child(line(&pc.name, if offline { "Can't be reached" } else { "Connected" }, k, Some(quiet("leave", "Disconnect", k.on, k).on_press(Lupa::leave))));
        },
        Tab::Commands => {
            let found = s.matches();
            let pick = s.pick.min(found.len().saturating_sub(1));
            let mut list = col().w_full();
            for (i, (name, what)) in found.into_iter().enumerate() {
                let r = row().key(format!("command-{name}")).role("button").mx(-GAP).px(GAP).py(6.0).gap(GAP).radius(16.0).hover(k.on.alpha(0.10)).press(k.on.alpha(0.16))
                    .child(words(format!("/{name}"), SMALL, k.on).w(80.0)).child(faint(what, k).grow(1.0).min_w(0.0)).on_press(move |s: &mut Lupa| { s.command(&format!("/{name}")); });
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
            if !s.shelf.said.is_empty() { c = c.child(faint(s.shelf.said.as_str(), k)) }
            c = usage(s, k).into_iter().fold(c, El::child);
        }
    }
    if tip.is_empty() { c } else { c.child(faint(tip, k)) }
}

fn dock(s: &Lupa, k: &Look, home: bool, room: f32, tall: f32) -> El {
    let off = matches!(s.step, Step::Joining(_)) || s.step == Step::Ready && (s.chat.lost || s.seeking);
    let (hint, go) = match &s.step { Step::Address => ("Address of your PC", "Next"), Step::Code(_) | Step::Joining(_) => ("Code from your PC", "Pair"), Step::Ready if s.chat.question.as_ref().is_some_and(|q| q.fill) => ("Your answer", "Send"), Step::Ready if s.shelf.edit.is_some() => ("Correct it", "Save"), Step::Ready if s.browsing() => ("Type to search", ""), Step::Ready => ("Ask Lupa, or type / for commands", "Send") };
    let field = text_input(&s.text, BODY).key("text").label(hint).placeholder(hint, k.on.alpha(0.72)).color(k.on).autofocus().py(12.0).max_h(168.0).grow(1.0).min_w(0.0).disabled(off).on_edit(|s: &mut Lupa| &mut s.text).on_submit(|s: &mut Lupa, _: &mut Tx| s.send());
    let send = full("send", go, k.on, k.field, k).disabled(off).on_press(Lupa::send);
    let mut bx = row().key("box").w_full().min_h(48.0).pl(PAD).pr(GAP).gap(GAP).items_end().radius(24.0).fill(k.field).focus_within_ring(2.0, 2.0, k.spot).child(field);
    if s.step == Step::Ready && !s.browsing() {
        let on = s.hearing == Hearing::On;
        let (fill, ink) = if on { (Color::srgb(0xb3261e), Color::WHITE) } else { (k.on.alpha(0.10), k.on) };
        let label = if on { "Stop and send" } else { "Talk to Lupa" };
        bx = bx.child(row().key("mic").role("button").label(label).size(32.0, 32.0).radius(16.0).center().focusable(true).focus_ring(2.0, 2.0, k.spot).fill(fill).hover(ink.alpha(0.10)).press(ink.alpha(0.16)).mb(GAP).disabled(off).child(icon(MIC, ink)).on_press(Lupa::talk));
    }
    if !go.is_empty() { bx = bx.child(if off { send.opacity(0.6) } else { send }.mb(GAP)) }
    let d = col().key("dock").w((if home { NARROW } else { COLUMN }).min(room)).drop_shadow(0.0, 6.0, 10.0, k.shade);
    if s.step != Step::Ready { return d.child(bx) }
    let mut left = row().grow(1.0).min_w(0.0).flex_wrap();
    if !s.chat.model.is_empty() { left = left.child(tab(s, k, Tab::Model, MODEL, &s.chat.model, false)) }
    if !s.jobs.is_empty() { left = left.child(tab(s, k, Tab::Jobs, JOBS, "Planned jobs", false)) }
    if s.private { left = left.child(chip("private", k, PRIVATE, "Private", false, false).on_press(|s: &mut Lupa| s.private = false)) }
    let mut bar = row().key("status").role("toolbar").label("Status").w_full().gap(GAP).child(left);
    if let Some(pc) = &s.pc { bar = bar.child(tab(s, k, Tab::Computer, COMPUTER, &if s.chat.lost { format!("{} offline", pc.name) } else { pc.name.clone() }, s.chat.lost)) }
    let list = s.shown().map(|t| sheet(s, k, t, tall, home));
    let r = 20.0;
    let tray = col().key("tray").mx(SPACE).padding(GAP).fill(k.tray).corners(if home { [0.0, 0.0, r, r] } else { [r, r, 0.0, 0.0] });
    let parts: Vec<El> = if home { [Some(bar), list].into_iter().flatten().collect() } else { [list, Some(bar)].into_iter().flatten().collect() };
    let tray = parts.into_iter().fold(tray, El::child);
    if home { d.child(bx).child(tray) } else { d.child(tray).child(bx) }
}

pub fn view(s: &Lupa, cx: &mut Cx<Lupa>) -> El {
    if let Some(plate) = s.icon {
        let (w, _) = cx.window_size();
        let side = if plate { w * 0.8047 } else { w };
        let face = face::still(if plate { side * 0.8 } else { side }, ((120.0 - w) / 152.0).clamp(0.0, 1.0), &VIOLET);
        let back = el().size(side, side).center().child(face);
        return el().size(w, w).center().child(if plate { back.radius(side * 0.225).fill(Color::srgb(VIOLET.dark)) } else { back });
    }
    let k = Look::new(&VIOLET, cx.system_dark());
    let (w, h) = cx.window_size();
    let room = w - PAD * 2.0;
    let home = s.step != Step::Ready || s.chat.empty() && !s.chat.busy();
    let mut root = col().w_full().h_full().items_center().fill(k.bg).on_pointer_move_local(move |s: &mut Lupa, e: PointerEvent, tx: &mut Tx| {
        tx.live_only();
        s.face.point(e.x - w / 2.0, e.y - if home { h * 0.4 } else { 100.0 });
    });
    if home { root = root.justify_center().pb(SPACE) }
    root = root.child(stage(s, &k, home, room));
    if !home { root = root.child(thread(s, &k, room)) }
    root = root.child(dock(s, &k, home, room, (h * 0.4).min(320.0)).mt(if home { SPACE } else { 0.0 }).mb(if home { 0.0 } else { SPACE }));
    if !s.chat.empty() { root = root.child(row().w(w).h(44.0).px(GAP).center_y().justify_end().child(quiet("new", "New chat", k.ink, &k).on_press(Lupa::renew)
        ).absolute(0.0, 0.0)) }
    root
}
