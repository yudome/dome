use crate::Lupa;
use base64::{Engine, engine::general_purpose::STANDARD};
use dome_remote::{clip::{BIGGEST, Clip}, rights::Right};
use iroh::endpoint::Connection;
use rune::{ClipboardContent, ClipboardImage, Tx};
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};

const SECRET: [&str; 4] = ["ConcealedType", "TransientType", "passwordManagerHint", "ExcludeClipboardContentFromMonitorProcessing"];

fn mark(c: &Clip) -> u64 { let mut h = DefaultHasher::new(); (c.image, &c.data).hash(&mut h); h.finish() }

pub fn secret(kinds: &[String]) -> bool { kinds.iter().any(|k| SECRET.iter().any(|s| k.to_lowercase().contains(&s.to_lowercase()))) }

pub async fn send(line: Connection, v: Value) {
    let data = if v["image"] == true { STANDARD.decode(v["data"].as_str().unwrap_or("")).unwrap_or_default() } else { v["data"].as_str().unwrap_or("").into() };
    let _ = dome_remote::clip::send(&line, &Clip { image: v["image"] == true, data }).await;
}

impl Lupa {
    fn shares(&self) -> bool { self.screen.clip && self.screen.clip_on }

    pub fn want_clip(&mut self, want: bool) {
        let want = want && self.screen.clip && self.rights.has(Right::Clipboard);
        if want == self.screen.clip_on { return }
        self.screen.clip_on = want;
        self.say(json!({"clip": want}));
    }

    pub fn told_clip(&mut self, v: &Value) { if let Some(why) = v["trouble"].as_str() { (self.screen.clip, self.screen.clip_on) = (false, false); self.screen.sound_trouble = format!("No shared clipboard: {why}") } }

    pub fn take_clip(&mut self, tx: &mut Tx) {
        let Some(c) = self.screen.eye.clip.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|_| self.shares()) else { return };
        self.screen.clip_mark = mark(&c);
        if c.image { if let Some(i) = ClipboardImage::from_png(c.data) { tx.copy_rich(ClipboardContent::new("").with_image(i)) } }
        else if let Ok(text) = String::from_utf8(c.data) { tx.copy(text) }
    }

    pub fn give_clip(&mut self, c: Clip) {
        if !self.shares() || c.data.is_empty() || c.data.len() > BIGGEST || std::mem::replace(&mut self.screen.clip_mark, mark(&c)) == mark(&c) { return }
        let data = if c.image { STANDARD.encode(&c.data) } else { String::from_utf8(c.data).unwrap_or_default() };
        self.say(json!({"clipped": {"image": c.image, "data": data}}));
    }

    pub fn look_clip(&self, tx: &mut Tx) {
        if !self.shares() { return }
        tx.clipboard_formats(|_: &mut crate::Dome, kinds, tx| {
            if secret(&kinds) { return }
            tx.read_clipboard(|s: &mut crate::Dome, c, _| {
                if secret(c.offered_types()) || !c.files().is_empty() { return }
                let new = c.image().map_or_else(|| Clip { image: false, data: c.text().into() }, |i| Clip { image: true, data: i.png().into() });
                s.give_clip(new);
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_password_manager_copied_is_known() {
        assert!(secret(&["public.utf8-plain-text".into(), "org.nspasteboard.ConcealedType".into()]));
        assert!(secret(&["text/plain".into(), "x-kde-passwordManagerHint".into()]));
        assert!(!secret(&["text/plain".into(), "image/png".into()]));
    }

    #[test]
    fn a_copy_goes_out_once_and_never_back_to_where_it_came_from() {
        let mut s = Lupa::default();
        let c = |t: &str| Clip { image: false, data: t.into() };
        s.give_clip(c("a"));
        assert_eq!(s.screen.clip_mark, 0, "off until used");
        (s.screen.clip, s.screen.clip_on) = (true, true);
        s.give_clip(c("a"));
        let first = s.screen.clip_mark;
        assert!(first == mark(&c("a")) && first != mark(&Clip { image: true, data: b"a".into() }));
    }
}
