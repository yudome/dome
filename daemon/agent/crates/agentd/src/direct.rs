use dome_core::serde_json::{Value, json};

pub struct Direct { pub tool: &'static str, pub args: Value, pub reply: String }

const POLITE: &[&str] = &["please", "por favor", "can you", "could you", "puedes", "hey", "ok", "lupa"];

fn plain(text: &str) -> String {
    let mut t = text.trim().to_lowercase().trim_matches(|c: char| ".!?¡¿, ".contains(c)).to_string();
    loop {
        let before = t.len();
        for p in POLITE {
            if let Some(r) = t.strip_prefix(p).filter(|r| r.starts_with([' ', ','])) { t = r.trim_matches([' ', ',']).into() }
            if let Some(r) = t.strip_suffix(p).filter(|r| r.ends_with([' ', ','])) { t = r.trim_matches([' ', ',']).into() }
        }
        if t.len() == before { return t }
    }
}

pub fn focus(text: &str) -> Option<String> {
    let t = plain(text);
    let name = ["focus on ", "focus ", "switch to ", "enfoca "].iter().find_map(|p| t.strip_prefix(p))?.to_string();
    let more = [" and ", " then ", " y ", "workspace", "space ", ","].iter().any(|w| name.contains(w));
    (!more && name.split(' ').count() <= 5).then_some(name)
}

pub fn focused(window: String) -> Direct { Direct { tool: "desktop", args: json!({"action": FOCUS, "args": {"window": window}}), reply: "It has the focus.".into() } }

pub const FOCUS: &str = "windows.focus";

pub fn read(text: &str) -> Option<Direct> {
    let t = plain(text);
    let act = |tool, action: &str, args: Value, reply: &str| Some(Direct { tool, args: json!({"action": action, "args": args}), reply: reply.into() });
    let volume = 0.05;
    match t.as_str() {
        "volume up" | "turn the volume up" | "turn up the volume" | "louder" | "sube el volumen" | "más alto" => return act("system", "audio.step", json!({"step": volume}), "Volume up."),
        "volume down" | "turn the volume down" | "turn down the volume" | "quieter" | "baja el volumen" | "más bajo" => return act("system", "audio.step", json!({"step": -volume}), "Volume down."),
        "next song" | "next track" | "skip this song" | "siguiente canción" => return act("system", "media.next", json!({}), "Next track."),
        "previous song" | "previous track" | "canción anterior" => return act("system", "media.previous", json!({}), "Previous track."),
        "lock" | "lock the screen" | "lock the computer" | "bloquea la pantalla" => return act("desktop", "lockscreen.lock", json!({"lock": true}), "Locking."),
        "undo" | "undo that" | "undo it" | "deshaz eso" | "deshacer" => return Some(Direct { tool: "undo", args: json!({}), reply: String::new() }),
        _ => {}
    }
    if let Some(d) = look(&t) { return Some(d) }
    for p in ["go to workspace ", "switch to workspace ", "workspace ", "ve al espacio "] {
        if let Some(n) = t.strip_prefix(p).and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=99).contains(n)) { return act("desktop", "workspaces.focus", json!({"focus": n}), &format!("Workspace {n}.")) }
    }
    let percent = ["set the volume to ", "set volume to ", "volume to ", "volume ", "pon el volumen al "].iter().find_map(|p| t.strip_prefix(p)).map(|n| n.trim_end_matches(" percent").trim_end_matches('%').trim());
    if let Some(n) = percent.and_then(|n| n.parse::<u32>().ok()).filter(|n| *n <= 100) { return act("system", "audio.volume", json!({"level": n as f64 / 100.0}), &format!("Volume at {n}%.")) }
    for p in ["open ", "launch ", "start ", "abre ", "abrir "] {
        if let Some(app) = t.strip_prefix(p).map(str::trim).filter(|a| !a.is_empty() && a.split(' ').count() <= 4 && !a.contains(['/', '~', '$', ',', ':'])) {
            return Some(Direct { tool: "open", args: json!({"app": app, "exact": true}), reply: String::new() })
        }
    }
    None
}

const SCHEMES: &[&str] = &["violet", "sunset", "rose", "mint", "blue", "ember", "peach", "lemon", "lime", "aurora", "candy", "lagoon", "berry", "pearl", "graphite", "midnight"];
const BUBBLES: &[&str] = &["white", "green", "pink", "yellow", "violet"];
const SMALL: &[&str] = &["make", "turn", "change", "set", "switch", "use", "be", "become", "go", "i", "want", "the", "a", "your", "you", "yourself", "to", "in", "into", "with", "color", "colour", "colors", "colours", "scheme", "face", "inside", "bubble", "bubbles", "messages", "now"];
const ABOUT: &[&str] = &["you", "your", "yourself", "bubble", "bubbles", "be", "become"];

fn look(t: &str) -> Option<Direct> {
    let words: Vec<&str> = t.split_whitespace().collect();
    let (small, names): (Vec<&str>, Vec<&str>) = words.iter().partition(|w| SMALL.contains(w));
    let [name] = names[..] else { return None };
    let bubble = small.iter().any(|w| w.starts_with("bubble") || *w == "messages");
    if !small.iter().any(|w| ABOUT.contains(w)) || !(if bubble { BUBBLES } else { SCHEMES }).contains(&name) { return None }
    let title = format!("{}{}", name[..1].to_uppercase(), &name[1..]);
    let (key, reply) = if bubble { ("bubble", format!("{title} bubbles from now on.")) } else { ("scheme", format!("{title} it is.")) };
    Some(Direct { tool: "settings", args: json!({"action": "lupa.look", "args": {key: name}}), reply })
}

pub fn worded(e: &str) -> String {
    let e = e.strip_prefix("yudaemond refused: ").unwrap_or(e);
    if e == "NoDefaultSink" { return "there is no sound output".into() }
    if e.contains(' ') || !e.chars().skip(1).any(char::is_uppercase) { return e.into() }
    let mut out = String::new();
    for c in e.chars() { if c.is_uppercase() && !out.is_empty() { out.push(' ') } out.extend(c.to_lowercase()) }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_error_is_told_in_words() {
        for (e, told) in [("yudaemond refused: NoDefaultSink", "there is no sound output"), ("yudaemond refused: TargetChanged", "target changed"), ("no window 4", "no window 4")] { assert_eq!(worded(e), told) }
    }

    #[test]
    fn colours_change_by_asking() {
        let args = |t: &str| read(t).filter(|d| d.args["action"] == "lupa.look").map(|d| d.args["args"].clone());
        for t in ["Make yourself mint", "Lupa, be mint please", "change your colour to mint", "can you turn your face mint"] { assert_eq!(args(t), Some(json!({"scheme": "mint"})), "{t}") }
        for t in ["make your bubbles pink", "pink bubbles please", "use pink bubbles"] { assert_eq!(args(t), Some(json!({"bubble": "pink"})), "{t}") }
        for t in ["make the text blue", "make your bubbles mint", "make yourself blue and open kitty", "make yourself useful", "blue"] { assert!(args(t).is_none(), "{t}") }
    }

    #[test]
    fn only_a_plain_focus_names_a_window() {
        assert_eq!(focus("Focus the foot terminal window.").as_deref(), Some("the foot terminal window"));
        for t in ["focus the terminal and type ls", "switch to workspace 3", "why did it lose focus", "focus on the terminal, then close it"] { assert!(focus(t).is_none(), "{t}") }
    }

    #[test]
    fn only_whole_plain_commands_skip_the_model() {
        let tool = |t: &str| read(t).map(|d| (d.tool, d.args));
        assert_eq!(tool("Volume up, please."), Some(("system", json!({"action":"audio.step","args":{"step":0.05}}))));
        assert_eq!(tool("Lupa, abre Firefox"), Some(("open", json!({"app":"firefox","exact":true}))));
        assert_eq!(tool("go to workspace 3").unwrap().1["args"]["focus"], 3);
        assert_eq!(tool("Set the volume to 30%.").unwrap().1["args"]["level"], 0.3);
        assert!(tool("set the volume to 300%").is_none() && tool("set the volume to 30% and play music").is_none());
        assert_eq!(tool("Undo that!").unwrap().0, "undo");
        for t in ["open the pdf I got yesterday, then print it", "open ~/a.pdf", "undo the last commit", "workspace 3 and open kitty", "turn the volume up when the call ends", "ok", ""] {
            assert!(tool(t).is_none(), "{t}");
        }
    }
}
