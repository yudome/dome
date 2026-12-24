use crate::{Config, key};
use dome_core::Result;
use serde_json::Value;
use std::time::Duration;

const CATALOG: &str = "https://models.dev/api.json";

pub fn can_off(m: &Value) -> bool {
    let off = |o: &Value| o["type"] == "toggle" || o["values"].as_array().is_some_and(|v| v.iter().any(|x| x == "none"));
    m["tool_call"] == true && (m["reasoning"] == false || m["reasoning_options"].as_array().is_some_and(|a| a.iter().any(off)))
}

fn catalog_entry<'a>(cfg: &Config, catalog: &'a Value) -> Option<&'a Value> {
    let all = catalog.as_object()?;
    let trim = |s: &str| s.trim_end_matches('/').to_string();
    let by_url = cfg.endpoint.as_deref().and_then(|e| all.values().find(|p| p["api"].as_str().is_some_and(|a| trim(a) == trim(e))));
    let by_key = || cfg.key_env.as_deref().and_then(|k| all.values().find(|p| p["env"].as_array().is_some_and(|v| v.iter().any(|x| x == k))));
    let by_name = || cfg.name.split_once("::").and_then(|(p, _)| all.get(&p.replace('_', "-")));
    by_url.or_else(by_key).or_else(by_name)
}

pub fn group(ids: &[String], models: &Value) -> String {
    let (yes, no): (Vec<&String>, Vec<&String>) = ids.iter().partition(|id| can_off(&models[id.as_str()]));
    let block = |title: &str, v: Vec<&String>| format!("{title}\n{}", v.iter().map(|id| format!("  {id}\n")).collect::<String>());
    block("thinking can be off:", yes) + &block("always thinks:", no)
}

pub async fn list(cfg: &Config) -> Result<String> {
    let http = reqwest::Client::builder().timeout(Duration::from_secs(20)).build()?;
    let catalog: Value = serde_json::from_str(&http.get(CATALOG).send().await?.error_for_status()?.text().await?)?;
    let (kind, _) = cfg.split()?;
    if kind == crate::Provider::ChatGpt { return Ok(group(&crate::chatgpt::models(&http).await?, &catalog["openai"]["models"])) }
    let profile = kind.profile();
    let entry = catalog_entry(cfg, &catalog).ok_or_else(|| anyhow::anyhow!("provider not on models.dev: set endpoint in [model]"))?;
    let base = cfg.endpoint.as_deref().ok_or_else(|| anyhow::anyhow!("set endpoint in [model]"))?;
    let (name, env) = (cfg.key.clone().unwrap_or_else(|| profile.name.into()), cfg.key_env.clone().unwrap_or_else(|| key::env_name(profile.name).into()));
    let secret = tokio::task::spawn_blocking(move || key::find(&name, &env)).await?.ok_or_else(|| anyhow::anyhow!("there is no key for {}", profile.name))?;
    let mine: Value = serde_json::from_str(&http.get(format!("{}/models", base.trim_end_matches('/'))).bearer_auth(secret).send().await?.error_for_status()?.text().await?)?;
    let mut ids: Vec<String> = mine["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(String::from)).collect();
    ids.sort();
    Ok(group(&ids, &entry["models"]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn groups_by_whether_thinking_can_be_off() {
        let models = json!({
            "plain": {"tool_call": true, "reasoning": false},
            "toggle": {"tool_call": true, "reasoning": true, "reasoning_options": [{"type": "toggle"}]},
            "none": {"tool_call": true, "reasoning": true, "reasoning_options": [{"type": "effort", "values": ["none", "high"]}]},
            "always": {"tool_call": true, "reasoning": true, "reasoning_options": [{"type": "effort", "values": ["low", "high"]}]},
            "mute": {"tool_call": false, "reasoning": false},
        });
        let ids: Vec<String> = ["always", "mute", "none", "plain", "toggle", "unknown"].map(String::from).into();
        assert_eq!(group(&ids, &models), "thinking can be off:\n  none\n  plain\n  toggle\nalways thinks:\n  always\n  mute\n  unknown\n");
    }
}
