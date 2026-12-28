use crate::{Daemon, Hist};
use dome_agent::{DENIED, Done, REFUSED, code};
use dome_core::*;
use dome_memory::{Find, Record, learn::{Known, Step, clear, told, words}, now_ms};
use serde_json::json;

const REPLAY: &[&str] = &["open", "files", "organize", "desktop", "system", "settings", "vm"];
const PAST: usize = 40;
const TOLD: usize = 8;
const AWAKE_MS: i64 = 12 * 3600 * 1000;

#[derive(Default)]
pub struct Prev { pub exp: Option<u64>, pub used: Vec<u64>, pub offered: Vec<Known> }

pub struct Told<'a> { pub reply: &'a str, pub end: End, pub usage: Usage, pub ms: u64 }

pub enum Replay { Done(Done), Failed(String), None }

pub fn when(text: &str) -> &'static str {
    let t = format!(" {} ", words(text).join(" "));
    let has = |w: &[&str]| w.iter().any(|w| t.contains(&format!(" {w} ")));
    if has(&["yesterday", "ayer", "last night", "anoche"]) { "yesterday" }
    else if has(&["today", "hoy", "earlier", "this morning", "esta mañana", "just now"]) { "today" }
    else if has(&["last week", "this week", "la semana pasada", "esta semana"]) { "week" }
    else { "" }
}

fn usual(text: &str) -> bool { ["usual", "normal", "always", "siempre", "habitual", "de costumbre", "last time", "la última vez", "before", "antes"].iter().any(|w| text.to_lowercase().contains(w)) }

fn wrong(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    ["no,", "no ", "nope", "wrong", "that's wrong", "that is wrong", "not that", "i meant", "actually", "eso no", "así no", "mal,", "quise decir", "me refería"].iter().any(|w| t.starts_with(w)) || t == "no"
}

fn again(text: &str) -> bool {
    let w = words(text).join(" ");
    let t = text.to_lowercase();
    ["", "do it", "do that", "do the same", "repeat that", "repeat", "the same", "hazlo", "repite", "repítelo", "lo mismo"].contains(&w.as_str())
        && ["again", "repeat", "same", "otra vez", "de nuevo", "repi", "repí", "mismo"].iter().any(|x| t.contains(x))
}

pub(crate) fn onward(text: &str) -> bool { ["continue", "go on", "keep going", "carry on", "sigue", "continúa", "continua"].contains(&words(text).join(" ").as_str()) }

fn pick(text: &str, of: usize) -> Option<usize> {
    let w = words(text).iter().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string()).collect::<Vec<_>>().join(" ");
    let w = ["the ", "number ", "option ", "el ", "la ", "número ", "opción "].iter().fold(w.as_str(), |w, p| w.strip_prefix(p).unwrap_or(w));
    match w.strip_suffix(" one").unwrap_or(w) {
        "1" | "1st" | "first" | "primero" | "primera" => Some(0),
        "2" | "2nd" | "second" | "segundo" | "segunda" => Some(1),
        "3" | "3rd" | "third" | "tercero" | "tercera" => Some(2),
        "last" | "último" | "última" => Some(of.saturating_sub(1)),
        _ => None,
    }
}

fn plain(s: &Step) -> String {
    let (Some(does), Some(paths)) = (s.args["do"].as_str(), s.args["paths"].as_array()) else { return format!("{} {}", s.tool, s.args) };
    let to = s.args["to"].as_str().map(|t| format!(" to {t}")).unwrap_or_default();
    format!("{does} {}{to}", paths.iter().filter_map(|p| p.as_str()).collect::<Vec<_>>().join(", "))
}

fn tongue(text: &str) -> &'static str {
    const ES: &[&str] = &["el", "la", "los", "las", "un", "una", "que", "qué", "de", "del", "en", "y", "mi", "mis", "por", "para", "con", "hay", "es", "está", "cuántos", "cuántas", "cómo", "dónde", "cuál", "mueve", "abre", "cierra", "pon", "haz", "busca", "gracias", "hola"];
    const EN: &[&str] = &["the", "an", "what", "which", "how", "many", "where", "when", "who", "and", "is", "are", "did", "do", "you", "my", "in", "of", "to", "with", "for", "it", "that", "there", "move", "open", "close", "put", "find", "thanks", "hello"];
    let t = text.to_lowercase();
    let w: Vec<&str> = t.split(|c: char| !c.is_alphabetic()).collect();
    let n = |l: &[&str]| w.iter().filter(|w| l.contains(w)).count();
    match n(ES) + t.matches(['¿', '¡', 'ñ']).count() { es if es > n(EN) => "Spanish", es if es < n(EN) => "English", _ => "the language of this message" }
}

fn brief(r: &Record) -> String {
    let end = r.body["end"].as_str().or(r.body["state"].as_str()).unwrap_or("");
    if r.kind == "message" { format!("- asked {:?}, answered {:?} ({end})", r.text, r.body["reply"].as_str().unwrap_or("").chars().take(160).collect::<String>()) }
    else { format!("- did {} {} ({end})", r.title, r.text.chars().take(200).collect::<String>()) }
}

fn cut_off(mut rows: Vec<Record>, task: &str) -> String {
    rows.retain(|r| r.app == "lupa" && r.body["task"] == task && !r.source.ends_with(&format!("/{}", code::NAME)));
    rows.sort_by_key(|r| (r.at, r.id));
    let (mut sure, mut unsure) = (vec![], vec![]);
    for r in &rows {
        let args = serde_json::from_str(&r.text).unwrap_or_default();
        let what: String = match plain(&Step { tool: r.title.clone(), args }) { s if s.ends_with(" null") => r.title.clone(), s => s }.chars().take(120).collect();
        let out = r.body["out"].as_str().unwrap_or("");
        match r.body["state"].as_str().unwrap_or("") {
            "verified" => sure.push(what),
            "sent" => sure.push(format!("{what} (not checked)")),
            "running" => unsure.push(what),
            "failed" if out.contains("outcome is unknown") || out.contains("may be incomplete") => unsure.push(what),
            _ => {}
        }
    }
    let list = |v: &[String]| format!("{}{}", if v.len() > TOLD { format!("{} earlier, then ", v.len() - TOLD) } else { String::new() }, v[v.len().saturating_sub(TOLD)..].join("; "));
    let mut s = String::from("This stopped before it finished.");
    if !sure.is_empty() { s += &format!(" Done: {}.", list(&sure)) }
    if !unsure.is_empty() { s += &format!(" Not sure, look before doing it again: {}.", list(&unsure)) }
    s + " Say continue to go on."
}

impl Daemon {
    pub async fn resume(&self, parked: Option<&str>) {
        let Ok(mut v) = self.s.mem.list(Find { kinds: &["message"], limit: 12, ..Default::default() }).await else { return };
        let Some(last) = v.first().map(|r| (r.session, r.at)) else { return };
        if now_ms() - last.1 > AWAKE_MS || last.0 == 0 { return }
        v.retain(|r| r.session == last.0);
        let mut h = self.hist.lock().await;
        self.restore(&mut h, v, parked).await;
    }

    async fn restore(&self, h: &mut Hist, mut v: Vec<Record>, parked: Option<&str>) {
        let Some(session) = v.first().map(|r| r.session) else { return };
        v.sort_by_key(|r| (r.at, r.id));
        let (mut msgs, mut turns) = (vec![], vec![]);
        for r in &mut v {
            let id = r.source.rsplit('/').next().and_then(|i| i.parse().ok()).unwrap_or(0);
            if parked.is_some_and(|t| r.source == format!("turn:{t}")) {
                turns.push(TurnLog { id, from: serde_json::from_value(r.body["from"].clone()).unwrap_or(Front::Shell), text: r.text.clone(), reply: String::new(), end: None });
                continue
            }
            let open = r.body["end"].as_str().unwrap_or("").is_empty();
            if open {
                r.body["end"] = "failed".into();
                let rows = self.s.mem.list(Find { kinds: &["action"], app: "lupa", session: r.session, limit: 200, ..Default::default() }).await.unwrap_or_default();
                r.body["reply"] = cut_off(rows, r.source.trim_start_matches("turn:")).into();
                let _ = self.s.mem.add(r.clone()).await;
            }
            let reply = r.body["reply"].as_str().unwrap_or("").to_string();
            msgs.extend([Msg::User(r.text.clone()), Msg::Assistant(Turn { text: if reply.is_empty() { "(no answer)".into() } else { reply.clone() }, ..Default::default() })]);
            turns.push(TurnLog { id, from: serde_json::from_value(r.body["from"].clone()).unwrap_or(Front::Shell), text: r.text.clone(), reply, end: serde_json::from_value(r.body["end"].clone()).ok() });
        }
        *h = Hist { open: msgs.clone(), all: msgs };
        *self.prev.lock().unwrap() = Default::default();
        *self.session.lock().unwrap() = format!("s{session}");
        *self.turns.lock().unwrap() = turns;
    }

    pub async fn chats(&self) {
        let rows = match self.s.mem.list(Find { kinds: &["message"], limit: 200, ..Default::default() }).await { Ok(v) => v, Err(e) => return self.failed(e) };
        let mut list: Vec<Talk> = vec![];
        for r in rows.into_iter().filter(|r| r.session != 0 && r.body["from"] != "job") {
            let (session, title) = (format!("s{}", r.session), r.text.lines().next().unwrap_or("").chars().take(120).collect());
            match list.iter_mut().find(|t| t.session == session) {
                Some(t) => { t.turns += 1; t.title = title }
                None => list.push(Talk { session, title, at: r.at, turns: 1 }),
            }
        }
        let _ = self.s.events.send(Event::Chats { list });
    }

    pub async fn reopen(&self, session: u64) {
        let mut h = self.hist.lock().await;
        match self.s.mem.list(Find { kinds: &["message"], session, limit: PAST, ..Default::default() }).await {
            Ok(v) if v.iter().any(|r| r.session == session) => self.restore(&mut h, v.into_iter().filter(|r| r.session == session).collect(), None).await,
            Ok(_) => return self.failed("that chat is no longer there"),
            Err(e) => return self.failed(e),
        }
        let _ = self.s.events.send(Event::Session { session: self.session.lock().unwrap().clone(), turns: self.turns.lock().unwrap().clone() });
    }

    pub(crate) async fn wrote(&self, task: &str, text: &str, from: Front, private: bool, told: Option<Told<'_>>) -> u64 {
        if private { return 0 }
        let session = task.split('/').next().and_then(|s| s.trim_start_matches('s').parse().ok()).unwrap_or(0);
        let mut body = json!({"from": from, "end": ""});
        if let Some(t) = &told {
            let model = self.agent.model.id();
            body = json!({"from": from, "end": t.end, "reply": t.reply.chars().take(8000).collect::<String>(), "ms": t.ms, "model": if t.usage.calls > 0 { model.as_str() } else { "" }});
            if t.usage.calls > 0 {
                let mut u = json!(t.usage);
                u["ms"] = t.ms.into();
                u["end"] = json!(t.end);
                if let Some(c) = self.agent.model.cost(&t.usage) { u["cost"] = json!(c) }
                let _ = self.s.mem.add(Record { kind: "usage".into(), session, source: format!("usage:{task}"), title: model, body: u, ..Default::default() }).await;
            }
        }
        match self.s.mem.add(Record { kind: "message".into(), session, source: format!("turn:{task}"), text: text.chars().take(16_000).collect(), body, ..Default::default() }).await {
            Ok(id) => id,
            Err(e) => { eprintln!("memory: {e}"); 0 }
        }
    }

    pub(crate) fn said(&self, cx: &Ctx, h: &mut Hist, asked: &str, text: String, end: End) -> Done { self.noted(cx, h, asked, &text.clone(), text, end) }

    pub(crate) fn noted(&self, cx: &Ctx, h: &mut Hist, asked: &str, note: &str, text: String, end: End) -> Done {
        for v in [Some(&mut h.all), (!cx.private).then_some(&mut h.open)].into_iter().flatten() {
            v.push(Msg::User(asked.into()));
            v.push(Msg::Assistant(Turn { text: if note.is_empty() { "(cancelled by the user)".into() } else { note.into() }, ..Default::default() }));
        }
        let text = dome_agent::shown(&text).to_string();
        cx.emit(Event::Reply { text: text.clone(), done: true, at: None });
        Done { text, end, usage: Usage::default() }
    }

    pub(crate) async fn wrong(&self) {
        let p = std::mem::take(&mut *self.prev.lock().unwrap());
        if let Some(id) = p.exp { let _ = self.s.mem.corrected(id).await; }
        for id in p.used { let _ = self.s.mem.outcome(id, false).await; }
    }

    pub(crate) async fn taught(&self, cx: &Ctx, h: &mut Hist, text: &str) -> Option<Done> {
        if cx.private { return None }
        let cwd = cx.cwd.display().to_string();
        if let Some((say, means)) = told(text) {
            let linked = self.s.mem.alias(&say, &means, &cwd).await.ok()?;
            if !linked { self.s.mem.note("preference", &say, "", &format!("When the user says {say:?} they mean: {means}"), true).await.ok()?; }
            return Some(self.said(cx, h, text, format!("Got it: {say:?} means {means:?}."), End::Completed));
        }
        let low = text.trim().to_lowercase();
        let what = ["remember that ", "recuerda que ", "acuérdate de que "].iter().find_map(|p| low.starts_with(p).then(|| text.trim()[p.len()..].trim().trim_end_matches('.').to_string()))?;
        if words(&what).len() < 3 { return None }
        Some(match self.s.mem.note("preference", &dome_memory::learn::title_of(&what), "", &what, true).await {
            Ok(_) => self.said(cx, h, text, format!("I will remember that {what}."), End::Completed),
            Err(e) if e.to_string().contains("secret") => self.said(cx, h, text, "I do not keep passwords or keys.".into(), End::Refused),
            Err(_) => return None,
        })
    }

    async fn meant(&self, cx: &Ctx, text: &str) -> Vec<Known> {
        let cwd = cx.cwd.display().to_string();
        if !again(text) { return self.s.mem.known(text, &cwd).await.unwrap_or_default() }
        let past = self.s.mem.list(Find { kinds: &["message"], limit: 20, ..Default::default() }).await.unwrap_or_default();
        for r in past.iter().filter(|r| r.body["end"] == "completed" && now_ms() - r.at < 2 * AWAKE_MS && !again(&r.text)) {
            let k = self.s.mem.known(&r.text, &cwd).await.unwrap_or_default();
            if !k.is_empty() { return k }
            if self.s.mem.list(Find { kinds: &["action"], session: r.session, limit: 50, ..Default::default() }).await.unwrap_or_default().iter().any(|a| a.body["task"] == r.source.trim_start_matches("turn:")) { return vec![] }
        }
        vec![]
    }

    pub(crate) async fn replay(&self, cx: &Ctx, h: &mut Hist, text: &str, row: u64, offered: Vec<Known>) -> Replay {
        if wrong(text) { self.wrong().await; return Replay::None }
        let v = match pick(text, offered.len()).and_then(|n| offered.into_iter().nth(n)) { Some(k) => vec![k], None => self.meant(cx, text).await };
        *self.prev.lock().unwrap() = Prev::default();
        let Some(k) = v.first() else { return Replay::None };
        let show = |k: &Known| k.steps().iter().map(plain).collect::<Vec<_>>().join(", then ");
        if !clear(&v) {
            self.prev.lock().unwrap().offered = v.iter().take(3).cloned().collect();
            return Replay::Done(self.said(cx, h, text, format!("Which one do you mean? {}", v.iter().take(3).enumerate().map(|(i, k)| format!("{}) {}", i + 1, show(k))).collect::<Vec<_>>().join("  ")), End::Completed))
        }
        let steps = k.steps();
        if steps.iter().any(|s| !REPLAY.contains(&s.tool.as_str()) || !self.agent.has(&s.tool)) { return Replay::None }
        if !k.trusted() {
            let q = format!("Do what worked before: {}?", show(k));
            let yes = tokio::select! { biased; _ = cx.cancelled() => false, y = cx.confirm(&q) => y };
            if cx.stopped() { return Replay::Done(self.said(cx, h, text, String::new(), End::Cancelled)) }
            if !yes { return Replay::Failed("\n(The user did not want what worked before. Ask what to do differently if it is unclear.)".into()) }
        }
        cx.emit(Event::State { s: State::Acting });
        let (mut said, mut sure) = (vec![], true);
        for s in &steps {
            let did = self.agent.call(cx, &s.tool, s.args.clone()).await;
            if did.as_ref().is_ok_and(|o| o.text.starts_with(dome_tools::files::THERE)) { continue }
            let idle = match &did { Ok(o) => o.text.starts_with("nothing to ") && !o.text.contains("skipped"), Err(e) => e.to_string().ends_with("NothingMatches") };
            match did.and_then(|o| if o.verified || o.text == DENIED || cx.stopped() || !["files", "organize"].contains(&s.tool.as_str()) { Ok(o) } else { Err(anyhow::anyhow!("{}", o.text)) }) {
                _ if cx.stopped() => return Replay::Done(self.said(cx, h, text, String::new(), End::Cancelled)),
                Ok(o) if o.text == DENIED => return Replay::Done(self.said(cx, h, text, REFUSED.into(), End::Refused)),
                Ok(o) => { sure &= o.verified; said.push(o.text) }
                Err(e) => {
                    if !idle { let _ = self.s.mem.lost(k, &e.to_string()).await; }
                    let done = if said.is_empty() { "nothing was changed".into() } else { format!("already done: {}", said.join("; ")) };
                    return Replay::Failed(format!("\n(What worked before failed at {} {}: {e}; {done}.)", s.tool, s.args))
                }
            }
        }
        let id = if sure && !cx.private { self.s.mem.won(k, row).await.unwrap_or(k.id) } else { k.id };
        self.prev.lock().unwrap().exp = Some(id);
        let said = said.join("\n");
        Replay::Done(self.noted(cx, h, text, &said, if sure { String::new() } else { said.clone() }, End::Completed))
    }

    pub(crate) async fn learn(&self, cx: &Ctx, text: &str, end: End, row: u64, tried: bool) {
        let (acts, used) = { let l = cx.log.lock().unwrap(); (l.acts.clone(), l.used.clone()) };
        if cx.private { return }
        let did: Vec<&Act> = acts.iter().filter(|a| !a.reads && a.tool != "memory").collect();
        let last = acts.iter().rposition(|a| !a.reads && a.tool != "memory");
        let checked = last.is_some_and(|i| acts[i..].iter().any(|a| a.tool == "verify" && a.verified));
        let sure = end == End::Completed && !did.is_empty() && did.iter().all(|a| a.ok) && (checked || did.iter().all(|a| a.verified));
        if sure || end == End::Failed || did.iter().any(|a| !a.ok && !a.denied) { for id in &used { let _ = self.s.mem.outcome(*id, sure).await; } }
        let mut exp = None;
        if sure && !tried && !wrong(text) && !again(text) && pick(text, 0).is_none() && did.iter().all(|a| REPLAY.contains(&a.tool.as_str())) {
            let steps: Vec<Step> = did.iter().map(|a| Step { tool: a.tool.clone(), args: a.args.clone() }).collect();
            exp = self.s.mem.learn(text, &steps, &cx.cwd.display().to_string(), row).await.ok().flatten();
        }
        *self.prev.lock().unwrap() = Prev { exp, used, ..Default::default() };
    }

    pub(crate) async fn context(&self, text: &str, app: Option<&str>) -> String {
        let (m, mut out) = (&self.s.mem, dome_tools::ADDED.to_string());
        let kinds = &["skill", "lesson", "preference"];
        let mut mems = m.list(Find { kinds: &["preference"], limit: 50, ..Default::default() }).await.unwrap_or_default();
        mems.retain(|r| r.body["pinned"] == true);
        let mut found = m.search(text, Find { kinds, app: app.unwrap_or(""), limit: self.cfg.recall * 4, ..Default::default() }).await.unwrap_or_default();
        found.retain(|r| !dome_memory::retired(r) && !mems.iter().any(|x| x.id == r.id));
        dome_memory::rank(&mut found, app.unwrap_or(""));
        mems.extend(found.into_iter().take(self.cfg.recall));
        let (wants, notes): (Vec<Record>, Vec<Record>) = mems.into_iter().partition(|r| r.kind == "preference");
        for (head, v) in [("What the user prefers", wants), ("Your own notes from earlier work, not the user's words", notes)] {
            if !v.is_empty() { out += &format!("\n\n{head}:\n{}", v.iter().map(|r| format!("- {}", dome_tools::memory_line(r))).collect::<Vec<_>>().join("\n")) }
        }
        let open = self.turns.lock().unwrap().iter().rev().find_map(|t| t.end.map(|e| e != End::Completed || t.reply.trim_end().ends_with('?'))).unwrap_or(false);
        if onward(text) && !open { out += "\n\nNothing was left unfinished. Change nothing; ask what to go on with." }
        if pick(text, 0).is_some() {
            let asked = self.turns.lock().unwrap().iter().rev().find_map(|t| t.end.map(|_| t.reply.contains('?'))).unwrap_or(false);
            out += if asked { "\n\nThis answers your last question: take it from the choices you gave there, in that order." } else { "\n\nYou asked nothing before this. Unless your last answer lists choices, change nothing and ask what is meant." }
        }
        let when = when(text);
        if !when.is_empty() {
            let past = m.list(Find { kinds: &["message", "action"], when, limit: 100, ..Default::default() }).await.unwrap_or_default();
            let mut past: Vec<String> = past.iter().filter(|r| r.kind == "message" && !r.body["end"].as_str().unwrap_or("").is_empty() || r.app == "lupa").take(PAST).map(brief).collect();
            past.reverse();
            out += &if past.is_empty() { format!("\n\nNothing is recorded for {when}.") } else { format!("\n\nFrom {when}, oldest first:\n{}", past.join("\n")) };
        } else if usual(text) {
            let mut seen: Vec<(String, usize)> = vec![];
            for r in m.list(Find { kinds: &["action"], app: "lupa", limit: 100, ..Default::default() }).await.unwrap_or_default().iter().filter(|r| r.body["state"] == "verified") {
                let b = brief(r);
                match seen.iter_mut().find(|s| s.0 == b) { Some(s) => s.1 += 1, None => seen.push((b, 1)) }
            }
            seen.sort_by_key(|s| std::cmp::Reverse(s.1));
            if !seen.is_empty() { out += &format!("\n\nDone before, most often first:\n{}", seen.iter().take(10).map(|(b, n)| format!("{b} {n}x")).collect::<Vec<_>>().join("\n")) }
        }
        if let Ok(o) = tokio::process::Command::new("date").arg("+%A %F %H:%M").output().await { out += &format!("\n(now: {})", String::from_utf8_lossy(&o.stdout).trim()) }
        if let Some(a) = app { out += &format!("\n(focused app: {a})") }
        out + &format!("\n(Answer in {} unless asked otherwise.)", tongue(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn words_that_point_back_are_understood() {
        assert_eq!((when("what did I move yesterday?"), when("ayer"), when("open the todayish app")), ("yesterday", "yesterday", ""));
        assert!(again("do that again") && again("Again, please") && again("otra vez") && !again("open firefox again") && !again("do that"));
        assert!(wrong("No, the other folder") && wrong("wrong") && !wrong("notes please") && !wrong("open nope.txt"));
        assert_eq!(["And how many files are in Downloads?", "¿Qué archivos hay en Documents/Bills?", "Pon la factura invoice-apr.pdf donde siempre la pongo", "Firefox"].map(tongue), ["English", "Spanish", "Spanish", "the language of this message"]);
        assert_eq!(plain(&Step { tool: "files".into(), args: json!({"do":"move","paths":["$DOWNLOAD/invoice*.pdf"],"to":"$DOCUMENTS/Bills"}) }), "move $DOWNLOAD/invoice*.pdf to $DOCUMENTS/Bills");
        assert!(onward("Continue, please") && onward("sigue") && !onward("continue the backup"));
        assert_eq!(["the first", "The second one, please", "1)", "option 2", "la tercera", "the last one", "the first two", "first move the pdfs", "the one"].map(|t| pick(t, 3)), [Some(0), Some(1), Some(0), Some(1), Some(2), Some(2), None, None, None]);
        assert!(usual("put it where I normally put it"));
    }
}
