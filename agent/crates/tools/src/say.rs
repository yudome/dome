use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum About { #[default] AskedFor, NotDone, DoneReport }

#[derive(Deserialize, JsonSchema)]
pub struct Say { text: String, #[schemars(required)] #[serde(default)] about: About }

fn finished(cx: &Ctx) -> Result<()> {
    let last = {
        let log = cx.log.lock().unwrap();
        let mut acts = log.acts.iter().rev().filter(|a| !a.reads);
        let last = acts.next();
        let note = last.is_some_and(|a| !a.ok && a.tool == "memory" && ["skill", "lesson"].contains(&a.args["kind"].as_str().unwrap_or("")));
        if note { acts.find(|a| a.tool != "memory").or(last) } else { last }.map(|a| a.ok)
    };
    anyhow::ensure!(last == Some(true), "{}", if last.is_none() { "nothing was done for this request yet, and earlier results may be out of date: look again and do it, or use say if it was only a question" } else { "the last step did not work; do it another way or say what was not done" });
    anyhow::ensure!(!crate::observe::idled(cx), "the last step changed nothing; check it, do it another way or say what was not done");
    Ok(())
}

impl Tool for Say {
    const NAME: &'static str = dome_core::agent::SAY;
    const DESC: &'static str = "Tell the user an answer or what was not done. Ends it.";
    fn reads(&self) -> bool { true }
    async fn run(self, cx: Ctx) -> Result<Out> {
        if let About::DoneReport = self.about { finished(&cx)? }
        anyhow::ensure!(!self.text.trim().is_empty(), "nothing was said: text is empty");
        Ok("said".into())
    }
}
register!(Say);

#[derive(Deserialize, JsonSchema)]
pub struct Finish {}

impl Tool for Finish {
    const NAME: &'static str = dome_core::agent::FINISH;
    const DESC: &'static str = "All is done.";
    fn reads(&self) -> bool { true }
    async fn run(self, cx: Ctx) -> Result<Out> {
        finished(&cx)?;
        Ok("done".into())
    }
}
register!(Finish);

#[cfg(test)]
mod tests {
    use crate::testing::*;
    use serde_json::json;

    #[tokio::test]
    async fn done_needs_a_step_that_worked() {
        let cx = cx("finish");
        let act = |ok| cx.log.lock().unwrap().acts.push(dome_core::Act { tool: "mouse".into(), args: json!({}), out: String::new(), ok, verified: false, denied: false, reads: false, at: 0, ms: 0 });
        assert!(run(&cx, "done", json!({})).await.is_err());
        let report = json!({"text": "I did it.", "about": "done_report"});
        assert!(run(&cx, "say", report.clone()).await.is_err(), "a report needs the same proof");
        assert!(run(&cx, "say", json!({"text": "391"})).await.is_ok());
        act(true);
        assert!(run(&cx, "done", json!({})).await.is_ok() && run(&cx, "say", report).await.is_ok());
        cx.log.lock().unwrap().acts.last_mut().unwrap().out = format!("sent. {}", crate::observe::SAME);
        assert!(run(&cx, "done", json!({})).await.is_err(), "it changed nothing");
        act(false);
        assert!(run(&cx, "done", json!({})).await.is_err());
        let note = |kind: &str| cx.log.lock().unwrap().acts.push(dome_core::Act { tool: "memory".into(), args: json!({"kind": kind}), out: String::new(), ok: false, verified: false, denied: false, reads: false, at: 0, ms: 0 });
        note("lesson");
        assert!(run(&cx, "done", json!({})).await.is_err(), "the step before the note failed");
        act(true);
        note("lesson");
        assert!(run(&cx, "done", json!({})).await.is_ok(), "her own note is not the job");
        note("preference");
        assert!(run(&cx, "done", json!({})).await.is_err(), "the user asked for that one");
    }
}
