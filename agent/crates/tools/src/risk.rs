use crate::{bash::read_only, observe};
use dome_core::{Ctx, Result, agent::DENIED};

const RISKY: &[&str] = &["delete", "remove", "erase", "discard", "empty trash", "format", "uninstall", "reset", "overwrite", "replace", "send", "submit", "publish", "post", "share", "pay", "buy", "purchase", "order", "checkout", "subscribe", "transfer", "sign out", "log out", "shut down", "power off", "restart",
    "eliminar", "borrar", "quitar", "vaciar", "descartar", "desinstalar", "restablecer", "sobrescribir", "reemplazar", "enviar", "publicar", "compartir", "pagar", "comprar", "pedir", "transferir", "cerrar sesión", "apagar", "reiniciar"];
const TERMINALS: &[&str] = &["kitty", "foot", "alacritty", "ghostty", "wezterm", "konsole", "terminal", "ptyxis", "console", "xterm", "dome.harness"];

pub fn risky(label: &str) -> bool {
    let words: Vec<String> = label.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect();
    words.len() <= 6 && RISKY.iter().any(|r| { let r: Vec<&str> = r.split(' ').collect(); words.windows(r.len()).any(|w| w == r) })
}

fn terminal(class: &str) -> bool { let c = class.to_lowercase(); TERMINALS.iter().any(|t| c.contains(t)) }

async fn view(cx: &Ctx, w: &str) -> Result<dome_core::View> { match observe::known(w) { Some(v) => Ok(v), None => observe::take(cx, Some(w)).await } }

async fn ask(cx: &Ctx, q: String) -> Result<()> {
    anyhow::ensure!(cx.confirm(&q).await, DENIED);
    anyhow::ensure!(!cx.stopped(), "stopped");
    Ok(())
}

pub async fn click(cx: &Ctx, w: &str, at: (i32, i32), to: Option<(i32, i32)>) -> Result<()> {
    let v = view(cx, w).await?;
    let on = |(x, y): (i32, i32)| v.els.iter().filter(|e| x >= e.at.x && y >= e.at.y && x < e.at.x + e.at.w && y < e.at.y + e.at.h && risky(&e.label)).min_by_key(|e| e.at.w * e.at.h);
    match on(at).or_else(|| to.and_then(on)) { Some(e) => ask(cx, format!("Press {:?} in {}?", e.label, v.win.class)).await, None => Ok(()) }
}

pub async fn key(cx: &Ctx, w: &str, combo: &str) -> Result<()> {
    let keys: Vec<String> = combo.to_lowercase().split('+').map(|k| k.trim().to_string()).collect();
    let (last, with) = (keys.last().map(String::as_str).unwrap_or(""), |m: &str| keys.iter().any(|k| k == m));
    let enter = matches!(last, "return" | "enter" | "kp_enter");
    if last != "delete" && !enter && !(last == "d" && with("ctrl")) { return Ok(()) }
    let v = view(cx, w).await?;
    let term = terminal(&v.win.class);
    if enter && term { return ask(cx, format!("Run what is typed in {}?", v.win.class)).await }
    if term { return Ok(()) }
    if last == "delete" { return ask(cx, format!("Press {combo} in {}? It can delete what is selected.", v.win.class)).await }
    let near: Vec<&str> = v.els.iter().filter(|e| risky(&e.label)).map(|e| e.label.as_str()).take(3).collect();
    if enter && !near.is_empty() { return ask(cx, format!("Press {combo} in {}? It shows {}.", v.win.class, near.join(", "))).await }
    Ok(())
}

pub async fn text(cx: &Ctx, w: &str, text: &str, enter: bool) -> Result<()> {
    if !enter && !text.contains('\n') { return Ok(()) }
    let v = view(cx, w).await?;
    if terminal(&v.win.class) { return if read_only(text.trim()) { Ok(()) } else { ask(cx, format!("Run `{}` in {}?", text.trim(), v.win.class)).await } }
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
}
