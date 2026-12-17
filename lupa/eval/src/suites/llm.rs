use std::env;
use std::fs;
use std::time::Duration;

use lupa_mind::{
    Action, Backend, Client, ElementMark, OpencodeBackend, Scene, Token, build_request,
    ensure_free_model,
};
use serde::Serialize;

use super::{Skip, SuiteOutput, SuiteResult};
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
}
