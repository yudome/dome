use crate::observe;
use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::{sync::Mutex, time::{Duration, Instant}};

struct Typed { win: String, text: String, held: Option<String>, at: Instant }
static LAST: Mutex<Option<Typed>> = Mutex::new(None);

pub fn moved() { *LAST.lock().unwrap() = None }

fn again(before: &str, text: &str) -> Option<String> {
    let (old, new): (Vec<&str>, Vec<&str>) = (before.split_whitespace().collect(), text.split_whitespace().collect());
    (2..=old.len().min(new.len())).rev().find(|n| old[old.len() - n..] == new[..*n]).map(|n| new[..n].join(" "))
}

fn slip(w: &str, text: &str) -> Option<String> {
    let mut last = LAST.lock().unwrap();
    let Some(l) = last.as_mut().filter(|l| l.win == w && l.at.elapsed() < Duration::from_secs(60)) else {
        if !text.starts_with(' ') || text.trim().is_empty() { return None }
        *last = Some(Typed { win: w.into(), text: String::new(), held: Some(text.into()), at: Instant::now() });
        return Some("it starts with a space, but you typed nothing here yet; leave the space out unless there is text before the cursor".into())
    };
    if l.held.as_deref() == Some(text) { return None }
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let why = if let Some(same) = again(&l.text, text) { format!("{same:?} was typed just before; send only what comes after it") }
        else if word(l.text.chars().last()) && word(text.chars().next()) { format!("it would join the text before it into {:?}; start with a space", format!("{}{}", l.text.split_whitespace().last()?, text.split_whitespace().next()?)) }
        else { return None };
    l.held = Some(text.into());
    Some(why)
}

#[derive(Deserialize, JsonSchema)]
pub struct Type { text: String, #[schemars(description = "Field to click first.")] id: Option<u32>, #[schemars(required)] window: Option<String>, #[schemars(skip)] #[serde(default)] enter: bool }

pub async fn write(cx: &Ctx, w: &str, text: &str, enter: bool) -> Result<()> {
    let i = cx.input()?;
    if text.is_empty() {} else if text.contains('\n') || text.chars().count() > 300 { i.paste(cx, w, text).await? } else { i.send(cx, w, json!([{"do":"text","text":text}])).await? }
    if enter { i.send(cx, w, json!([{"do":"key","keys":"Return"}])).await? }
    Ok(())
}

fn typed(w: &str, text: &str, enter: bool) {
    let mut last = LAST.lock().unwrap();
    let before = last.take().filter(|l| l.win == w && l.at.elapsed() < Duration::from_secs(60)).map(|l| l.text).unwrap_or_default();
    let all = format!("{before}{text}");
    let kept = all.char_indices().rev().nth(400).map_or(0, |(i, _)| i);
    *last = (!enter).then(|| Typed { win: w.into(), text: all[kept..].into(), held: None, at: Instant::now() });
}

impl Tool for Type {
    const NAME: &'static str = "type";
    const DESC: &'static str = "Type exactly this text into the field id, or at the window's cursor, right after what is there; start a new word with a space. A final line break presses Enter.";
    fn say(&self) -> String { "typing".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let w = observe::window(&cx, self.window).await?;
        let (text, enter) = match self.text.strip_suffix('\n') { Some(t) => (t, true), None => (self.text.as_str(), self.enter) };
        if let Some(id) = self.id {
            let at = observe::fresh(&cx, &w, id).await?;
            let (x, y) = (at.x + at.w / 2, at.y + at.h / 2);
            crate::risk::click(&cx, &w, (x, y), None).await?;
            cx.input()?.send(&cx, &w, json!([{"do":"click","x":x,"y":y},{"do":"wait","ms":60}])).await?;
            moved();
        }
        crate::risk::text(&cx, &w, text, enter).await?;
        if let Some(why) = slip(&w, text) { anyhow::bail!("nothing was typed: {why}. If you mean it, send it again unchanged") }
        write(&cx, &w, text, enter).await?;
        typed(&w, text, enter);
        let now = observe::after(&cx, &w).await.0;
        if !text.is_empty() && !enter && now.ends_with(observe::SAME) {
            moved();
            let others: Vec<String> = observe::known(&w).map(|v| v.els.iter().filter(|e| Some(e.id) != self.id).map(observe::row).collect()).unwrap_or_default();
            let what = self.id.map_or("Nothing with a cursor there".into(), |id| format!("{id} is not a text field"));
            anyhow::bail!("the text did not show up. {what}, unless it hides its text; give the id of the field, one of these:\n{}", others.join("\n"))
        }
        let unsent = !enter && observe::known(&w).is_some_and(|v| crate::risk::chat(&v.win));
        Ok(if unsent { format!("{now}\nThis is typed but not sent yet; Return sends it.") } else { now }.into())
    }
}
register!(Type);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_first_space_is_questioned_once() {
        let w = "first-space";
        assert!(slip(w, " two").unwrap().contains("starts with a space"));
        assert_eq!(slip(w, " two"), None, "unchanged means it");
        typed(w, " two", false);
        assert_eq!(slip(w, " three"), None, "a space between words is right");
        moved();
        assert_eq!(slip(w, "two"), None);
    }
}
