use crate::{Config, Provider, models::CATALOG};
use dome_core::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{path::Path, time::Duration};

const FRESH: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item { pub id: String, pub name: String, pub kind: Provider, pub api: Option<String>, pub context: Option<u32>, pub price: Option<[f64; 2]>, pub low: bool }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Vendor { pub id: String, pub name: String, pub env: Vec<String>, pub items: Vec<Item> }

fn compatible(npm: &str) -> Option<&'static str> {
    Some(match npm {
        "@ai-sdk/groq" => "https://api.groq.com/openai/v1",
        "@ai-sdk/xai" => "https://api.x.ai/v1",
        "@ai-sdk/mistral" => "https://api.mistral.ai/v1",
        "@ai-sdk/cerebras" => "https://api.cerebras.ai/v1",
        "@ai-sdk/togetherai" => "https://api.together.xyz/v1",
        "@ai-sdk/deepinfra" => "https://api.deepinfra.com/v1/openai",
        "@ai-sdk/perplexity" => "https://api.perplexity.ai",
        "@ai-sdk/cohere" => "https://api.cohere.ai/compatibility/v1",
        "@ai-sdk/gateway" => "https://ai-gateway.vercel.sh/v1",
        "venice-ai-sdk-provider" => "https://api.venice.ai/api/v1",
        _ => return None,
    })
}

fn speaks(npm: &str, api: Option<&str>, shape: &str) -> Option<(Provider, Option<String>)> {
    if let Some(url) = compatible(npm) { return Some((Provider::Compatible, Some(url.into()))) }
    if api.is_some_and(|a| a.contains("${") || !a.starts_with("https://")) { return None }
    let kind = match npm {
        "@ai-sdk/openai" if shape == "completions" => if api.is_some() { Provider::Compatible } else { Provider::OpenAI },
        "@ai-sdk/openai" => Provider::Responses,
        "@ai-sdk/anthropic" => Provider::Anthropic,
        "@ai-sdk/google" => Provider::Gemini,
        "@openrouter/ai-sdk-provider" => Provider::OpenRouter,
        "@ai-sdk/openai-compatible" if api.is_some() => Provider::Compatible,
        _ => return None,
    };
    Some((kind, api.map(String::from)))
}

fn item(p: &Value, m: &Value) -> Option<(String, Item)> {
    let has = |v: &Value, what: &str| v.as_array().is_some_and(|a| a.iter().any(|x| x == what));
    if m["tool_call"] != true || m["status"] == "deprecated" || !has(&m["modalities"]["output"], "text") { return None }
    let own = &m["provider"];
    let (kind, api) = speaks(own["npm"].as_str().or(p["npm"].as_str())?, own["api"].as_str().or(p["api"].as_str()), own["shape"].as_str().unwrap_or(""))?;
    let id = m["id"].as_str()?.to_string();
    let price = m["cost"]["input"].as_f64().zip(m["cost"]["output"].as_f64()).map(|(i, o)| [i, o]);
    let low = m["reasoning_options"].as_array().is_some_and(|a| a.iter().any(|o| o["type"] == "effort" && has(&o["values"], "low")));
    let context = m["limit"]["context"].as_u64().filter(|n| *n > 0).map(|n| n.min(u32::MAX as u64) as u32);
    Some((m["release_date"].as_str().unwrap_or("").into(), Item { name: m["name"].as_str().unwrap_or(&id).into(), id, kind, api, context, price, low }))
}

pub fn read(all: &Value) -> Vec<Vendor> {
    let mut out: Vec<Vendor> = all.as_object().into_iter().flatten().filter_map(|(id, p)| {
        let mut items: Vec<_> = p["models"].as_object()?.values().filter_map(|m| item(p, m)).collect();
        items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        let mut env: Vec<String> = p["env"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(String::from)).collect();
        env.sort_by_key(|e| !e.contains("KEY") && !e.contains("TOKEN"));
        (!items.is_empty()).then(|| Vendor { id: id.clone(), name: p["name"].as_str().unwrap_or(id).into(), env, items: items.into_iter().map(|i| i.1).collect() })
    }).collect();
    out.sort_by_key(|v| v.name.to_lowercase());
    out
}

pub fn cached(file: &Path) -> Vec<Vendor> { std::fs::read(file).ok().and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or_default() }

pub async fn fresh(web: &reqwest::Client, file: &Path) -> Result<Option<Vec<Vendor>>> {
    let new = std::fs::metadata(file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t < FRESH);
    if new && !cached(file).is_empty() { return Ok(None) }
    let all = read(&serde_json::from_slice(&web.get(CATALOG).send().await?.error_for_status()?.bytes().await?)?);
    anyhow::ensure!(!all.is_empty(), "the list of models is empty");
    crate::key::write(file, &serde_json::to_vec(&all)?)?;
    Ok(Some(all))
}

pub const FREE: &str = "opencode";

impl Item { pub fn free(&self) -> bool { self.price == Some([0.0, 0.0]) || self.id.ends_with("-free") } }

impl Vendor {
    pub fn runs(&self, c: &Config) -> bool {
        let same = |a: &str, b: &str| a.trim_end_matches('/') == b.trim_end_matches('/');
        match (&c.endpoint, c.split()) {
            (Some(e), _) => self.items.iter().any(|i| i.api.as_deref().is_some_and(|a| same(a, e))),
            (None, Ok((p, _))) => match p { Provider::OpenAI | Provider::Responses => self.id == "openai", Provider::Anthropic => self.id == "anthropic", Provider::Gemini => self.id == "google", Provider::OpenRouter => self.id == "openrouter", _ => false },
            _ => false,
        }
    }

    pub fn config(&self, i: &Item, base: Option<&Config>) -> Config {
        let own = || Config { key: Some(self.id.clone()), key_env: self.env.first().cloned(), ..Default::default() };
        let from = base.map_or_else(own, |b| Config { key: b.key.clone().or(b.split().ok().map(|(p, _)| p.profile().name.into())), key_env: b.key_env.clone().or(self.env.first().cloned()), headers: b.headers.clone(), ..Default::default() });
        if self.id == FREE && i.free() { return Config { provider: Some(Provider::OpenCode), name: i.id.clone(), context: i.context, price: i.price, ..Default::default() } }
        Config { provider: Some(i.kind), name: i.id.clone(), endpoint: i.api.clone(), context: i.context, price: i.price, reasoning: i.low.then(|| "low".into()), ..from }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_what_can_be_talked_to_is_offered() {
        let m = |id: &str, more: Value| { let mut v = json!({"id": id, "name": id.to_uppercase(), "tool_call": true, "modalities": {"output": ["text"]}, "release_date": "2026-01-01"}); v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); (id.to_string(), v) };
        let all = read(&json!({
            "go": {"name": "Go", "npm": "@ai-sdk/openai-compatible", "api": "https://go.example/v1", "env": ["GO_NAME", "GO_API_KEY"], "models": Value::Object([
                m("old", json!({"release_date": "2025-01-01", "status": "deprecated"})), m("mute", json!({"tool_call": false})), m("draws", json!({"modalities": {"output": ["image"]}})),
                m("a", json!({"release_date": "2025-02-01", "cost": {"input": 1, "output": 2}, "limit": {"context": 9000}})),
                m("b", json!({"reasoning_options": [{"type": "effort", "values": ["low", "high"]}], "provider": {"npm": "@ai-sdk/anthropic", "api": "https://go.example/anthropic/v1"}})),
            ].into_iter().collect())},
            "cloud": {"name": "Cloud", "npm": "@ai-sdk/openai-compatible", "api": "https://${ACCOUNT}.example/v1", "models": Value::Object([m("a", json!({}))].into_iter().collect())},
            "groq": {"name": "Groq", "npm": "@ai-sdk/groq", "models": Value::Object([m("q", json!({}))].into_iter().collect())},
            "openai": {"name": "OpenAI", "npm": "@ai-sdk/openai", "models": Value::Object([m("g", json!({})), m("h", json!({"provider": {"shape": "completions"}}))].into_iter().collect())},
        }));
        assert_eq!(all.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["go", "groq", "openai"]);
        let go = &all[0];
        assert_eq!((go.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), go.env[0].as_str()), (vec!["b", "a"], "GO_API_KEY"));
        let c = go.config(&go.items[0], None);
        assert_eq!((c.provider, c.endpoint.as_deref(), c.key.as_deref(), c.reasoning.as_deref()), (Some(Provider::Anthropic), Some("https://go.example/anthropic/v1"), Some("go"), Some("low")));
        assert_eq!((go.items[1].kind, go.items[1].context, go.items[1].price), (Provider::Compatible, Some(9000), Some([1.0, 2.0])));
        assert_eq!((all[1].items[0].kind, all[1].items[0].api.as_deref()), (Provider::Compatible, Some("https://api.groq.com/openai/v1")));
        assert_eq!(all[2].items.iter().map(|i| i.kind).collect::<Vec<_>>(), [Provider::Responses, Provider::OpenAI]);
        let mine = Config { name: "a".into(), endpoint: Some("https://go.example/v1/".into()), key: Some("work".into()), ..Default::default() };
        assert!(go.runs(&mine) && !all[2].runs(&mine));
        assert_eq!(go.config(&go.items[1], Some(&mine)).key.as_deref(), Some("work"));
    }
}
