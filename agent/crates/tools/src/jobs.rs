use dome_agent::DENIED;
use dome_core::{Ctx, Front, Out, Result, Tool, register, serde_json::{Value, json}};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Do { Add, List, Remove }

#[derive(Deserialize, JsonSchema)]
pub struct Jobs {
    #[serde(rename = "do")] what: Do,
    #[schemars(description = "Add: the whole request, as the user would say it, without the time.")] text: Option<String>,
    #[schemars(description = "Clock time, 24 hours, like 09:00.")] at: Option<String>,
    #[schemars(description = "With at, like mon,wed. None: every day.")] days: Option<String>,
    #[schemars(description = "With at: only once, on this day, like 2027-01-31.")] date: Option<String>,
    #[schemars(description = "Instead of at: again every so many minutes, from 5.")] every: Option<u32>,
    #[schemars(description = "Instead of at: once, in so many minutes.")] r#in: Option<u32>,
    #[schemars(description = "Remove: its number from list.")] id: Option<u64>,
}

pub fn waiting(state: &std::path::Path, job: u64) -> std::path::PathBuf { state.join("waiting").join(format!("{job}.json")) }

fn worded(e: impl std::fmt::Display) -> anyhow::Error {
    let e = e.to_string();
    let known = [("OneTime", "give one of at, every or in"), ("NoTime", "days and date need at"), ("BadTime", "at is a 24 hour time like 09:00"), ("BadDay", "days are like mon,wed"), ("BadDate", "date is a real day like 2027-01-31"),
        ("Past", "that time is already over"), ("BadEvery", "every is 5 minutes up to a year"), ("BadIn", "in is 1 minute up to a year"), ("TooManyJobs", "50 jobs are planned already, remove one first"), ("NoSuchJob", "there is no job with that number, use list")];
    match known.iter().find(|k| e.ends_with(k.0)) { Some(k) => anyhow::anyhow!("{}", k.1), None => anyhow::anyhow!(e) }
}

impl Tool for Jobs {
    const NAME: &'static str = "jobs";
    const DESC: &'static str = "Plan a request for later, once or again and again; list or remove planned ones. It then runs alone, and what needs a yes waits for the user.";
    fn reads(&self) -> bool { matches!(self.what, Do::List) }
    fn say(&self) -> String { if self.reads() { "Looking at the planned jobs".into() } else { "Planning".into() } }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let desk = yudae_client::Client::new(crate::daemon::socket());
        match self.what {
            Do::List => {
                let v = desk.internal("lupa", "shelf", &json!({"tab": "jobs"})).await.map_err(worded)?;
                let rows: Vec<String> = v["rows"].as_array().into_iter().flatten().map(|r| {
                    let wait = if r["id"].as_u64().is_some_and(|id| waiting(&cx.s.state_dir, id).exists()) { ", its last run waits for a yes" } else { "" };
                    format!("{} {:?}, {}{wait}", r["id"], r["title"].as_str().unwrap_or(""), r["note"].as_str().unwrap_or(""))
                }).collect();
                Ok(if rows.is_empty() { "nothing is planned".into() } else { rows.join("\n").into() })
            }
            _ if cx.from == Front::Job => anyhow::bail!("a planned job cannot change what is planned"),
            Do::Remove => {
                let id = self.id.ok_or_else(|| anyhow::anyhow!("give the id"))?;
                desk.internal("lupa", "jobDrop", &json!({"id": id})).await.map_err(worded)?;
                let _ = std::fs::remove_file(waiting(&cx.s.state_dir, id));
                Ok(Out::from(format!("removed {id}")))
            }
            Do::Add => {
                anyhow::ensure!(!cx.private, "this request stays private, so it cannot be kept for later");
                let mut args = json!({"text": self.text, "at": self.at, "days": self.days, "date": self.date, "every": self.every, "in": self.r#in});
                args.as_object_mut().unwrap().retain(|_, v| !v.is_null());
                let mut dry = args.clone();
                dry["dry"] = Value::Bool(true);
                let plan = desk.internal("lupa", "jobAdd", &dry).await.map_err(worded)?;
                let when = plan["note"].as_str().unwrap_or("");
                if !cx.confirm(&format!("Plan this for {when}: {:?}?", plan["title"].as_str().unwrap_or(""))).await { return Ok(DENIED.into()) }
                let made = desk.internal("lupa", "jobAdd", &args).await.map_err(worded)?;
                Ok(Out::from(format!("planned as {}, {}", made["id"], made["note"].as_str().unwrap_or(""))))
            }
        }
    }
}
register!(Jobs);

#[cfg(test)]
mod tests {
    #[test]
    fn a_refused_time_says_what_to_give() {
        assert_eq!(super::worded("yudaemond refused: BadTime").to_string(), "at is a 24 hour time like 09:00");
        assert_eq!(super::worded("yudaemond refused: Busy").to_string(), "yudaemond refused: Busy");
    }
}
