use dome_core::{Ctx, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
pub struct Say { text: String }

impl Tool for Say {
    const NAME: &'static str = dome_core::agent::SAY;
    const DESC: &'static str = "Tell the user an answer, a question or what was not done. Ends it.";
    fn reads(&self) -> bool { true }
    async fn run(self, _: Ctx) -> Result<Out> {
        anyhow::ensure!(!self.text.trim().is_empty(), "nothing was said: text is empty");
        Ok("said".into())
    }
}
register!(Say);

#[derive(Deserialize, JsonSchema)]
pub struct Finish {}

impl Tool for Finish {
    const NAME: &'static str = dome_core::agent::FINISH;
    const DESC: &'static str = "All is done. Ends the request.";
    fn reads(&self) -> bool { true }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let last = cx.log.lock().unwrap().acts.iter().rev().find(|a| !a.reads).map(|a| a.ok);
        anyhow::ensure!(last == Some(true), "{}", if last.is_none() { "nothing was done yet; use say to answer" } else { "the last step did not work; do it another way or say what was not done" });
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
        act(true);
        assert!(run(&cx, "done", json!({})).await.is_ok());
        act(false);
        assert!(run(&cx, "done", json!({})).await.is_err());
    }
}
