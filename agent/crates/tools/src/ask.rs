use dome_core::{Ctx, Out, Result, Tool, agent::DENIED, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Ask { #[schemars(description = "What exactly, and to whom.")] question: String }

fn of_files(q: &str) -> bool {
    let q = q.to_lowercase();
    let word = |list: &[&str]| q.split(|c: char| !c.is_alphanumeric()).any(|w| list.contains(&w));
    word(&["delete", "remove", "erase", "trash", "eliminar", "borrar"]) && (q.split_whitespace().any(|w| w.trim_matches(['"', '\'', '`', '(']).starts_with(['/', '~'])) || word(&["file", "files", "folder", "folders", "archivo", "archivos", "carpeta"]))
}

impl Tool for Ask {
    const NAME: &'static str = "ask";
    const DESC: &'static str = "Ask the user yes or no in the chat. Do it right before you send a message or email, post, pay, or delete or change an account. files and system ask by themselves.";
    fn say(&self) -> String { "asking".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        anyhow::ensure!(!self.question.trim().is_empty(), "say what you want to do");
        anyhow::ensure!(!of_files(&self.question), "not asked: files shows the user the exact paths and asks by itself. Call files now");
        if !cx.confirm(self.question.trim()).await { return Ok(DENIED.into()) }
        cx.log.lock().unwrap().leave = Some(self.question);
        Ok("the user said yes".to_string().into())
    }
}
register!(Ask);

#[cfg(test)]
mod tests {
    use super::of_files;
    #[test]
    fn deleting_files_is_left_to_files() {
        for q in ["Do you want to permanently delete /tmp/a.txt?", "Delete '~/x y'?", "Delete these 3 files for good?", "¿Borrar la carpeta fotos?"] { assert!(of_files(q), "{q}") }
        for q in ["Delete your account on example.com?", "Send the file a.pdf to Ana?", "Delete the message to Ana?", "Post /tmp/a.png?"] { assert!(!of_files(q), "{q}") }
    }
}
