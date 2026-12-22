use crate::{bash::read_only, observe};
use dome_core::{Ctx, Result, agent::DENIED};

const RISKY: &[&str] = &["delete", "remove", "erase", "discard", "empty trash", "format", "uninstall", "reset", "overwrite", "replace", "send", "submit", "publish", "post", "share", "pay", "buy", "purchase", "order", "checkout", "subscribe", "deactivate", "close account", "transfer", "sign out", "log out", "shut down", "power off", "restart",
    "eliminar", "borrar", "quitar", "vaciar", "descartar", "desinstalar", "restablecer", "sobrescribir", "reemplazar", "enviar", "publicar", "compartir", "pagar", "comprar", "pedir", "transferir", "cerrar sesión", "apagar", "reiniciar"];
const TERMINALS: &[&str] = &["kitty", "foot", "alacritty", "ghostty", "wezterm", "konsole", "terminal", "ptyxis", "console", "xterm", "dome.harness"];

const CHATS: &[&str] = &["whatsapp", "telegram", "signal", "discord", "vesktop", "slack", "messenger", "messages", "element", "teams", "instagram", "gmail", "outlook", "thunderbird"];
const SENDS: &[&str] = &["send", "message", "reply", "enviar", "mensaje"];

fn words(s: &str) -> Vec<String> { s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect() }

fn has(words: &[String], term: &str) -> bool { let t: Vec<&str> = term.split(' ').collect(); words.windows(t.len()).any(|w| w == t) }

fn terms(label: &str) -> Vec<&'static str> { let w = words(label); RISKY.iter().copied().filter(|r| w.len() <= 6 && has(&w, r)).collect() }

pub fn risky(label: &str) -> bool { !terms(label).is_empty() }

fn name(w: &dome_core::Window) -> &str { if w.title.is_empty() { &w.class } else { &w.title } }

pub fn chat(w: &dome_core::Window) -> bool { let w = words(&format!("{} {}", w.class, w.title)); CHATS.iter().any(|c| has(&w, c)) }

fn terminal(class: &str) -> bool { let c = class.to_lowercase(); TERMINALS.iter().any(|t| c.contains(t)) }

async fn view(cx: &Ctx, w: &str) -> Result<dome_core::View> { match observe::known(w) { Some(v) => Ok(v), None => observe::take(cx, Some(w)).await } }

async fn ask(cx: &Ctx, q: String, about: &[&str]) -> Result<()> {
    {
        let mut log = cx.log.lock().unwrap();
        if log.leave.as_deref().is_some_and(|l| { let l = words(l); about.iter().any(|t| has(&l, t)) }) { log.leave = None; return Ok(()) }
    }
    anyhow::ensure!(cx.confirm(&q).await, DENIED);
    anyhow::ensure!(!cx.stopped(), "stopped");
    Ok(())
}

pub async fn click(cx: &Ctx, w: &str, at: (i32, i32), to: Option<(i32, i32)>) -> Result<()> {
    let v = view(cx, w).await?;
    let on = |(x, y): (i32, i32)| v.els.iter().filter(|e| x >= e.at.x && y >= e.at.y && x < e.at.x + e.at.w && y < e.at.y + e.at.h && risky(&e.label)).min_by_key(|e| e.at.w * e.at.h);
    match on(at).or_else(|| to.and_then(on)) { Some(e) => ask(cx, format!("Press {:?} in {}?", e.label, name(&v.win)), &terms(&e.label)).await, None => Ok(()) }
}

fn parts(combo: &str) -> Vec<String> { combo.to_lowercase().split('+').map(|k| k.trim().to_string()).collect() }

fn enters(last: &str) -> bool { matches!(last, "return" | "enter" | "kp_enter") }

fn deletes(last: &str) -> bool { matches!(last, "delete" | "del") }

pub fn guarded(combo: &str) -> bool {
    let keys = parts(combo);
    let last = keys.last().map(String::as_str).unwrap_or("");
    deletes(last) || enters(last) || last == "d" && keys.iter().any(|k| k == "ctrl" || k == "control")
}

pub async fn key(cx: &Ctx, w: &str, combo: &str) -> Result<()> {
    if !guarded(combo) { return Ok(()) }
    let keys = parts(combo);
    let last = keys.last().map(String::as_str).unwrap_or("");
    let enter = enters(last);
    let v = view(cx, w).await?;
    let term = terminal(&v.win.class);
    if enter && term { return ask(cx, format!("Run what is typed in {}?", v.win.class), &[]).await }
    if term { return Ok(()) }
    if deletes(last) { return ask(cx, format!("Press {combo} in {}? It can delete what is selected.", name(&v.win)), &["delete"]).await }
    let near: Vec<&str> = v.els.iter().filter(|e| risky(&e.label)).map(|e| e.label.as_str()).take(3).collect();
    if enter && !near.is_empty() { return ask(cx, format!("Press {combo} in {}? It shows {}.", name(&v.win), near.join(", ")), &near.iter().flat_map(|n| terms(n)).collect::<Vec<_>>()).await }
    if enter && chat(&v.win) && !keys.iter().any(|k| k == "shift") { return ask(cx, format!("Press {combo} in {}? It can send what is typed.", name(&v.win)), SENDS).await }
    Ok(())
}

pub async fn text(cx: &Ctx, w: &str, text: &str, enter: bool) -> Result<()> {
    if !enter && !text.contains('\n') { return Ok(()) }
    let v = view(cx, w).await?;
    if terminal(&v.win.class) { return if read_only(text.trim()) { Ok(()) } else { ask(cx, format!("Run `{}` in {}?", text.trim(), v.win.class), &[]).await } }
    if chat(&v.win) { return ask(cx, format!("Send {:?} in {}?", text.trim(), name(&v.win)), SENDS).await }
    if enter { key(cx, w, "Return").await } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels_are_judged_by_whole_words() {
        for bad in ["Delete", "Send now", "Empty Trash…", "Vaciar papelera", "Pay $20", "Cerrar sesión"] { assert!(risky(bad), "{bad}") }
        for ok in ["Sender", "Postcards", "Open", "Information", "Resend later was a long sentence about how to delete things"] { assert!(!risky(ok), "{ok}") }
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
