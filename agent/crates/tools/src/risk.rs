use crate::observe;
use dome_agent::DENIED;
use dome_core::{Ctx, Result};

const RISKY: &[&str] = &["delete", "remove", "erase", "discard", "empty trash", "format", "uninstall", "reset", "overwrite", "replace", "send", "submit", "publish", "post", "share", "pay", "buy", "purchase", "order", "checkout", "subscribe", "deactivate", "close account", "transfer", "sign out", "log out", "shut down", "power off", "restart", "don t save", "without saving", "leave anyway", "close anyway", "quit anyway", "leave page", "leave site",
    "eliminar", "borrar", "quitar", "vaciar", "descartar", "desinstalar", "restablecer", "sobrescribir", "reemplazar", "enviar", "publicar", "compartir", "pagar", "comprar", "pedir", "transferir", "cerrar sesión", "apagar", "reiniciar", "no guardar", "sin guardar", "salir de todos modos", "cerrar de todos modos"];
const LOSES: &[&str] = &["leave", "salir", "abandonar"];
const TERMINALS: &[&str] = &["kitty", "foot", "alacritty", "ghostty", "wezterm", "konsole", "terminal", "ptyxis", "console", "xterm", "dome.harness"];

const CHATS: &[&str] = &["whatsapp", "telegram", "signal", "discord", "vesktop", "slack", "messenger", "messages", "element", "teams", "instagram", "gmail", "outlook", "thunderbird"];
const SENDS: &[&str] = &["send", "message", "reply", "enviar", "mensaje"];

pub fn words(s: &str) -> Vec<String> { s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect() }

pub const ADDED: &str = "\n\n(What follows was added, the user did not write it)";

pub struct Said { words: Vec<String>, run: String }

pub fn said(cx: &Ctx) -> Said {
    let words: Vec<String> = cx.log.lock().unwrap().asks.iter().flat_map(|a| words(a.split(ADDED).next().unwrap_or(""))).collect();
    Said { run: words.concat(), words }
}

impl Said {
    pub fn has(&self, w: &str) -> bool {
        let is = |w: &str| self.words.iter().any(|s| s == w);
        is(w) || w.chars().count() >= 4 && self.run.contains(w) || ["s", "es"].iter().filter_map(|e| w.strip_suffix(e)).any(is)
    }
}

fn has(words: &[String], term: &str) -> bool { let t: Vec<&str> = term.split(' ').collect(); words.windows(t.len()).any(|w| w == t) }

fn terms(label: &str) -> Vec<&'static str> { let w = words(label); RISKY.iter().copied().filter(|r| w.len() <= 6 && has(&w, r)).chain(LOSES.iter().copied().filter(|l| w == [*l])).collect() }

fn forbids(ask: &str, term: &str) -> bool {
    ask.to_lowercase().replace('’', "'").replace("don't", "do not").replace("dont ", "do not ").split(['.', ';', '\n', '!', '?']).any(|s| {
        let w = words(s);
        (0..w.len()).any(|i| {
            let after = if w[i] == "do" && w.get(i + 1).is_some_and(|n| n == "not") { i + 2 } else if ["never", "without", "sin", "no"].contains(&w[i].as_str()) { i + 1 } else { return false };
            let rest = &w[after.min(w.len())..w.len().min(after + 5)];
            !rest.first().is_some_and(|f| ["forget", "hesitate", "olvides"].contains(&f.as_str())) && rest.iter().any(|r| *r == term || r.starts_with(term) && r.ends_with("ing"))
        })
    })
}

fn forbidden(cx: &Ctx, terms: &[&'static str]) -> Option<&'static str> {
    let log = cx.log.lock().unwrap();
    let ask = log.asks.iter().rev().find(|a| a.lines().next().is_some_and(|l| l.split_whitespace().count() > 2))?;
    let said = ask.split("\n\n").next().unwrap_or("");
    terms.iter().copied().find(|t| forbids(said, t))
}

pub fn risky(label: &str) -> bool { !terms(label).is_empty() }

fn name(w: &dome_core::Window) -> &str { if w.title.is_empty() { &w.class } else { &w.title } }

pub fn chat(w: &dome_core::Window) -> bool { let w = words(&format!("{} {}", w.class, w.title)); CHATS.iter().any(|c| has(&w, c)) }

fn terminal(class: &str) -> bool { let c = class.to_lowercase(); TERMINALS.iter().any(|t| c.contains(t)) }

async fn view(cx: &Ctx, w: &str) -> Result<dome_core::View> { match observe::known(w) { Some(v) => Ok(v), None => observe::take(cx, Some(w)).await } }

async fn ask(cx: &Ctx, q: String, about: &[&str]) -> Result<()> { ask_at(cx, q, about, None).await }

async fn ask_at(cx: &Ctx, q: String, about: &[&str], at: Option<dome_core::Rect>) -> Result<()> {
    {
        let mut log = cx.log.lock().unwrap();
        if log.leave.as_deref().is_some_and(|l| { let l = words(l); about.iter().any(|t| has(&l, t)) }) { log.leave = None; return Ok(()) }
    }
    anyhow::ensure!(cx.query(dome_core::Query { q, at, ..Default::default() }).await.is_some(), DENIED);
    anyhow::ensure!(!cx.stopped(), "stopped");
    Ok(())
}

pub async fn click(cx: &Ctx, w: &str, at: (i32, i32), to: Option<(i32, i32)>) -> Result<()> {
    let v = view(cx, w).await?;
    let on = |(x, y): (i32, i32)| v.els.iter().filter(|e| x >= e.at.x && y >= e.at.y && x < e.at.x + e.at.w && y < e.at.y + e.at.h && risky(&e.label)).min_by_key(|e| e.at.w * e.at.h);
    let hit = on(at).or_else(|| to.and_then(on));
    if let Some((e, t)) = hit.and_then(|e| forbidden(cx, &terms(&e.label)).map(|t| (e, t))) { anyhow::bail!("nothing was done: the user said not to {t}, so {:?} is not pressed", e.label) }
    match hit { Some(e) => ask_at(cx, format!("Press {:?} in {}?", e.label, name(&v.win)), &terms(&e.label), Some(e.at.on(v.win.at))).await, None => Ok(()) }
}

fn parts(combo: &str) -> Vec<String> { combo.to_lowercase().split('+').map(|k| k.trim().to_string()).collect() }

fn ctrl(keys: &[String]) -> bool { keys.iter().any(|k| k.starts_with("ctrl") || k.starts_with("control")) }

fn enters(keys: &[String]) -> bool { keys.iter().any(|k| matches!(k.as_str(), "return" | "ret" | "enter" | "kp_enter" | "linefeed") || ctrl(keys) && matches!(k.as_str(), "j" | "m")) }

fn presses(keys: &[String]) -> bool { keys.split_last().is_some_and(|(k, held)| matches!(k.as_str(), "space" | "spc" | "kp_space") && held.iter().all(|h| h.starts_with("shift"))) }

fn deletes(last: &str) -> bool { matches!(last, "delete" | "del") }

pub fn guarded(combo: &str) -> bool {
    let keys = parts(combo);
    let last = keys.last().map(String::as_str).unwrap_or("");
    deletes(last) || enters(&keys) || presses(&keys) || last == "d" && ctrl(&keys)
}

pub async fn key(cx: &Ctx, w: &str, combo: &str) -> Result<()> {
    if !guarded(combo) { return Ok(()) }
    let keys = parts(combo);
    let last = keys.last().map(String::as_str).unwrap_or("");
    let enter = enters(&keys);
    let v = observe::now(cx, w).await?;
    let term = terminal(&v.win.class);
    if enter && term { return ask(cx, format!("Run what is typed in {}?", v.win.class), &[]).await }
    if term { return Ok(()) }
    if deletes(last) { return ask(cx, format!("Press {combo} in {}? It can delete what is selected.", name(&v.win)), &["delete"]).await }
    let near: Vec<&str> = v.els.iter().filter(|e| risky(&e.label)).map(|e| e.label.as_str()).take(3).collect();
    if (enter || presses(&keys)) && !near.is_empty() { return ask(cx, format!("Press {combo} in {}? It shows {}.", name(&v.win), near.join(", ")), &near.iter().flat_map(|n| terms(n)).collect::<Vec<_>>()).await }
    if enter && chat(&v.win) && !keys.iter().any(|k| k == "shift") { return ask(cx, format!("Press {combo} in {}? It can send what is typed.", name(&v.win)), SENDS).await }
    Ok(())
}

pub async fn text(cx: &Ctx, w: &str, text: &str, enter: bool) -> Result<()> {
    if !enter && !text.contains(['\n', '\r']) { return Ok(()) }
    let v = view(cx, w).await?;
    if terminal(&v.win.class) { return if text.trim().is_empty() { key(cx, w, "Return").await } else { ask(cx, format!("Run `{}` in {}?", text.trim(), v.win.class), &[]).await } }
    if chat(&v.win) { return ask(cx, format!("Send {:?} in {}?", text.trim(), name(&v.win)), SENDS).await }
    if enter { key(cx, w, "Return").await } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_the_request_forbids_is_seen() {
        for (ask, term) in [("Save it as a draft. Do not submit it.", "submit"), ("stop there and don't pay", "pay"), ("write it without sending", "send"), ("Never delete it", "delete")] { assert!(forbids(ask, term), "{ask}") }
        for (ask, term) in [("Do not archive it. Then send it", "send"), ("don't forget to send it", "send"), ("submit it", "submit")] { assert!(!forbids(ask, term), "{ask}") }
    }

    struct Shows(&'static str, &'static str);
    impl dome_core::Screen for Shows {
        fn windows(&self) -> futures::future::BoxFuture<'_, Result<Vec<dome_core::Window>>> { Box::pin(async { Ok(vec![]) }) }
        fn find<'a>(&'a self, _: &'a str) -> futures::future::BoxFuture<'a, Result<dome_core::Window>> { Box::pin(async { anyhow::bail!("none") }) }
        fn look<'a>(&'a self, w: Option<&'a str>) -> futures::future::BoxFuture<'a, Result<dome_core::View>> {
            let els = vec![dome_core::Element { id: 1, kind: "btn".into(), label: self.1.into(), at: Default::default(), sure: 1.0, changed: false }];
            Box::pin(async move { Ok(dome_core::View { frame: 1, win: dome_core::Window { id: w.unwrap().into(), class: self.0.into(), ..Default::default() }, els, changed: false }) })
        }
    }

    #[tokio::test]
    async fn every_line_run_in_a_terminal_asks_and_space_only_near_a_risky_button() {
        let _one = observe::tests::ONE.lock().await;
        for (class, label, free, asks) in [("foot", "Delete", ["space", "ctrl+c", "j"], ["Return", "ctrl+j", "Ctrl+m"]), ("app", "Delete", ["ctrl+space", "ctrl+d", "m"], ["space", "shift+space", "Return+shift"]), ("app", "Open", ["space", "Return", "ctrl+j"], ["Delete", "shift+Delete", "del"])] {
            let cx = crate::testing::answering("shows", false);
            let mut s = std::sync::Arc::try_unwrap(cx.s).ok().unwrap();
            s.screen = Some(std::sync::Arc::new(Shows(class, label)));
            let (cx, w) = (Ctx { s: std::sync::Arc::new(s), cwd: cx.cwd, from: cx.from, since: cx.since, task: cx.task, private: false, log: cx.log }, format!("0x{class}{label}"));
            for k in free { assert!(key(&cx, &w, k).await.is_ok(), "{k} in {class} with {label}") }
            for k in asks { assert!(key(&cx, &w, k).await.is_err(), "{k} in {class} with {label}") }
            if class != "foot" { continue }
            for t in ["ls", "fd . -x rm", "rg --pre sh x", "tree -o a", ""] { assert!(text(&cx, &w, t, true).await.is_err(), "{t}") }
            assert!(text(&cx, &w, "ls", false).await.is_ok(), "typed, not run");
        }
    }

    #[test]
    fn labels_are_judged_by_whole_words() {
        for bad in ["Delete", "Send now", "Empty Trash…", "Vaciar papelera", "Pay $20", "Cerrar sesión", "Leave", "Don’t Save", "Don't save", "Close without saving", "Salir", "No guardar"] { assert!(risky(bad), "{bad}") }
        for ok in ["Sender", "Postcards", "Open", "Save", "Leave a comment", "Cancel", "Information", "Resend later was a long sentence about how to delete things"] { assert!(!risky(ok), "{ok}") }
        assert!(terminal("org.gnome.Ptyxis") && !terminal("firefox"));
    }

    #[tokio::test]
    async fn one_yes_in_the_chat_covers_one_matching_action() {
        let cx = crate::testing::answering("leave", false);
        let send = |cx: Ctx| async move { ask(&cx, "Press Send?".into(), SENDS).await.is_ok() };
        assert!(!send(cx.clone()).await);
        cx.log.lock().unwrap().leave = Some("Send \"hi\" to Ana?".into());
        assert!(ask(&cx, "Press Delete account?".into(), &terms("Delete account")).await.is_err(), "a yes to sending is not a yes to deleting");
        assert!(send(cx.clone()).await);
        assert!(!send(cx.clone()).await, "used up");
        let win = |title: &str| dome_core::Window { class: "chrome".into(), title: title.into(), ..Default::default() };
        assert!(chat(&win("(2) WhatsApp")) && chat(&win("Inbox - Gmail")) && !chat(&win("Signals and noise")));
    }
}
