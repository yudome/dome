use crate::{Lupa, Step, Tab, chat::Question, face, look::*};
use rune::{Color, Cx, El, PointerEvent, ScrollSpec, Tx, col, el, row, text_input};

pub const FONT: &str = "SF Pro Rounded, .SF NS Rounded, Nunito, system-ui";

fn pill(s: &Lupa, k: &Look) -> Option<El> {
    let bad = Color::srgb(0x4d0d0d);
    let (fill, ink, say, act): (Color, Color, &str, Option<(&str, fn(&mut Lupa))>) =
        if s.seeking { (k.field, k.on, "Looking for your PC", None) }
        else if matches!(s.step, Step::Joining(_)) { (k.field, k.on, "Pairing", None) }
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
        match s.step { Step::Address => "Which PC does Lupa live on? Type its address.", Step::Code(_) => "On your PC, run \"lupa-server pair\" and type the code here.", _ => "" }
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

fn chip(s: &Lupa, k: &Look, tab: Tab, art: &'static [&'static str], label: &str, bad: bool) -> El {
    let open = s.sheet == Some(tab);
    let mut c = row().key(format!("{tab:?}")).role("button").h(32.0).px(GAP).gap(GAP).radius(16.0).center_y().focusable(true).focus_ring(2.0, 2.0, k.spot).expanded(open)
        .hover(k.on.alpha(0.10)).press(k.on.alpha(0.16)).child(icon(art, k.on)).child(words(label, SMALL, k.on)).on_press(move |s: &mut Lupa| s.toggle(tab));
    if open { c = c.fill(k.on.alpha(0.10)) }
    if bad { c = c.child(el().size(8.0, 8.0).radius(4.0).fill(Color::srgb(0xd92d32))) }
    c
}

fn line(title: &str, note: &str, k: &Look, end: Option<El>) -> El {
    let mut w = col().grow(1.0).min_w(0.0).child(words(title, TITLE, k.on).truncate());
    if !note.is_empty() { w = w.child(words(note, SMALL, k.on.alpha(0.74)).wrap()) }
    let r = row().w_full().gap(GAP).center_y().child(w);
    match end { Some(e) => r.child(e), None => r }
}

fn sheet(s: &Lupa, k: &Look, tab: Tab, tall: f32, home: bool) -> El {
    let offline = s.chat.lost;
    let (title, tip) = match tab { Tab::Model => ("Model", "Used from your next message on."), Tab::Jobs => ("Planned jobs", "To add one, tell Lupa what to do and when."), Tab::Computer => ("Computer", "Where Lupa works.") };
    let mut c = col().key("sheet").role("dialog").label(title).w_full().max_h(tall).gap(PAD).px(GAP).pt(if home { PAD } else { GAP }).pb(if home { GAP } else { PAD }).scroll(ScrollSpec { stick_bottom: false }).child(words(title, TITLE, k.on));
    match tab {
        Tab::Model => for m in &s.chat.models {
            let name = m.clone();
            c = c.child(line(m, "", k, Some(if *m == s.chat.model { row().h(32.0).center_y().child(words("In use", SMALL, k.on.alpha(0.74))) } else { quiet(&format!("use-{m}"), "Use", k.on, k).on_press(move |s: &mut Lupa| s.choose(&name)) })));
        },
        Tab::Jobs => for j in &s.jobs {
            let (id, sure) = (j.id, s.sure == Some(j.id));
            let b = if sure { button(&format!("drop-{id}"), "Remove it?", Color::srgb(0xb3261e), Color::WHITE, k) } else { quiet(&format!("drop-{id}"), "Remove", k.on, k) };
            c = c.child(line(&j.title, &j.note, k, Some(b.on_press(move |s: &mut Lupa| s.drop_job(id)))));
        },
        Tab::Computer => if let Some(pc) = &s.pc {
            c = c.child(line(&pc.name, if offline { "Can't be reached" } else { "Connected" }, k, Some(quiet("leave", "Disconnect", k.on, k).on_press(Lupa::leave))));
        },
    }
    c.child(words(tip, SMALL, k.on.alpha(0.74)).wrap())
}

fn dock(s: &Lupa, k: &Look, home: bool, room: f32, tall: f32) -> El {
    let off = matches!(s.step, Step::Joining(_)) || s.step == Step::Ready && (s.chat.lost || s.seeking);
    let (hint, go) = match &s.step { Step::Address => ("Address of your PC", "Next"), Step::Code(_) | Step::Joining(_) => ("Code from your PC", "Pair"), Step::Ready if s.chat.question.as_ref().is_some_and(|q| q.fill) => ("Your answer", "Send"), Step::Ready => ("Ask Lupa", "Send") };
    let field = text_input(&s.text, BODY).key("text").label(hint).placeholder(hint, k.on.alpha(0.72)).color(k.on).single_line().autofocus().grow(1.0).min_w(0.0).disabled(off).on_edit(|s: &mut Lupa| &mut s.text).on_submit(|s: &mut Lupa, _: &mut Tx| s.send());
    let send = full("send", go, k.on, k.field, k).disabled(off).on_press(Lupa::send);
    let bx = row().key("box").w_full().h(48.0).pl(PAD).pr(GAP).gap(GAP).center_y().radius(24.0).fill(k.field).focus_within_ring(2.0, 2.0, k.spot).child(field).child(if off { send.opacity(0.6) } else { send });
    let d = col().key("dock").w((if home { NARROW } else { COLUMN }).min(room)).drop_shadow(0.0, 6.0, 10.0, k.shade);
    if s.step != Step::Ready { return d.child(bx) }
    let mut left = row().grow(1.0).min_w(0.0).flex_wrap();
    if !s.chat.model.is_empty() { left = left.child(chip(s, k, Tab::Model, MODEL, &s.chat.model, false)) }
    if !s.jobs.is_empty() { left = left.child(chip(s, k, Tab::Jobs, JOBS, "Planned jobs", false)) }
    let mut bar = row().key("status").role("toolbar").label("Status").w_full().gap(GAP).child(left);
    if let Some(pc) = &s.pc { bar = bar.child(chip(s, k, Tab::Computer, COMPUTER, &if s.chat.lost { format!("{} offline", pc.name) } else { pc.name.clone() }, s.chat.lost)) }
    let list = s.sheet.map(|t| sheet(s, k, t, tall, home));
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
