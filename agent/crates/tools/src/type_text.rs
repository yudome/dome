use crate::observe;
use dome_core::{Ctx, Element, Out, Result, Tool, register};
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

fn ahead(typed: &str, els: &[Element], most: usize) -> Option<String> {
    let done: Vec<&str> = typed.split_whitespace().collect();
    let lines: Vec<&Element> = els.iter().filter(|e| e.kind == "text").collect();
    let words: Vec<(usize, &str)> = lines.iter().enumerate().flat_map(|(i, e)| e.label.split_whitespace().map(move |w| (i, w))).collect();
    let (n, at) = (3..=done.len().min(8)).rev().find_map(|n| words.windows(n).rposition(|w| w.iter().map(|w| w.1).eq(done[done.len() - n..].iter().copied())).map(|at| (n, at)))?;
    let line = lines[words[at + n - 1].0].at;
    let next: Vec<&str> = words[at + n..].iter().take_while(|(i, _)| (lines[*i].at.h - line.h).abs() * 3 <= line.h).take(most).map(|w| w.1).collect();
    (!next.is_empty()).then(|| next.join(" "))
}

fn copied(w: &str, text: &str, els: &[Element]) -> Option<std::result::Result<String, String>> {
    let mut last = LAST.lock().unwrap();
    let l = last.as_mut().filter(|l| l.win == w && l.at.elapsed() < Duration::from_secs(60))?;
    if l.held.as_deref() == Some(text) { return None }
    let next = ahead(&l.text, els, 60)?;
    let (next, new): (Vec<&str>, Vec<&str>) = (next.split(' ').collect(), text.split_whitespace().collect());
    let n = new.len().min(3);
    if n < 2 { return None }
    let done: Vec<&str> = l.text.split_whitespace().collect();
    if let Some(k) = (1..=4).find(|k| done.ends_with(&new[..(*k).min(new.len())]) && new.len() > k + 1 && next.len() > 1 && new[*k..k + 2] == next[..2]) {
        l.held = Some(text.into());
        return Some(Err(format!("{:?} was typed just before; send only what comes after it", new[..k].join(" "))))
    }
    let at = next.windows(n).position(|x| x == &new[..n])?;
    if at == 0 && let Some(i) = (n..new.len()).find(|i| next.get(*i) != Some(&new[*i])) && let Some(k) = (1..=3).find(|k| new.len() > i + 1 && next.get(i + k..i + k + 2) == Some(&new[i..i + 2])) {
        l.held = Some(text.into());
        return Some(Err(format!("it leaves out {:?} after {:?}", next[i..i + k].join(" "), new[..i].join(" "))))
    }
    match at {
        0 if !l.text.ends_with(char::is_whitespace) && !text.starts_with(char::is_whitespace) => Some(Ok(format!(" {text}"))),
        0 => None,
        at => { l.held = Some(text.into()); Some(Err(format!("it skips {:?}, which comes first on screen", next[..at].join(" ")))) }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct Type { text: String, #[schemars(required, description = "0 for where the cursor is.")] id: Option<u32>, #[schemars(required)] window: Option<String>, #[schemars(skip)] #[serde(default)] enter: bool }

impl Type { pub fn plain(text: String, window: Option<String>) -> Self { Type { text, id: None, window, enter: false } } }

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
    const DESC: &'static str = "Type exactly this text into field id (a filled form field is replaced); start new words with a space. A final newline presses Enter.";
    fn say(&self) -> String { "Typing".into() }
    async fn run(mut self, cx: Ctx) -> Result<Out> {
        self.id = self.id.filter(|i| *i > 0);
        let w = observe::window(&cx, self.window).await?;
        let (text, enter) = match self.text.strip_suffix('\n') { Some(t) => (t, true), None => (self.text.as_str(), self.enter) };
        if let Some(id) = self.id {
            let at = observe::fresh(&cx, &w, id).await?;
            let (x, y) = (at.x + at.w / 2, at.y + at.h / 2);
            crate::risk::click(&cx, &w, (x, y), None).await?;
            cx.input()?.send(&cx, &w, json!([{"do":"click","x":x,"y":y},{"do":"wait","ms":60}])).await?;
            if observe::known(&w).is_some_and(|v| observe::form(&v) && v.els.iter().any(|e| e.id == id && e.kind == "field" && !e.label.is_empty())) { cx.input()?.send(&cx, &w, json!([{"do":"key","keys":"ctrl+a"}])).await? }
            moved();
        } else { observe::current(&cx, &w).await? }
        crate::risk::text(&cx, &w, text, enter).await?;
        if let Some(v) = observe::known(&w) && let Some(word) = observe::unread(&cx, &v, text) && !cx.log.lock().unwrap().acts.last().is_some_and(|a| a.tool == "type" && !a.ok && a.args["text"] == self.text.as_str()) {
            anyhow::bail!("nothing was typed: {word:?} is neither in the request nor on anything read so far. Use what was read, or send it again unchanged if you mean it.{}", observe::notes(&cx, &v))
        }
        let fitted = match observe::known(&w).and_then(|v| copied(&w, text, &v.els)) {
            Some(Err(why)) => anyhow::bail!("nothing was typed: {why}. If you mean it, send it again unchanged"),
            Some(Ok(t)) => Some(t),
            None => None,
        };
        let text = fitted.as_deref().unwrap_or(text);
        if let Some(why) = slip(&w, text) { anyhow::bail!("nothing was typed: {why}. If you mean it, send it again unchanged") }
        write(&cx, &w, text, enter).await?;
        typed(&w, text, enter);
        observe::did(&cx, format!("typed {:?}{}", text.chars().take(80).collect::<String>(), if enter { " and pressed Enter" } else { "" }));
        let mut now = observe::after(&cx, &w).await.0;
        if !text.is_empty() && !enter && (now.ends_with(observe::SAME) || now.contains(observe::ONLY)) {
            moved();
            let others: Vec<String> = observe::known(&w).map(|v| v.els.iter().filter(|e| Some(e.id) != self.id).map(observe::row).collect()).unwrap_or_default();
            let what = self.id.map_or("Nothing with a cursor there".into(), |id| format!("{id} is not a text field"));
            anyhow::bail!("the text did not show up. {what}, unless it hides its text; give the id of the field, one of these:\n{}", others.join("\n"))
        }
        let so_far = LAST.lock().unwrap().as_ref().map(|l| l.text.clone());
        if let Some(next) = so_far.zip(observe::known(&w)).and_then(|(t, v)| ahead(&t, &v.els, 24)) { now += &format!("\nOn screen right after what you typed: {next:?}") }
        let unsent = !enter && observe::known(&w).is_some_and(|v| crate::risk::chat(&v.win));
        Ok(if unsent { format!("{now}\nThis is typed but not sent yet; Return sends it.") } else { now }.into())
    }
}
register!(Type);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_follows_the_typed_words_is_said_only_for_text_on_screen() {
        let el = |kind: &str, label: &str, h: i32| Element { id: 1, kind: kind.into(), label: label.into(), at: dome_core::Rect { x: 0, y: 0, w: 100, h }, sure: 1.0, changed: false };
        let page = [el("text", "12 wpm", 20), el("text", "make write her it up first be", 35), el("text", "so use of the", 34), el("text", "Privacy", 12)];
        assert_eq!(ahead("what this make write her it up", &page, 12).as_deref(), Some("first be so use of the"));
        assert_eq!(ahead("it up first be", &page, 12).as_deref(), Some("so use of the"));
        assert_eq!(ahead("be so use of the", &page, 12), None);
        assert_eq!(ahead("see you at one", &[el("btn", "see you at one", 40), el("text", "Send", 40)], 12), None);
    }
    #[test]
    fn copying_from_the_screen_gets_its_space_and_no_word_is_skipped() {
        let _one = crate::observe::tests::ONE.blocking_lock();
        let w = "copying";
        let el = |label: &str| Element { id: 1, kind: "text".into(), label: label.into(), at: dome_core::Rect { x: 0, y: 0, w: 100, h: 30 }, sure: 1.0, changed: false };
        let page = [el("have word water had all these"), el("said down go there")];
        typed(w, "have word water had", false);
        assert_eq!(copied(w, "all these said", &page), Some(Ok(" all these said".into())));
        assert_eq!(copied(w, " all these said", &page), None);
        assert!(copied(w, "said down go", &page).unwrap().unwrap_err().contains("all these"));
        assert_eq!(copied(w, "said down go", &page), None, "unchanged means it");
        assert_eq!(copied(w, "something else", &page), None);
        assert!(copied(w, " had all these said", &page).unwrap().unwrap_err().contains("\"had\" was typed"), "one word twice");
        assert!(copied(w, " all these down", &page).is_none());
        assert!(copied(w, " all these said go there", &page).unwrap().unwrap_err().contains("leaves out \"down\""), "a skipped word");
        let far = [el("have word water had one two three four five six"), el("seven eight nine ten eleven twelve more to come")];
        assert!(copied(w, "more to come", &far).unwrap().unwrap_err().contains("one two"), "a skipped line");
    }
    #[test]
    fn a_first_space_is_questioned_once() {
        let _one = crate::observe::tests::ONE.blocking_lock();
        let w = "first-space";
        assert!(slip(w, " two").unwrap().contains("starts with a space"));
        assert_eq!(slip(w, " two"), None, "unchanged means it");
        typed(w, " two", false);
        assert_eq!(slip(w, " three"), None, "a space between words is right");
        moved();
        assert_eq!(slip(w, "two"), None);
    }
}
