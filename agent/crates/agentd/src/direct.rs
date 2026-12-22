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
    for p in ["go to workspace ", "switch to workspace ", "workspace ", "ve al espacio "] {
        if let Some(n) = t.strip_prefix(p).and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=99).contains(n)) { return act("desktop", "workspaces.focus", json!({"focus": n}), &format!("Workspace {n}.")) }
    }
    for p in ["open ", "launch ", "start ", "abre ", "abrir "] {
        if let Some(app) = t.strip_prefix(p).map(str::trim).filter(|a| !a.is_empty() && a.split(' ').count() <= 4 && !a.contains(['/', '~', '$', ',', ':'])) {
            return Some(Direct { tool: "open", args: json!({"app": app, "exact": true}), reply: String::new() })
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_whole_plain_commands_skip_the_model() {
        let tool = |t: &str| read(t).map(|d| (d.tool, d.args));
        assert_eq!(tool("Volume up, please."), Some(("system", json!({"action":"audio.step","args":{"step":0.05}}))));
        assert_eq!(tool("Lupa, abre Firefox"), Some(("open", json!({"app":"firefox","exact":true}))));
        assert_eq!(tool("go to workspace 3").unwrap().1["args"]["focus"], 3);
        assert_eq!(tool("Undo that!").unwrap().0, "undo");
        for t in ["open the pdf I got yesterday, then print it", "open ~/a.pdf", "undo the last commit", "workspace 3 and open kitty", "turn the volume up when the call ends", "ok", ""] {
            assert!(tool(t).is_none(), "{t}");
        }
    }
}
