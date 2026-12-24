use dome_core::{Ctx, Out, Result, Tool, agent::DENIED, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Ask { #[schemars(description = "What exactly, and to whom.")] question: String }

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
    const DESC: &'static str = "Ask the user yes or no right before you send a message, post, pay, or delete or change an account. files and system ask by themselves.";
    fn say(&self) -> String { "asking".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        anyhow::ensure!(!self.question.trim().is_empty(), "say what you want to do");
        anyhow::ensure!(!of_files(&self.question), "not asked: files shows the user the exact paths and asks by itself. Call files now");
        anyhow::ensure!(!open_ended(&self.question), "not asked: this only takes yes or no. Use say to ask the user which one, they answer in words");
        anyhow::ensure!(!two_ways(&self.question), "not asked: a yes would not tell which of the two. Use say to ask the user which one, they answer in words");
        if !cx.confirm(self.question.trim()).await { return Ok(DENIED.into()) }
        cx.log.lock().unwrap().leave = Some(self.question);
        Ok("the user said yes".to_string().into())
    }
}
register!(Ask);

#[cfg(test)]
mod tests {
    use super::{of_files, open_ended, two_ways};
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
}
