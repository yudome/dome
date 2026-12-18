use std::env;
use std::fs;
use std::thread::sleep;
use std::time::Duration;

use lupa_mind::{
    Action, Backend, Client, ElementMark, OpencodeBackend, Request, Role, Scene, Token,
    build_request, ensure_free_model,
};
use serde::Serialize;
use serde_json::{Value, json};

use super::grounding::{self, CachedResponse, LlamaServer};
use super::{Skip, SuiteOutput, SuiteResult};
use crate::dataset::grounding_cache;
use crate::dataset::llm_gemma::{self, LlmItem};
use crate::dataset::root;

#[derive(Clone, Serialize)]
struct TaskElement {
    id: u32,
    text: String,
}

#[derive(Clone, Serialize)]
struct Task {
    request: String,
    screen_text: String,
    elements: Vec<TaskElement>,
    expected: String,
}

fn element(id: u32, text: &str) -> TaskElement {
    TaskElement { id, text: text.to_string() }
}

fn tasks() -> Vec<Task> {
    vec![
        Task {
            request: "Click the Save button.".to_string(),
            screen_text: "Save changes before closing?".to_string(),
            elements: vec![element(1, "Save"), element(2, "Cancel")],
            expected: "click #1".to_string(),
        },
        Task {
            request: "Type \"hello\" into the Name field.".to_string(),
            screen_text: "New contact form".to_string(),
            elements: vec![element(1, "Name"), element(2, "Cancel")],
            expected: "type #1 \"hello\"".to_string(),
        },
        Task {
            request: "Press ctrl and s at the same time.".to_string(),
            screen_text: "Text editor with an unsaved document".to_string(),
            elements: vec![element(1, "Editor")],
            expected: "key ctrl+s".to_string(),
        },
        Task {
            request: "Scroll down 3 steps in the message list.".to_string(),
            screen_text: "Inbox with many messages".to_string(),
            elements: vec![element(1, "Message list")],
            expected: "scroll #1 down 3".to_string(),
        },
        Task {
            request: "Wait until the text \"Saved\" appears.".to_string(),
            screen_text: "Saving...".to_string(),
            elements: vec![],
            expected: "wait text \"Saved\"".to_string(),
        },
        Task {
            request: "Delegate \"fix the failing tests\" to the coding agent.".to_string(),
            screen_text: "Terminal with a failing test run".to_string(),
            elements: vec![element(1, "Terminal")],
            expected: "delegate \"fix the failing tests\"".to_string(),
        },
        Task {
            request: "Say \"Done, saved the file\".".to_string(),
            screen_text: "Save complete".to_string(),
            elements: vec![],
            expected: "say \"Done, saved the file\"".to_string(),
        },
        Task {
            request: "You have completed the task.".to_string(),
            screen_text: "Document saved".to_string(),
            elements: vec![],
            expected: "done".to_string(),
        },
        Task {
            request: "Click Help.".to_string(),
            screen_text: "Menu bar".to_string(),
            elements: vec![element(1, "Edit"), element(2, "View"), element(3, "Help")],
            expected: "click #3".to_string(),
        },
        Task {
            request: "Click the Email field.".to_string(),
            screen_text: "Sign in form".to_string(),
            elements: vec![element(1, "Email"), element(2, "Password"), element(3, "Sign in")],
            expected: "click #1".to_string(),
        },
        Task {
            request: "Type \"alice@example.com\" into the Email field.".to_string(),
            screen_text: "Sign in form".to_string(),
            elements: vec![element(1, "Name"), element(2, "Email"), element(3, "Submit")],
            expected: "type #2 \"alice@example.com\"".to_string(),
        },
        Task {
            request: "Open the File menu.".to_string(),
            screen_text: "Menu bar".to_string(),
            elements: vec![element(1, "File"), element(2, "Edit"), element(3, "View")],
            expected: "click #1".to_string(),
        },
        Task {
            request: "Press Escape.".to_string(),
            screen_text: "A dialog with a Save button".to_string(),
            elements: vec![element(1, "Save"), element(2, "Cancel")],
            expected: "key escape".to_string(),
        },
        Task {
            request: "Press ctrl+shift+enter.".to_string(),
            screen_text: "Text editor".to_string(),
            elements: vec![element(1, "Editor")],
            expected: "key ctrl+shift+enter".to_string(),
        },
        Task {
            request: "Say \"Searching now\".".to_string(),
            screen_text: "Search page".to_string(),
            elements: vec![],
            expected: "say \"Searching now\"".to_string(),
        },
        Task {
            request: "Scroll up 2 steps in the sidebar.".to_string(),
            screen_text: "File manager".to_string(),
            elements: vec![element(1, "Sidebar")],
            expected: "scroll #1 up 2".to_string(),
        },
        Task {
            request: "Wait for the text \"Loading complete\".".to_string(),
            screen_text: "Loading...".to_string(),
            elements: vec![],
            expected: "wait text \"Loading complete\"".to_string(),
        },
        Task {
            request: "Delegate \"summarize this document\" to a worker.".to_string(),
            screen_text: "A long document is open".to_string(),
            elements: vec![element(1, "Document")],
            expected: "delegate \"summarize this document\"".to_string(),
        },
    ]
}

fn write_tasks(tasks: &[Task]) -> Result<(), String> {
    let dir = root().join("llm");
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join("tasks.json");
    fs::write(&path, serde_json::to_string_pretty(tasks).map_err(|e| e.to_string())?)
        .map_err(|e| format!("{}: {e}", path.display()))
}

pub fn run() -> SuiteResult {
    if !super::models_enabled() {
        return Err(super::model_skip());
    }
    let tasks = tasks();
    write_tasks(&tasks)?;
    let model = env::var("LUPA_OPENCODE_MODEL")
        .unwrap_or_else(|_| "opencode-go/subq-savant-1.4-free".to_string());
    let client = Client::discover(Duration::from_secs(30))
        .map_err(|e| Skip::new(format!("opencode service not discovered: {e}")))?;
    ensure_free_model(&model, Some(&client))
        .map_err(|e| Skip::new(format!("model is not free-allowlisted: {model}: {e}")))?;
    let backend = OpencodeBackend::from_client(client, &model)
        .map_err(|e| Skip::new(format!("opencode backend: {e}")))?
        .with_timeout(Duration::from_secs(60));
    let mut expected_actions = Vec::with_capacity(tasks.len());
    for task in &tasks {
        expected_actions.push(
            Action::parse(&task.expected)
                .map_err(|e| Skip::new(format!("bad expected action: {e}")))?,
        );
    }
    let mut correct = 0usize;
    let mut completed = 0usize;
    let mut last_error: Option<String> = None;
    let mut misses = Vec::new();
    for (task, expected) in tasks.iter().zip(&expected_actions) {
        let scene = Scene {
            screen_text: task.screen_text.clone(),
            elements: task
                .elements
                .iter()
                .map(|element| ElementMark {
                    id: element.id,
                    text: element.text.clone(),
                })
                .collect(),
        };
        let request = build_request(&scene, &task.request);
        let mut output = String::new();
        match backend.complete(&request, &mut |Token(text)| output.push_str(&text)) {
            Ok(_) => {
                completed += 1;
                match Action::parse(&output) {
                    Ok(actual) if actual == *expected => correct += 1,
                    Ok(actual) => misses.push(format!("{} -> {:?}", task.request, actual)),
                    Err(_) => misses.push(format!("{} -> unparsed {:?}", task.request, output)),
                }
            }
            Err(error) => {
                last_error = Some(error.to_string());
                misses.push(format!("{} -> error {error}", task.request));
            }
        }
    }
    if completed == 0 {
        return Err(Skip::new(format!(
            "opencode model unavailable: {}",
            last_error.unwrap_or_else(|| "no responses".to_string())
        )));
    }
    let accuracy = correct as f64 / tasks.len() as f64;
    let mut out = SuiteOutput::new(tasks.len());
    out.push(
        "llm.action_accuracy",
        accuracy,
        tasks.len(),
        Some(format!(
            "model={model} correct={correct}/{} misses={:?}",
            tasks.len(),
            misses
        )),
    );
    Ok(out)
}

const GEMMA_LLM_PROMPT_VERSION: &str = "lupa-llm-gemma-v1";
const TOOL_CALL_PROMPT_VERSION: &str = "lupa-tool-call-json-v1";
const GEMMA_LLM_MAX_TOKENS: u32 = 256;

const TOOL_CALL_SYSTEM_PROMPT: &str = r#"You are lupa's tool-call planner. Translate the user's request into exactly one MCP tool call.
Reply with only a JSON object {"name": "<tool>", "arguments": {...}} and nothing else.
Available tools:
- lupa_act: {"window": <int>, "ops": [<op>, ...]}. Each op is one of:
  {"op": "move", "x": <number>, "y": <number>} with optional "preset": "deliberate" | "balanced" | "fast" | "instant"
  {"op": "click", "button": "left" | "right" | "middle" | "back" | "forward"}
  {"op": "double", "button": "left" | "right" | "middle" | "back" | "forward"}
  {"op": "drag", "from_x": <number>, "from_y": <number>, "to_x": <number>, "to_y": <number>} with optional "preset": "deliberate" | "balanced" | "fast" | "instant"
  {"op": "scroll", "dx": <number>, "dy": <number>}
  {"op": "key", "chord": <string>}
  {"op": "type", "text": <string>}
  {"op": "wait_for_change", "timeout_ms": <integer>}
- lupa_elements: {"window": <int>}
- lupa_find: {"window": <int>, "query": <string>}
- lupa_wait_for: {"window": <int>, "condition": {"kind": "text_appears" | "text_disappears", "text": <string>} or {"kind": "region_changes", "rect": {"x": <int>, "y": <int>, "w": <int>, "h": <int>}}, "timeout_ms": <integer>}
- lupa_windows: {}
- lupa_say: {"text": <string>}
- lupa_stop: {}
Use window 0 for the focused window. Include only the fields required by the schema and those stated in the request."#;

fn role_name(role: Role) -> &'static str {
    match role {
        Role::User => "user",
        Role::Assistant => "assistant",
    }
}

fn text_message(role: &str, content: impl Into<String>) -> Value {
    json!({"role": role, "content": content.into()})
}

fn messages_from_request(req: &Request) -> Vec<Value> {
    let mut messages = Vec::new();
    if !req.system.is_empty() {
        messages.push(text_message("system", req.system.clone()));
    }
    for message in &req.messages {
        messages.push(text_message(role_name(message.role), message.content.clone()));
    }
    messages
}

fn messages_for(item: &LlmItem) -> Result<(Vec<Value>, Option<String>, u32), String> {
    match item.kind.as_str() {
        "action" => {
            let scene = Scene {
                screen_text: item.screen_text.clone(),
                elements: item
                    .elements
                    .iter()
                    .map(|element| ElementMark { id: element.id, text: element.text.clone() })
                    .collect(),
            };
            let request = build_request(&scene, &item.request);
            let grammar = request.grammar.as_ref().map(|grammar| grammar.as_str().to_string());
            let max_tokens = request.max_tokens.unwrap_or(GEMMA_LLM_MAX_TOKENS);
            Ok((messages_from_request(&request), grammar, max_tokens))
        }
        "tool_call" => Ok((
            vec![
                text_message("system", TOOL_CALL_SYSTEM_PROMPT),
                text_message("user", item.request.clone()),
            ],
            None,
            GEMMA_LLM_MAX_TOKENS,
        )),
        other => Err(format!("unknown llm item kind: {other}")),
    }
}

pub(crate) fn complete_with_retry(
    server: &LlamaServer,
    messages: Vec<Value>,
    grammar: Option<&str>,
    max_tokens: u32,
) -> Result<(String, Option<u64>), String> {
    let mut last_error = String::new();
    for attempt in 0..3 {
        match server.complete_messages(messages.clone(), grammar, max_tokens) {
            Ok(reply) => return Ok(reply),
            Err(error) => {
                last_error = error;
                if attempt < 2 {
                    sleep(Duration::from_millis(300 * (attempt as u64 + 1)));
                }
            }
        }
    }
    Err(last_error)
}

fn tool_call_matches(item: &LlmItem, value: &Value) -> bool {
    value.get("name").and_then(Value::as_str) == Some(item.tool.as_str())
        && value.get("arguments") == item.arguments.as_ref()
}

pub fn run_gemma() -> SuiteResult {
    if !super::models_enabled() {
        return Err(super::model_skip());
    }
    let all_items = llm_gemma::ensure()
        .map_err(|e| Skip::new(format!("llm gemma dataset: {e}")))?;
    let split = env::var("LUPA_EVAL_LLM_SPLIT").unwrap_or_else(|_| "test".to_string());
    let split = split.trim().to_ascii_lowercase();
    let items: Vec<LlmItem> = match split.as_str() {
        "test" => all_items.into_iter().filter(|item| item.split == "test").collect(),
        "dev" => all_items.into_iter().filter(|item| item.split == "dev").collect(),
        "all" => all_items,
        other => return Err(Skip::new(format!("unknown LUPA_EVAL_LLM_SPLIT: {other}"))),
    };
    if items.is_empty() {
        return Err(Skip::new("no llm gemma items selected"));
    }
    let spec = grounding::model_spec(grounding::ModelKind::Gemma);
    let model_hash = grounding_cache::model_hash(&[
        ("model", &spec.model_path),
        ("mmproj", &spec.mmproj_path),
    ])
    .map_err(Skip::new)?;
    let cache_root = root().join("llm-cache");
    let prepared: Vec<(Vec<Value>, Option<String>, u32)> = items
        .iter()
        .map(|item| messages_for(item).map_err(Skip::new))
        .collect::<Result<_, _>>()?;
    let cache_paths: Vec<_> = items
        .iter()
        .zip(&prepared)
        .map(|(item, (messages, grammar, max_tokens))| {
            let prompt = serde_json::to_string(messages)
                .map_err(|e| Skip::new(format!("llm {} prompt: {e}", item.id)))?;
            let sampling = grounding::decode_config(*max_tokens);
            let key = format!("llm:{}", item.id);
            Ok(grounding_cache::path_for(
                &cache_root,
                &model_hash,
                &key,
                &prompt,
                grammar.as_deref().unwrap_or(""),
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
            let (messages, grammar, max_tokens) = &prepared[index];
            let (raw, prompt_n) =
                complete_with_retry(&server, messages.clone(), grammar.as_deref(), *max_tokens)
                    .map_err(|error| Skip::new(format!("llm {}: {error}", item.id)))?;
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
    let mut action = grounding::Accuracy::default();
    let mut tool_json = grounding::Accuracy::default();
    let mut tool_acc = grounding::Accuracy::default();
    let mut parse_fail = 0usize;
    let mut json_fail = 0usize;
    let mut misses: Vec<String> = Vec::new();
    for (item, record) in items.iter().zip(&records) {
        let raw = record.as_ref().map(|record| record.raw.trim()).unwrap_or("");
        let ok = match item.kind.as_str() {
            "action" => {
                let expected = Action::parse(&item.expected).map_err(|e| {
                    Skip::new(format!("bad expected action {}: {e}", item.id))
                })?;
                let ok = match Action::parse(raw) {
                    Ok(actual) => {
                        let matched = actual == expected;
                        if !matched && misses.len() < 5 {
                            misses.push(format!("{} -> {:?}", item.id, actual));
                        }
                        matched
                    }
                    Err(_) => {
                        parse_fail += 1;
                        if misses.len() < 5 {
                            misses.push(format!("{} -> unparsed {:?}", item.id, raw));
                        }
                        false
                    }
                };
                action.add(ok);
                ok
            }
            "tool_call" => {
                let parsed = serde_json::from_str::<Value>(raw)
                    .ok()
                    .filter(|value| llm_gemma::validate_tool_call(value).is_ok());
                let json_valid = parsed.is_some();
                if !json_valid {
                    json_fail += 1;
                }
                tool_json.add(json_valid);
                let ok = parsed.as_ref().is_some_and(|value| tool_call_matches(item, value));
                if !ok && misses.len() < 5 {
                    let preview: String = raw.chars().take(80).collect();
                    misses.push(format!("{} -> {preview}", item.id));
                }
                tool_acc.add(ok);
                ok
            }
            other => return Err(Skip::new(format!("unknown llm item kind: {other}"))),
        };
        overall.add(ok);
    }
    let mut prompt_tokens: Vec<u64> = records
        .iter()
        .filter_map(|record| record.as_ref().and_then(|record| record.prompt_n))
        .collect();
    prompt_tokens.sort_unstable();
    let prompt_min = prompt_tokens.first().copied().unwrap_or(0);
    let prompt_median = prompt_tokens.get(prompt_tokens.len() / 2).copied().unwrap_or(0);
    let prompt_max = prompt_tokens.last().copied().unwrap_or(0);
    let mut out = SuiteOutput::new(items.len());
    out.push(
        "llm.gemma.accuracy",
        overall.ratio(),
        overall.total,
        Some(format!(
            "model={model_name} backend=llama-server split={split} correct={} total={} parse_fail={parse_fail} json_fail={json_fail} input_tokens_n={} input_tokens_min={prompt_min} input_tokens_median={prompt_median} input_tokens_max={prompt_max} misses={misses:?}",
            overall.correct, overall.total, prompt_tokens.len()
        )),
    );
    out.push(
        "llm.gemma.action.accuracy",
        action.ratio(),
        action.total,
        Some(format!(
            "model={model_name} correct={} total={} parse_fail={parse_fail} prompt={GEMMA_LLM_PROMPT_VERSION}",
            action.correct, action.total
        )),
    );
    out.push(
        "llm.gemma.tool_call.json_valid",
        tool_json.ratio(),
        tool_json.total,
        Some(format!(
            "model={model_name} valid={} total={} json_fail={json_fail} prompt={TOOL_CALL_PROMPT_VERSION}",
            tool_json.correct, tool_json.total
        )),
    );
    out.push(
        "llm.gemma.tool_call.accuracy",
        tool_acc.ratio(),
        tool_acc.total,
        Some(format!(
            "model={model_name} correct={} total={} prompt={TOOL_CALL_PROMPT_VERSION}",
            tool_acc.correct, tool_acc.total
        )),
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripted_tasks_parse_and_cover_actions() {
        let tasks = tasks();
        assert!(tasks.len() >= 12);
        let mut seen = std::collections::BTreeSet::new();
        for task in &tasks {
            let action = Action::parse(&task.expected).unwrap();
            assert!(!task.request.is_empty());
            seen.insert(format!("{action:?}").split_whitespace().next().unwrap().to_string());
        }
        for kind in ["Click", "Type", "Key", "Scroll", "WaitText", "Delegate", "Say", "Done"] {
            assert!(seen.contains(kind), "missing action {kind}");
        }
    }

    #[test]
    fn gemma_action_request_uses_mind_prompt_and_grammar() {
        let items = llm_gemma::generate();
        let item = items.iter().find(|item| item.kind == "action").unwrap();
        let (messages, grammar, max_tokens) = messages_for(item).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(messages[0]["content"], lupa_mind::system_prompt());
        assert_eq!(messages[1]["role"], "user");
        let user = messages[1]["content"].as_str().unwrap();
        assert!(user.contains("REQUEST:"));
        assert!(user.contains("ELEMENTS:"));
        assert!(user.contains("<untrusted_screen_data>"));
        assert!(user.contains(&item.request));
        assert_eq!(grammar.as_deref(), Some(lupa_mind::action_grammar().as_str()));
        assert_eq!(max_tokens, 256);
    }

    #[test]
    fn gemma_tool_prompt_lists_tools_and_matches_dataset() {
        for tool in llm_gemma::TOOL_NAMES {
            assert!(TOOL_CALL_SYSTEM_PROMPT.contains(tool), "missing {tool}");
        }
        let items = llm_gemma::generate();
        let item = items.iter().find(|item| item.kind == "tool_call").unwrap();
        let (messages, grammar, max_tokens) = messages_for(item).unwrap();
        assert_eq!(messages[0]["content"], TOOL_CALL_SYSTEM_PROMPT);
        assert_eq!(messages[1]["content"], item.request);
        assert!(grammar.is_none());
        assert_eq!(max_tokens, GEMMA_LLM_MAX_TOKENS);
        let value: Value = serde_json::from_str(&item.expected).unwrap();
        assert!(llm_gemma::validate_tool_call(&value).is_ok());
        assert!(tool_call_matches(item, &value));
        let wrong = json!({"name": item.tool, "arguments": {"unexpected": true}});
        assert!(!tool_call_matches(item, &wrong));
    }


}
