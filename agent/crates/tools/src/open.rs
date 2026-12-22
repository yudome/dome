use crate::{daemon::{Done, perform}, files::full};
use dome_core::{agent::DENIED, Ctx, DynTool, Result, Run, Spec, Tier};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
use yudae_client::{Client, Reply};

#[derive(Clone, Deserialize)]
struct Args { target: Option<String>, app: Option<String>, action: Option<String>, #[serde(default)] exact: bool }

pub struct Open(Arc<Client>);

impl Open { pub fn new(sock: PathBuf) -> Self { Open(Arc::new(Client::new(sock))) } }

impl DynTool for Open {
    fn spec(&self) -> Spec {
        Spec {
            name: "open".into(),
            desc: "Open a path, address (https, mailto) or app. app picks what opens the target, by name; without a target it starts the app.".into(),
            schema: json!({"type":"object","properties":{"target":{"type":"string"},"app":{"type":"string"},"action":{"type":"string","description":"One of the app's own menu actions"}}}),
        }
    }

    fn prepare(&self, args: Value, cx: &Ctx) -> Result<(Tier, String, Run)> {
        let a: Args = serde_json::from_value(args).map_err(|e| anyhow::anyhow!("bad args: {e}"))?;
        let mut m = serde_json::Map::new();
        if let Some(t) = &a.target { m.insert("target".into(), if cx.cwd.join(t).exists() { full(cx, t) } else { t.clone() }.into()); }
        if let Some(v) = &a.app { m.insert("app".into(), v.clone().into()); }
        if let Some(v) = &a.action { m.insert("action".into(), v.clone().into()); }
        if a.exact { m.insert("exact".into(), true.into()); }
        anyhow::ensure!(m.contains_key("target") || m.contains_key("app"), "give a target or an app");
        let (say, client, cx) = (format!("open {}", a.target.or(a.app).unwrap_or_default()), self.0.clone(), cx.clone());
        Ok((Tier::Auto, say, Box::pin(async move {
            Ok(match perform(&client, &cx, "apps.launch", Value::Object(m), None).await? {
                Done::Denied => DENIED.into(),
                Done::Reply(Reply::Value(v)) => dome_core::Out { verified: v["state"] == "window", ..said(&v).into() },
                Done::Reply(Reply::Acknowledged) => anyhow::bail!("apps.launch gave no result"),
            })
        })))
    }
}

fn said(v: &Value) -> String {
    let name = v["name"].as_str().unwrap_or("the app");
    match v["state"].as_str() {
        Some("window") => format!("{name} opened window {} \"{}\"", crate::ids::short(v["window"].as_str().unwrap_or("")), v["title"].as_str().unwrap_or("")),
        Some("handed_over") => format!("{name} took it without a new window; it may have used an open one"),
        _ => format!("{name} started, but no window has appeared yet"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_window_counts_as_opened() {
        assert_eq!(said(&json!({"name":"Files","state":"window","window":"0x1","title":"Home"})), format!("Files opened window {} \"Home\"", crate::ids::short("0x1")));
        assert!(said(&json!({"name":"Files","state":"handed_over"})).contains("without a new window"));
        assert!(said(&json!({"name":"Files","state":"waiting"})).contains("no window"));
    }
}
