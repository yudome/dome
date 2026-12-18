use std::env;

use lupa_mind::Action;
use serde_json::{Value, json};

use super::grounding::{self, CachedResponse, LlamaServer};
use super::llm::complete_with_retry;
use super::{Skip, SuiteOutput, SuiteResult};
use crate::dataset::grounding_cache;
use crate::dataset::omni_tier::{self, OmniItem};
use crate::dataset::root;

const OMNI_PROMPT_VERSION: &str = "lupa-omni-triage-v1";
const OMNI_MAX_TOKENS: u32 = 64;
pub(crate) const OMNI_TRIAGE_GRAMMAR: &str =
    "root ::= \"ACT: \" line | \"SAY: \" line | \"PASS\"\nline ::= [^\\n]+\n";

fn omni_ask_prompt(request: &str, context: Option<&str>) -> String {
    let mut prompt = format!(
        "User request: {}\n\nReply with exactly one of:\nACT: <action>\nSAY: <text>\nPASS\nUse ACT only for one action in this grammar: click #N, type #N \"...\", key chord, scroll #N direction amount, wait text \"...\", delegate \"...\", say \"...\", point \"target\", tool ID on|off, done. Use SAY for a short spoken reply to a question. Use PASS if the request should go to the slower planner.",
        request.trim()
    );
    if let Some(context) = context
        && !context.trim().is_empty()
    {
        prompt.push_str("\n\n");
        prompt.push_str(context);
    }
    prompt
}

fn triage_label(text: &str) -> &'static str {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix("ACT:")
        && Action::parse(rest.trim()).is_ok()
    {
        return "ACT";
    }
    if let Some(rest) = trimmed.strip_prefix("SAY:")
        && !rest.trim().is_empty()
    {
        return "SAY";
    }
    "PASS"
}

fn messages_for(item: &OmniItem) -> Vec<Value> {
    vec![
        json!({"role": "system", "content": lupa_omni::SYSTEM_PROMPT}),
        json!({
            "role": "user",
            "content": omni_ask_prompt(
                &item.timeline,
                (!item.context.is_empty()).then_some(item.context.as_str())
            )
        }),
    ]
}

pub fn run() -> SuiteResult {
    if !super::models_enabled() {
        return Err(super::model_skip());
    }
    let all_items = omni_tier::ensure()
        .map_err(|e| Skip::new(format!("omni tier dataset: {e}")))?;
    let split = env::var("LUPA_EVAL_OMNI_SPLIT").unwrap_or_else(|_| "test".to_string());
    let split = split.trim().to_ascii_lowercase();
    let items: Vec<OmniItem> = match split.as_str() {
        "test" => all_items.into_iter().filter(|item| item.split == "test").collect(),
        "dev" => all_items.into_iter().filter(|item| item.split == "dev").collect(),
        "all" => all_items,
        other => return Err(Skip::new(format!("unknown LUPA_EVAL_OMNI_SPLIT: {other}"))),
    };
    if items.is_empty() {
        return Err(Skip::new("no omni tier items selected"));
    }
    let spec = grounding::model_spec(grounding::ModelKind::Gemma);
    let model_hash = grounding_cache::model_hash(&[
        ("model", &spec.model_path),
        ("mmproj", &spec.mmproj_path),
    ])
    .map_err(Skip::new)?;
    let cache_root = root().join("omni-cache");
    let prepared: Vec<Vec<Value>> = items.iter().map(messages_for).collect();
    let sampling = grounding::decode_config(OMNI_MAX_TOKENS);
    let cache_paths: Vec<_> = items
        .iter()
        .zip(&prepared)
        .map(|(item, messages)| {
            let prompt = serde_json::to_string(messages)
                .map_err(|e| Skip::new(format!("omni {} prompt: {e}", item.id)))?;
            let key = format!("omni:{}", item.id);
            Ok(grounding_cache::path_for(
                &cache_root,
                &model_hash,
                &key,
                &prompt,
                OMNI_TRIAGE_GRAMMAR,
                &sampling,
            ))
        })
        .collect::<Result<Vec<_>, Skip>>()?;
    let mut records: Vec<Option<CachedResponse>> = cache_paths
        .iter()
        .map(|path| {
            grounding_cache::read(path)
                .and_then(|text| serde_json::from_str::<CachedResponse>(&text).ok())
        })
        .collect();
    if records.iter().any(Option::is_none) {
        let server = LlamaServer::start(&spec).map_err(Skip::new)?;
        for (index, item) in items.iter().enumerate() {
            if records[index].is_some() {
                continue;
            }
            let (raw, prompt_n) = complete_with_retry(
                &server,
                prepared[index].clone(),
                Some(OMNI_TRIAGE_GRAMMAR),
                OMNI_MAX_TOKENS,
            )
            .map_err(|error| Skip::new(format!("omni {}: {error}", item.id)))?;
            let record = CachedResponse {
                raw,
                prompt_n,
                text_tokens: None,
                image_tokens: None,
                image_max_tokens: None,
            };
            let encoded =
                serde_json::to_string(&record).map_err(|e| Skip::new(e.to_string()))?;
            grounding_cache::write(&cache_paths[index], &encoded).map_err(Skip::new)?;
            records[index] = Some(record);
        }
    }
    let model_name = spec
        .model_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown");
    let mut overall = grounding::Accuracy::default();
    let mut parse_fail = 0usize;
    let mut misses = Vec::new();
    for (item, record) in items.iter().zip(&records) {
        let raw = record.as_ref().map(|record| record.raw.trim()).unwrap_or("");
        let label = triage_label(raw);
        if raw.is_empty() {
            parse_fail += 1;
        }
        let ok = label == item.expected;
        if !ok && misses.len() < 5 {
            misses.push(format!("{} -> {label} ({raw})", item.id));
        }
        overall.add(ok);
    }
    let mut out = SuiteOutput::new(items.len());
    out.push(
        "omni.gemma.accuracy",
        overall.ratio(),
        overall.total,
        Some(format!(
            "model={model_name} backend=llama-server split={split} correct={} total={} parse_fail={parse_fail} prompt={OMNI_PROMPT_VERSION} misses={misses:?}",
            overall.correct, overall.total
        )),
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triage_grammar_is_valid_and_prompt_matches_runtime_shape() {
        lupa_mind::validate_grammar(OMNI_TRIAGE_GRAMMAR).expect("triage grammar");
        let prompt = omni_ask_prompt("Click Save.", Some("Session timeline:\n- screen: dialog"));
        assert!(prompt.starts_with("User request: Click Save."));
        assert!(prompt.contains("ACT: <action>"));
        assert!(prompt.contains("SAY: <text>"));
        assert!(prompt.contains("PASS"));
        assert!(prompt.ends_with("Session timeline:\n- screen: dialog"));
        let plain = omni_ask_prompt("Click Save.", None);
        assert!(!plain.contains("Session timeline"));
    }

    #[test]
    fn triage_labels_match_runtime_decisions() {
        assert_eq!(triage_label("ACT: click #1"), "ACT");
        assert_eq!(triage_label("ACT: not an action"), "PASS");
        assert_eq!(triage_label("SAY: hello"), "SAY");
        assert_eq!(triage_label("SAY:   "), "PASS");
        assert_eq!(triage_label("PASS"), "PASS");
        assert_eq!(triage_label("anything else"), "PASS");
    }

    #[test]
    fn messages_use_runtime_system_prompt_and_user_prompt() {
        let items = omni_tier::generate();
        let item = items.first().unwrap();
        let messages = messages_for(item);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["content"], lupa_omni::SYSTEM_PROMPT);
        let user = messages[1]["content"].as_str().unwrap();
        assert!(user.contains(&item.timeline));
        if !item.context.is_empty() {
            assert!(user.contains(&item.context));
        }
    }
}
