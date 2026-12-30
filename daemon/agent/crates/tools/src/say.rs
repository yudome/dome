use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum About { AskedFor, NotDone, DoneReport }

#[derive(Deserialize, JsonSchema)]
pub struct Say { text: String, #[schemars(required)] #[serde(default)] about: Option<About> }

const FAILED: &str = "the last step did not work; do it another way, say what was not done, or call done again if the job is right as it is";

const UNSAVED: &str = "is not saved yet";

async fn kept(cx: &Ctx) -> Result<()> {
    if cx.log.lock().unwrap().acts.iter().any(|a| !a.ok && a.out.contains(UNSAVED)) { return Ok(()) }
    if let Some(t) = crate::observe::unsaved(cx).await { anyhow::bail!("{t:?} {UNSAVED}: save it if the user asked for that, else call done again") }
    if let Some(t) = crate::observe::pending(cx).await { anyhow::bail!("{t:?} is still open with a button to keep and one to cancel, so what you set there {UNSAVED}: press the one the user wants, or call done again if it is right as it is") }
    Ok(())
}

fn finished(cx: &Ctx) -> Result<()> {
    let last = {
        let log = cx.log.lock().unwrap();
        let mut acts = log.acts.iter().rev().filter(|a| !a.reads);
        let last = acts.next();
        let note = last.is_some_and(|a| !a.ok && a.tool == "memory" && ["skill", "lesson"].contains(&a.args["kind"].as_str().unwrap_or("")));
        let shown = log.acts.iter().rev().take_while(|a| a.reads).any(|a| a.ok && a.verified && ["verify", "wait"].contains(&a.tool.as_str()));
        let told = log.acts.iter().rev().take_while(|a| a.reads).any(|a| !a.ok && a.out.contains(FAILED)) && log.acts.iter().any(|a| a.ok && !a.reads);
        if note { acts.find(|a| a.tool != "memory").or(last) } else { last }.map(|a| a.ok || shown || told)
    };
    anyhow::ensure!(last == Some(true), "{}", if last.is_none() { "nothing was done for this request yet, and earlier results may be out of date: look again and do it, or use say if it was only a question" } else { FAILED });
    anyhow::ensure!(!crate::observe::idled(cx), "the last step changed nothing; check it, do it another way or say what was not done");
    if let Some(d) = cx.log.lock().unwrap().doubt.take() { anyhow::bail!("not shown to be done: {d}\nFinish it, say what was not done, or call done again if it is right as it is") }
    Ok(())
}

fn listing(text: &str) -> bool { let t = text.trim_start_matches(['"', ' ']); t.starts_with("win w") && t.contains(" frame ") }

impl Tool for Say {
    const NAME: &'static str = dome_core::agent::SAY;
    const DESC: &'static str = "Answer, or tell what was not done; about says which. Ends it.";
    fn reads(&self) -> bool { true }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let first = self.text.trim_start().to_lowercase();
        let acted = cx.log.lock().unwrap().acts.iter().any(|a| a.ok && !a.reads);
        anyhow::ensure!(self.about.is_some() || !acted && !["done", "hecho", "listo"].iter().any(|w| first.starts_with(w)), "nothing was said: about is missing, give asked_for, not_done or done_report");
        if let Some(About::DoneReport) = self.about { finished(&cx)?; kept(&cx).await? }
        anyhow::ensure!(!self.text.trim().is_empty(), "nothing was said: text is empty");
        anyhow::ensure!(!listing(&self.text), "nothing was said: that is a list of the screen for you; tell the user in a sentence, or call done if there is no question");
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
        kept(&cx).await?;
        Ok("done".into())
    }
}
register!(Finish);

#[cfg(test)]
mod tests {
    use crate::testing::*;
    use serde_json::json;

    struct Open;
    impl dome_core::Screen for Open {
        fn find<'a>(&'a self, _: &'a str) -> futures::future::BoxFuture<'a, dome_core::Result<dome_core::Window>> { Box::pin(async { anyhow::bail!("none") }) }
        fn windows(&self) -> futures::future::BoxFuture<'_, dome_core::Result<Vec<dome_core::Window>>> { Box::pin(async { Ok([("0xa", "*notes.txt - Mousepad"), ("0xb", "● other.js - Code")].map(|(id, t)| dome_core::Window { id: id.into(), title: t.into(), ..Default::default() }).to_vec()) }) }
        fn look<'a>(&'a self, _: Option<&'a str>) -> futures::future::BoxFuture<'a, dome_core::Result<dome_core::View>> { Box::pin(async { anyhow::bail!("none") }) }
    }

    #[tokio::test]
    async fn done_is_refused_once_while_her_file_is_unsaved() {
        let c = cx("unsaved");
        let mut s = std::sync::Arc::try_unwrap(c.s).ok().unwrap();
        s.screen = Some(std::sync::Arc::new(Open));
        let cx = dome_core::Ctx { s: std::sync::Arc::new(s), ..c };
        let act = |tool: &str, win: &str, ok, out: &str| cx.log.lock().unwrap().acts.push(dome_core::Act { tool: tool.into(), args: json!({"window": win}), out: out.into(), ok, verified: false, denied: false, reads: tool == "done", at: 0, ms: 0 });
        act("mouse", "0xc", true, "sent. The window changed.");
        assert!(run(&cx, "done", json!({})).await.is_ok(), "windows she did not touch are the user's");
        act("mouse", "0xa", true, "sent. The window changed.");
        let e = run(&cx, "done", json!({})).await.err().unwrap().to_string();
        assert!(e.contains("notes.txt") && e.contains(super::UNSAVED), "{e}");
        act("done", "", false, &e);
        assert!(run(&cx, "done", json!({})).await.is_ok(), "she may mean it");
        assert!(run(&cx, "say", json!({"text": "It costs 4."})).await.is_err(), "after a change she tells what it is about");
        assert!(run(&cx, "say", json!({"text": "It costs 4.", "about": "asked_for"})).await.is_ok());
    }

    #[tokio::test]
    async fn done_needs_a_step_that_worked() {
        let cx = cx("finish");
        let act = |ok| cx.log.lock().unwrap().acts.push(dome_core::Act { tool: "mouse".into(), args: json!({}), out: String::new(), ok, verified: false, denied: false, reads: false, at: 0, ms: 0 });
        assert!(run(&cx, "done", json!({})).await.is_err());
        let report = json!({"text": "I did it.", "about": "done_report"});
        assert!(run(&cx, "say", report.clone()).await.is_err(), "a report needs the same proof");
        assert!(run(&cx, "say", json!({"text": "391"})).await.is_ok());
        assert!(run(&cx, "say", json!({"text": "\"win w1 Idle \"sum.py\" 2540x1391 frame 12\n1 area"})).await.is_err(), "the screen is not an answer");
        act(true);
        assert!(run(&cx, "done", json!({})).await.is_ok() && run(&cx, "say", report).await.is_ok());
        cx.log.lock().unwrap().doubt = Some("files: move: 1 done, failed 1".into());
        assert!(run(&cx, "done", json!({})).await.err().unwrap().to_string().contains("failed 1"), "a part that failed is told once");
        assert!(run(&cx, "done", json!({})).await.is_ok());
        assert!(run(&cx, "say", json!({"text": "Done, but one could not be moved"})).await.is_err(), "never swallowed");
        cx.log.lock().unwrap().acts.last_mut().unwrap().out = format!("sent. {}", crate::observe::SAME);
        assert!(run(&cx, "done", json!({})).await.is_err(), "it changed nothing");
        act(false);
        assert!(run(&cx, "done", json!({})).await.is_err());
        let check = |verified| cx.log.lock().unwrap().acts.push(dome_core::Act { tool: "verify".into(), args: json!({}), out: String::new(), ok: true, verified, denied: false, reads: true, at: 0, ms: 0 });
        check(false);
        assert!(run(&cx, "done", json!({})).await.is_err(), "a look that shows nothing");
        check(true);
        assert!(run(&cx, "done", json!({})).await.is_ok(), "a check after the failed step showed it");
        act(false);
        assert!(run(&cx, "done", json!({})).await.is_err(), "the check is older than the step");
        cx.log.lock().unwrap().acts.push(dome_core::Act { tool: "done".into(), args: json!({}), out: super::FAILED.into(), ok: false, verified: false, denied: false, reads: true, at: 0, ms: 0 });
        assert!(run(&cx, "done", json!({})).await.is_ok(), "told once, she may mean it");
        act(false);
        assert!(run(&cx, "done", json!({})).await.is_err(), "a new failure is told again");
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
