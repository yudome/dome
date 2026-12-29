use crate::observe;
use dome_core::{Choice, Ctx, Out, Query, Rect, Result, Tool, agent::DENIED, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Ask { #[schemars(description = "What, and to whom.")] question: String, id: Option<u32> }

#[derive(Deserialize, JsonSchema)]
pub struct Pick { label: String, id: Option<u32> }

#[derive(Deserialize, JsonSchema)]
pub struct Choose {
    question: String,
    #[schemars(description = "2 to 6 answers, each with the id of its element if it is on the screen. None: the user types the answer.")] #[serde(default)] choices: Vec<Pick>,
    #[schemars(description = "Element the question is about.")] id: Option<u32>,
    window: Option<String>,
}

async fn spots(cx: &Ctx, window: Option<String>, ids: &[Option<u32>]) -> Vec<Option<Rect>> {
    let real = |id: &Option<u32>| id.filter(|i| *i > 0);
    let win = if ids.iter().any(|i| real(i).is_some()) { observe::window(cx, window).await.ok() } else { None };
    ids.iter().map(|id| observe::on_screen(win.as_deref()?, real(id)?)).collect()
}

fn of_files(q: &str) -> bool {
    let q = q.to_lowercase();
    let word = |list: &[&str]| q.split(|c: char| !c.is_alphanumeric()).any(|w| list.contains(&w));
    word(&["delete", "remove", "erase", "trash", "eliminar", "borrar"]) && (q.split_whitespace().any(|w| w.trim_matches(['"', '\'', '`', '(']).starts_with(['/', '~']) && w.contains('/')) || word(&["file", "files", "folder", "folders", "archivo", "archivos", "carpeta"]))
}

fn open_ended(q: &str) -> bool {
    let q = q.to_lowercase();
    let opens = |s: &str| s.split(|c: char| !c.is_alphanumeric()).find(|w| !w.is_empty()).is_some_and(|w| ["which", "what", "who", "where", "when", "how", "cuál", "cuáles", "qué", "quién", "dónde", "cuándo", "cómo"].contains(&w));
    opens(&q) || [". ", "? ", "! ", ": ", "\n"].iter().filter_map(|end| q.trim_end().rfind(end).map(|i| i + end.len())).max().is_some_and(|i| opens(&q[i..]))
}

fn two_ways(q: &str) -> bool {
    let bare: String = q.to_lowercase().split('"').step_by(2).collect();
    [", or ", ", o ", ", u ", "; or ", "? or ", "? o "].iter().any(|w| bare.contains(w))
}

impl Tool for Ask {
    const NAME: &'static str = "ask";
    const DESC: &'static str = "Ask yes or no right before you send a message or email, post, pay, delete or change an account. files and system ask themselves.";
    fn say(&self) -> String { "Asking you".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let q = self.question.trim().to_string();
        anyhow::ensure!(!q.is_empty(), "say what you want to do");
        anyhow::ensure!(!of_files(&q), "not asked: files shows the user the exact paths and asks by itself. Call files now");
        anyhow::ensure!(!open_ended(&q), "not asked: this only takes yes or no. Use choose to let the user pick or type which one");
        anyhow::ensure!(!two_ways(&q), "not asked: a yes would not tell which of the two. Use choose to let the user pick or type which one");
        let at = spots(&cx, None, &[self.id]).await[0];
        if cx.query(Query { q: q.clone(), at, ..Default::default() }).await.is_none() { return Ok(DENIED.into()) }
        cx.log.lock().unwrap().leave = Some(q);
        Ok("the user said yes".to_string().into())
    }
}
register!(Ask);

impl Tool for Choose {
    const NAME: &'static str = "choose";
    const DESC: &'static str = "Let the user pick one of a few answers, or type one, right where it belongs on the screen. It is not a yes to any action.";
    fn reads(&self) -> bool { true }
    fn say(&self) -> String { "Asking you".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let q = self.question.trim().to_string();
        anyhow::ensure!(!q.is_empty(), "say what to ask");
        let labels: Vec<String> = self.choices.iter().map(|c| c.label.trim().to_string()).collect();
        anyhow::ensure!(labels.is_empty() || (2..=6).contains(&labels.len()), "give 2 to 6 choices, or none to let the user type");
        anyhow::ensure!(labels.iter().enumerate().all(|(i, l)| !l.is_empty() && !labels[..i].contains(l)), "every choice needs its own label");
        let ids: Vec<Option<u32>> = std::iter::once(self.id).chain(self.choices.iter().map(|c| c.id)).collect();
        let at = spots(&cx, self.window, &ids).await;
        let choices = labels.iter().zip(&at[1..]).map(|(l, at)| Choice { label: l.clone(), at: *at }).collect();
        let Some(said) = cx.query(Query { q, at: at[0], choices, fill: labels.is_empty() }).await else { return Ok(if cx.s.park.is_on() { DENIED } else { "the user did not answer; do not guess" }.to_string().into()) };
        if labels.is_empty() { return Ok(format!("the user wrote {said:?}").into()) }
        anyhow::ensure!(labels.contains(&said), "the user did not pick one; ask in other words");
        Ok(format!("the user picked {said:?}").into())
    }
}
register!(Choose);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;
    use dome_core::{Confirm, Front};
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_question_that_needs_words_is_not_a_yes_or_no() {
        for q in ["Which file: ~/a.txt or ~/b.txt?", "There are two cats: a.png and b.png. Which one should I rename?", "¿Qué canción debo renombrar: a o b?", "¿Cuál?", "I found trip-oslo.txt and trip-rome.txt. Which one should I rename to holiday.txt?", "Hay dos: song-a.mp3 y song-b.mp3. ¿Cuál quieres renombrar a tune.mp3?"] { assert!(open_ended(q), "{q}") }
        for q in ["Send \"What time is it?\" to Ana?", "Post this. Go ahead?", "Email the report to Ana, who asked for it?", "¿Enviar el mensaje a Ana?", "Pay 20 EUR?"] { assert!(!open_ended(q), "{q}") }
    }

    #[test]
    fn a_choice_is_not_a_yes_or_no() {
        for q in ["Should I create ~/Documents/Drafts and move draft-3.txt there, or is there another folder you meant?", "¿Lo pongo en atlas, o en birch?", "Send it to Ana? Or to Bob?"] { assert!(two_ways(q), "{q}") }
        for q in ["Send \"now, or never\" to Ana?", "Pay 20 EUR to Ana?", "Post this to Ana and Bob?"] { assert!(!two_ways(q), "{q}") }
    }

    #[test]
    fn deleting_files_is_left_to_files() {
        for q in ["Do you want to permanently delete /tmp/a.txt?", "Delete '~/x y'?", "Delete these 3 files for good?", "¿Borrar la carpeta fotos?"] { assert!(of_files(q), "{q}") }
        for q in ["Delete your account on example.com?", "Send the file a.pdf to Ana?", "Delete the message to Ana?", "Clean all caches: packages (~615 MB) and trash (~1 MB)?", "Post /tmp/a.png?"] { assert!(!of_files(q), "{q}") }
    }

    struct Says(&'static str, Mutex<Vec<Query>>);
    impl Confirm for Says {
        fn ask<'a>(&'a self, _: Front, _: &'a str) -> futures::future::BoxFuture<'a, bool> { Box::pin(async { true }) }
        fn query(&self, _: Front, q: Query) -> futures::future::BoxFuture<'_, Option<String>> { self.1.lock().unwrap().push(q); Box::pin(async { Some(self.0.to_string()) }) }
    }

    #[tokio::test]
    async fn a_pick_and_a_text_come_back_and_grant_nothing() {
        let with = |said| {
            let mut c = cx("asks");
            let says = Arc::new(Says(said, Default::default()));
            let s = &c.s;
            c.s = Arc::new(dome_core::Shared { mem: s.mem.clone(), events: s.events.clone(), confirm: says.clone(), screen: None, input: None, state_dir: s.state_dir.clone(), stop: Default::default(), park: Default::default(), steer: Default::default() });
            (c, says)
        };
        let two = json!({"question": "Which report?", "choices": [{"label": "Final"}, {"label": "Draft"}]});
        let (c, says) = with("Draft");
        assert_eq!(run(&c, "choose", two.clone()).await.unwrap().1.text, "the user picked \"Draft\"");
        assert_eq!(says.1.lock().unwrap()[0].choices.len(), 2);
        assert!(c.log.lock().unwrap().leave.is_none(), "a pick is not a yes to an action");
        let (c, _) = with("");
        assert!(run(&c, "choose", two).await.is_err(), "a yes is not a pick");
        let (c, says) = with("Q4 report");
        assert_eq!(run(&c, "choose", json!({"question": "What subject?"})).await.unwrap().1.text, "the user wrote \"Q4 report\"");
        assert!(says.1.lock().unwrap()[0].fill);
        assert!(run(&c, "choose", json!({"question": "Which?", "choices": [{"label": "One"}]})).await.is_err());
    }

    struct Silent;
    impl Confirm for Silent { fn ask<'a>(&'a self, _: Front, _: &'a str) -> futures::future::BoxFuture<'a, bool> { Box::pin(std::future::pending()) } }

    #[tokio::test]
    async fn a_question_cut_off_by_a_restart_is_neither_a_no_nor_an_answer() {
        let mut c = cx("cut");
        let s = &c.s;
        c.s = Arc::new(dome_core::Shared { mem: s.mem.clone(), events: s.events.clone(), confirm: Arc::new(Silent), screen: None, input: None, state_dir: s.state_dir.clone(), stop: Default::default(), park: Default::default(), steer: Default::default() });
        let a = dome_core::Agent::new(Arc::new(dome_core::agent::Scripted(Mutex::new(vec![]))), dome_core::registry(), "");
        let shared = c.s.clone();
        tokio::spawn(async move { tokio::time::sleep(std::time::Duration::from_millis(30)).await; shared.park.now() });
        for tool in ["choose", "ask"] {
            let e = a.call(&c, tool, json!({"question": "Send it to Ana?"})).await.unwrap_err().to_string();
            assert!(e.contains("restart cut the question off"), "{tool}: {e}");
        }
    }
}
