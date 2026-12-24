use crate::observe;
use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer};
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
pub struct Keyboard { #[serde(deserialize_with = "chords")] keys: Vec<String>, #[schemars(description = "Hold, ms.")] #[serde(default)] hold: u32, #[schemars(required)] window: Option<String> }

fn chords<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<String>, D::Error> { Vec::deserialize(d).map(joined) }

fn joined(keys: Vec<String>) -> Vec<String> {
    let held = |k: &str| k.split('+').all(|p| ["ctrl", "control", "shift", "alt", "super"].contains(&p.trim().to_lowercase().as_str()));
    keys.into_iter().fold(vec![], |mut out: Vec<String>, k| {
        match out.last_mut() { Some(last) if held(last) => { last.push('+'); last.push_str(&k) } _ => out.push(k) }
        out
    })
}

fn spelled(keys: &[String]) -> Option<String> {
    let text: String = keys.iter().map(|k| match k.as_str() { "space" | "Space" => Some(' '), k => k.chars().next().filter(|c| k.chars().count() == 1 && !c.is_control()) }).collect::<Option<_>>()?;
    let letters: std::collections::HashSet<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    (keys.len() >= 8 && letters.len() >= 5).then_some(text)
}

fn step(k: &str, hold: u32) -> serde_json::Value {
    let sign = match k { "asterisk" => "*", "plus" => "+", _ => k };
    if hold == 0 && sign.len() == 1 && sign.chars().all(|c| c.is_ascii_punctuation() || c.is_ascii_uppercase()) { json!({"do":"text","text":sign}) } else { json!({"do":"key","keys":k,"hold":hold}) }
}

impl Tool for Keyboard {
    const NAME: &'static str = "keyboard";
    const DESC: &'static str = "Press keys in order, like ctrl+s, Return, Down.";
    fn say(&self) -> String { format!("key {}", self.keys.join(" ")) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let w = observe::window(&cx, self.window).await?;
        anyhow::ensure!(self.hold <= 5000, "hold is at most 5000 ms; nothing was pressed");
        if self.hold == 0 && let Some(text) = spelled(&self.keys) { return crate::type_text::Type::plain(text, Some(w)).run(cx).await }
        anyhow::ensure!(!self.keys.is_empty() && self.keys.len() <= 50, "give 1 to 50 keys");
        if self.keys.iter().any(|k| crate::risk::guarded(k)) { observe::current(&cx, &w).await? }
        crate::type_text::moved();
        let begun = crate::daemon::now_ms();
        let mut steps = vec![];
        for (i, k) in self.keys.iter().enumerate() {
            if i > 0 && crate::risk::guarded(k) {
                cx.input()?.send(&cx, &w, std::mem::take(&mut steps).into()).await?;
                observe::after(&cx, &w).await;
            }
            crate::risk::key(&cx, &w, k).await?;
            steps.push(step(k, self.hold));
        }
        cx.input()?.send(&cx, &w, steps.into()).await?;
        let saves = self.keys.iter().any(|k| k.eq_ignore_ascii_case("ctrl+s"));
        let title = async |yes: bool| if yes { cx.screen().ok()?.windows().await.ok()?.into_iter().find(|x| x.id == w).map(|x| x.title) } else { None };
        let was = title(saves).await;
        let file = async { match &was { Some(t) => crate::daemon::written(begun, t).await, None => None } };
        let ((mut now, _), mut file) = tokio::join!(observe::after(&cx, &w), file);
        if file.is_none() && let Some(t) = title(saves).await && was.as_ref() != Some(&t) { file = crate::daemon::written(begun, &t).await }
        if let Some(p) = file { now = format!("{p}\n{now}") }
        let copies = self.keys.iter().any(|k| ["ctrl+c", "ctrl+x", "ctrl+insert", "ctrl+shift+c"].contains(&k.to_lowercase().as_str()));
        let copied = if copies { crate::daemon::copied(begun).await } else { None };
        anyhow::ensure!(copied != Some(Some(0)), "the keys were sent, but copying does not work in this window: the clipboard is empty now and trying again will not help. Use clipboard do=copy with the text you see");
        Ok(match copied {
            Some(Some(n)) => format!("{now}\nCopied, {n} characters are on the clipboard now."),
            Some(None) => format!("Nothing was copied. {now}"),
            None => now,
        }.into())
    }
}
register!(Keyboard);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_held_key_joins_the_next_one() {
        let keys = |k: &str| serde_json::from_value::<Keyboard>(json!({"keys": k.split(' ').collect::<Vec<_>>(), "window": null})).unwrap().keys.join(" ");
        assert_eq!(keys("ctrl h"), "ctrl+h");
        assert_eq!(keys("Ctrl shift s Return"), "Ctrl+shift+s Return");
        assert_eq!(keys("ctrl+a Delete"), "ctrl+a Delete");
        assert_eq!(keys("Down alt"), "Down alt");
    }

    #[test]
    fn spelled_words_are_text_and_game_keys_are_not() {
        let keys = |k: &str| k.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(spelled(&keys("w r i t e space w e")).as_deref(), Some("write we"));
        for k in ["w a s d w a s d w a s d", "h i", "Down Down Up Up Left Left Right Right", "ctrl+a b c d e f g h i"] { assert_eq!(spelled(&keys(k)), None, "{k}") }
    }

    #[test]
    fn a_sign_that_needs_shift_is_typed() {
        for k in ["*", "asterisk"] { assert_eq!(step(k, 0), json!({"do":"text","text":"*"})) }
        assert_eq!(step("B", 0), json!({"do":"text","text":"B"}));
        for k in ["ctrl+plus", "5", "Return"] { assert_eq!(step(k, 0)["do"], "key", "{k}") }
    }
}
