use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::root;

pub const SLUG: &str = "llm-gemma";
pub const VERSION: u32 = 1;
pub const KINDS: [&str; 2] = ["action", "tool_call"];
pub const TOOL_NAMES: [&str; 7] = [
    "lupa_act",
    "lupa_elements",
    "lupa_find",
    "lupa_wait_for",
    "lupa_windows",
    "lupa_say",
    "lupa_stop",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmElement {
    pub id: u32,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LlmItem {
    pub id: String,
    pub split: String,
    pub kind: String,
    pub request: String,
    #[serde(default)]
    pub screen_text: String,
    #[serde(default)]
    pub elements: Vec<LlmElement>,
    #[serde(default)]
    pub expected: String,
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub arguments: Option<Value>,
}

pub fn dir() -> PathBuf {
    root().join(SLUG)
}

fn render_tree(tree: &[(u32, &str, &str)]) -> (String, Vec<LlmElement>) {
    let mut screen_text = String::new();
    let mut elements = Vec::with_capacity(tree.len());
    for (index, (id, role, label)) in tree.iter().enumerate() {
        let x = 24 + (index as i32 % 3) * 150;
        let y = 24 + (index as i32 / 3) * 40;
        let quoted = label.replace('\\', "\\\\").replace('"', "\\\"");
        let _ = writeln!(screen_text, "#{id} {role} \"{quoted}\" ({x},{y} 120x28)");
        elements.push(LlmElement { id: *id, text: (*label).to_string() });
    }
    (screen_text.trim_end().to_string(), elements)
}

fn action_item(
    split: &str,
    slug: &str,
    request: &str,
    tree: &[(u32, &str, &str)],
    expected: &str,
) -> LlmItem {
    let (screen_text, elements) = render_tree(tree);
    LlmItem {
        id: format!("action-{split}-{slug}"),
        split: split.to_string(),
        kind: "action".to_string(),
        request: request.to_string(),
        screen_text,
        elements,
        expected: expected.to_string(),
        tool: String::new(),
        arguments: None,
    }
}

fn push_action(
    out: &mut Vec<LlmItem>,
    split: &str,
    slug: &str,
    request: &str,
    tree: &[(u32, &str, &str)],
    expected: &str,
) {
    let n = out
        .iter()
        .filter(|item| item.kind == "action" && item.id.starts_with(&format!("action-{split}-{slug}-")))
        .count()
        + 1;
    let mut item = action_item(split, slug, request, tree, expected);
    item.id = format!("action-{split}-{slug}-{n:02}");
    out.push(item);
}

fn tool_item(split: &str, seq: usize, request: &str, tool: &str, arguments: Value) -> LlmItem {
    let expected = json!({ "name": tool, "arguments": arguments });
    LlmItem {
        id: format!("tool-{split}-{seq:02}"),
        split: split.to_string(),
        kind: "tool_call".to_string(),
        request: request.to_string(),
        screen_text: String::new(),
        elements: Vec::new(),
        expected: expected.to_string(),
        tool: tool.to_string(),
        arguments: Some(arguments),
    }
}

fn push_tool(
    out: &mut Vec<LlmItem>,
    split: &str,
    request: &str,
    tool: &str,
    arguments: Value,
) {
    let seq = out
        .iter()
        .filter(|item| item.kind == "tool_call" && item.split == split)
        .count()
        + 1;
    out.push(tool_item(split, seq, request, tool, arguments));
}

pub fn validate_tool_call(value: &Value) -> Result<(), String> {
    let obj = value.as_object().ok_or_else(|| "tool call must be a JSON object".to_string())?;
    if obj.len() != 2 || !obj.contains_key("name") || !obj.contains_key("arguments") {
        return Err("tool call must have only name and arguments".to_string());
    }
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "name must be a string".to_string())?;
    if !TOOL_NAMES.contains(&name) {
        return Err(format!("unknown tool: {name}"));
    }
    let arguments = obj
        .get("arguments")
        .and_then(Value::as_object)
        .ok_or_else(|| "arguments must be an object".to_string())?;
    match name {
        "lupa_act" => validate_act(arguments),
        "lupa_elements" => check_keys(arguments, &["window"]),
        "lupa_find" => {
            check_keys(arguments, &["window", "query"])?;
            require_str(arguments, "query")
        }
        "lupa_wait_for" => {
            check_keys(arguments, &["window", "condition", "timeout_ms"])?;
            let condition = arguments
                .get("condition")
                .and_then(Value::as_object)
                .ok_or_else(|| "condition must be an object".to_string())?;
            check_keys(condition, &["kind", "text", "rect"])?;
            match condition.get("kind").and_then(Value::as_str) {
                Some("text_appears" | "text_disappears") => {
                    check_keys(condition, &["kind", "text"])?;
                    require_str(condition, "text")
                }
                Some("region_changes") => {
                    check_keys(condition, &["kind", "rect"])?;
                    let rect = condition
                        .get("rect")
                        .and_then(Value::as_object)
                        .ok_or_else(|| "condition.rect must be an object".to_string())?;
                    check_keys(rect, &["x", "y", "w", "h"])?;
                    for key in ["x", "y", "w", "h"] {
                        if rect.get(key).and_then(Value::as_i64).is_none() {
                            return Err(format!("condition.rect.{key} must be an integer"));
                        }
                    }
                    if rect.get("w").and_then(Value::as_i64).is_some_and(|w| w <= 0)
                        || rect.get("h").and_then(Value::as_i64).is_some_and(|h| h <= 0)
                    {
                        return Err("condition.rect w and h must be positive".to_string());
                    }
                    Ok(())
                }
                _ => Err("unknown condition kind".to_string()),
            }
        }
        "lupa_windows" => check_keys(arguments, &[]),
        "lupa_say" => {
            check_keys(arguments, &["text"])?;
            require_str(arguments, "text")
        }
        "lupa_stop" => check_keys(arguments, &[]),
        _ => Err(format!("unknown tool: {name}")),
    }
}

fn validate_act(arguments: &serde_json::Map<String, Value>) -> Result<(), String> {
    check_keys(arguments, &["window", "ops"])?;
    let ops = arguments
        .get("ops")
        .and_then(Value::as_array)
        .ok_or_else(|| "ops must be an array".to_string())?;
    if ops.is_empty() {
        return Err("ops must not be empty".to_string());
    }
    for op in ops {
        let obj = op.as_object().ok_or_else(|| "op must be an object".to_string())?;
        match obj.get("op").and_then(Value::as_str) {
            Some("move") => {
                check_keys(obj, &["op", "x", "y", "preset"])?;
                require_number(obj, "x")?;
                require_number(obj, "y")?;
            }
            Some("click" | "double") => {
                check_keys(obj, &["op", "button"])?;
                if let Some(button) = obj.get("button") {
                    match button.as_str() {
                        Some("left" | "right" | "middle" | "back" | "forward") => {}
                        _ => return Err("invalid button".to_string()),
                    }
                }
            }
            Some("drag") => {
                check_keys(obj, &["op", "from_x", "from_y", "to_x", "to_y", "preset"])?;
                for key in ["from_x", "from_y", "to_x", "to_y"] {
                    require_number(obj, key)?;
                }
            }
            Some("scroll") => {
                check_keys(obj, &["op", "dx", "dy"])?;
                require_number(obj, "dx")?;
                require_number(obj, "dy")?;
            }
            Some("key") => {
                check_keys(obj, &["op", "chord"])?;
                require_str(obj, "chord")?;
            }
            Some("type") => {
                check_keys(obj, &["op", "text"])?;
                if !obj.get("text").is_some_and(Value::is_string) {
                    return Err("text must be a string".to_string());
                }
            }
            Some("wait_for_change") => {
                check_keys(obj, &["op", "timeout_ms"])?;
                if obj.get("timeout_ms").and_then(Value::as_i64).is_none() {
                    return Err("timeout_ms must be an integer".to_string());
                }
            }
            _ => return Err("unknown op".to_string()),
        }
    }
    Ok(())
}

fn check_keys(
    obj: &serde_json::Map<String, Value>,
    allowed: &[&str],
) -> Result<(), String> {
    if let Some(key) = obj.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("unexpected key: {key}"));
    }
    Ok(())
}

fn require_str(obj: &serde_json::Map<String, Value>, key: &str) -> Result<(), String> {
    match obj.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(()),
        _ => Err(format!("{key} must be a non-empty string")),
    }
}

fn require_number(obj: &serde_json::Map<String, Value>, key: &str) -> Result<(), String> {
    match obj.get(key).and_then(Value::as_f64) {
        Some(value) if value.is_finite() => Ok(()),
        _ => Err(format!("{key} must be a number")),
    }
}

pub fn generate() -> Vec<LlmItem> {
    let mut items = Vec::new();
    action_cases(&mut items);
    tool_cases(&mut items);
    items
}

fn action_cases(out: &mut Vec<LlmItem>) {
    let dev = "dev";
    let test = "test";
    push_action(out, dev, "click", "Click Save.", &[(1, "push button", "Cancel"), (4, "push button", "Save")], "click #4");
    push_action(out, test, "click", "Click the Continue button.", &[(2, "push button", "Back"), (5, "push button", "Continue"), (8, "push button", "Help")], "click #5");
    push_action(out, test, "click", "Open the File menu.", &[(1, "menu item", "File"), (2, "menu item", "Edit"), (3, "menu item", "View")], "click #1");
    push_action(out, test, "click", "Keep editing the document.", &[(6, "push button", "Discard"), (9, "push button", "Keep editing")], "click #9");
    push_action(out, test, "click", "Attach a file to the message.", &[(3, "icon", "Attach file"), (4, "icon", "Send"), (5, "icon", "Emoji")], "click #3");

    push_action(out, dev, "type", "Type \"user@example.com\" into the Email field.", &[(1, "entry", "Email"), (2, "push button", "Cancel")], "type #1 \"user@example.com\"");
    push_action(out, test, "type", "Enter \"Weekly plan\" in the Subject field.", &[(3, "entry", "Subject"), (4, "entry", "Body")], "type #3 \"Weekly plan\"");
    push_action(out, test, "type", "Type \"meeting notes\" into Search.", &[(2, "entry", "Search"), (5, "push button", "Go")], "type #2 \"meeting notes\"");
    push_action(out, test, "type", "Set the Filename to \"draft-2.md\".", &[(7, "entry", "Filename"), (8, "push button", "Save")], "type #7 \"draft-2.md\"");
    push_action(out, test, "type", "Write \"See you at 3\" in the Message box.", &[(5, "entry", "Message"), (6, "push button", "Send")], "type #5 \"See you at 3\"");

    push_action(out, dev, "key", "Press ctrl and s together.", &[(1, "push button", "Save"), (2, "push button", "Cancel")], "key ctrl+s");
    push_action(out, test, "key", "Undo the last edit.", &[(1, "text", "Document")], "key ctrl+z");
    push_action(out, test, "key", "Open a new tab.", &[(1, "page tab", "Home")], "key ctrl+t");
    push_action(out, test, "key", "Close the current window.", &[(1, "text", "Editor")], "key alt+f4");
    push_action(out, test, "key", "Jump down one screen.", &[(1, "text", "Page 1")], "key pagedown");

    push_action(out, dev, "scroll", "Scroll the Results list down 3 steps.", &[(4, "list", "Results")], "scroll #4 down 3");
    push_action(out, test, "scroll", "Scroll Inbox up 2 steps.", &[(2, "list", "Inbox")], "scroll #2 up 2");
    push_action(out, test, "scroll", "Move the Timeline right 4 units.", &[(9, "list", "Timeline")], "scroll #9 right 4");
    push_action(out, test, "scroll", "Scroll the Sidebar left 1 step.", &[(6, "list", "Sidebar")], "scroll #6 left 1");
    push_action(out, test, "scroll", "Scroll down 5 notches in the Messages list.", &[(3, "list", "Messages")], "scroll #3 down 5");

    push_action(out, dev, "wait", "Wait until the text \"Saved\" appears.", &[(1, "text", "Saving...")], "wait text \"Saved\"");
    push_action(out, test, "wait", "Wait for \"Loading complete\" to appear.", &[(1, "text", "Loading...")], "wait text \"Loading complete\"");
    push_action(out, test, "wait", "Wait until the page says \"Ready\".", &[(1, "text", "Connecting")], "wait text \"Ready\"");
    push_action(out, test, "wait", "Keep waiting until you see \"Download complete\".", &[(1, "text", "Downloading 40%")], "wait text \"Download complete\"");
    push_action(out, test, "wait", "Hold on until \"Upload finished\" shows up.", &[(1, "text", "Uploading")], "wait text \"Upload finished\"");

    push_action(out, dev, "delegate", "Delegate the task \"summarize the git log\".", &[(1, "push button", "Terminal")], "delegate \"summarize the git log\"");
    push_action(out, test, "delegate", "Hand off \"check disk usage\" to the background agent.", &[(1, "push button", "Files")], "delegate \"check disk usage\"");
    push_action(out, test, "delegate", "Ask the worker to \"count the lines of code\".", &[(1, "push button", "Editor")], "delegate \"count the lines of code\"");
    push_action(out, test, "delegate", "Delegate \"update the dependency lockfile\".", &[(1, "push button", "Terminal")], "delegate \"update the dependency lockfile\"");
    push_action(out, test, "delegate", "Give the task \"list open network ports\" to a subagent.", &[(1, "push button", "Settings")], "delegate \"list open network ports\"");

    push_action(out, dev, "say", "Say \"Done, saved the file\".", &[(1, "text", "Saved")], "say \"Done, saved the file\"");
    push_action(out, test, "say", "Say \"Searching now\".", &[(1, "text", "Search")], "say \"Searching now\"");
    push_action(out, test, "say", "Tell the user \"I could not find that setting\".", &[(1, "text", "Settings")], "say \"I could not find that setting\"");
    push_action(out, test, "say", "Announce \"The download finished\".", &[(1, "text", "Downloads")], "say \"The download finished\"");
    push_action(out, test, "say", "Reply with \"Opening the calendar\".", &[(1, "page tab", "Calendar")], "say \"Opening the calendar\"");

    push_action(out, dev, "point", "Point at the Save button.", &[(1, "push button", "Save"), (2, "push button", "Cancel")], "point \"Save\"");
    push_action(out, test, "point", "Show me where the Settings icon is.", &[(1, "icon", "Settings"), (2, "icon", "Profile")], "point \"Settings\"");
    push_action(out, test, "point", "Circle the Attach button.", &[(1, "push button", "Attach"), (2, "push button", "Emoji")], "point \"Attach\"");
    push_action(out, test, "point", "Locate the Search field.", &[(1, "entry", "Search"), (2, "entry", "Filter")], "point \"Search\"");
    push_action(out, test, "point", "Draw a circle around the Download button.", &[(1, "push button", "Download"), (2, "push button", "Upload")], "point \"Download\"");

    push_action(out, dev, "tool", "Turn on the draw tool.", &[(1, "push button", "Tools")], "tool draw on");
    push_action(out, test, "tool", "Turn off the draw tool.", &[(1, "push button", "Tools")], "tool draw off");
    push_action(out, test, "tool", "Enable the ink tool.", &[(1, "push button", "Tools")], "tool ink on");
    push_action(out, test, "tool", "Disable the ink tool.", &[(1, "push button", "Tools")], "tool ink off");
    push_action(out, test, "tool", "Switch on the pointer tool.", &[(1, "push button", "Tools")], "tool pointer on");

    push_action(out, dev, "done", "You have completed the task; the file is saved.", &[(1, "text", "Saved")], "done");
    push_action(out, test, "done", "The message has been sent; stop here.", &[(1, "text", "Sent")], "done");
    push_action(out, test, "done", "Everything is finished.", &[(1, "text", "Complete")], "done");
    push_action(out, test, "done", "No further action is needed.", &[(1, "text", "Done")], "done");
    push_action(out, test, "done", "The changes are applied; finish.", &[(1, "text", "Applied")], "done");
}

fn tool_cases(out: &mut Vec<LlmItem>) {
    let dev = "dev";
    let test = "test";
    push_tool(out, dev, "List the open windows.", "lupa_windows", json!({}));
    push_tool(out, dev, "Get the elements for window 12.", "lupa_elements", json!({"window": 12}));
    push_tool(out, dev, "Find elements with the query \"Save\" in the focused window.", "lupa_find", json!({"window": 0, "query": "Save"}));
    push_tool(out, dev, "Wait for the text \"Ready\" to appear in the focused window with timeout 5000 ms.", "lupa_wait_for", json!({"window": 0, "condition": {"kind": "text_appears", "text": "Ready"}, "timeout_ms": 5000}));
    push_tool(out, dev, "Say \"Hello there\" aloud.", "lupa_say", json!({"text": "Hello there"}));
    push_tool(out, dev, "Stop the agent.", "lupa_stop", json!({}));
    push_tool(out, dev, "Click the left mouse button in window 7.", "lupa_act", json!({"window": 7, "ops": [{"op": "click", "button": "left"}]}));
    push_tool(out, dev, "Press ctrl+s in the focused window.", "lupa_act", json!({"window": 0, "ops": [{"op": "key", "chord": "ctrl+s"}]}));
    push_tool(out, dev, "Type \"hello\" into window 4.", "lupa_act", json!({"window": 4, "ops": [{"op": "type", "text": "hello"}]}));
    push_tool(out, dev, "Move the pointer to 120, 240 in window 5.", "lupa_act", json!({"window": 5, "ops": [{"op": "move", "x": 120, "y": 240}]}));

    push_tool(out, test, "Click the right mouse button in window 3.", "lupa_act", json!({"window": 3, "ops": [{"op": "click", "button": "right"}]}));
    push_tool(out, test, "Double-click the left button in the focused window.", "lupa_act", json!({"window": 0, "ops": [{"op": "double", "button": "left"}]}));
    push_tool(out, test, "Drag from 10, 20 to 30, 40 in window 8.", "lupa_act", json!({"window": 8, "ops": [{"op": "drag", "from_x": 10, "from_y": 20, "to_x": 30, "to_y": 40}]}));
    push_tool(out, test, "Scroll by dx 0 and dy -5 in window 9.", "lupa_act", json!({"window": 9, "ops": [{"op": "scroll", "dx": 0, "dy": -5}]}));
    push_tool(out, test, "Press ctrl+shift+t in window 2.", "lupa_act", json!({"window": 2, "ops": [{"op": "key", "chord": "ctrl+shift+t"}]}));
    push_tool(out, test, "Type \"meeting notes\" into window 6.", "lupa_act", json!({"window": 6, "ops": [{"op": "type", "text": "meeting notes"}]}));
    push_tool(out, test, "Wait for a change with timeout 500 ms in window 1.", "lupa_act", json!({"window": 1, "ops": [{"op": "wait_for_change", "timeout_ms": 500}]}));
    push_tool(out, test, "Move the pointer to 300, 400 with the fast preset in window 11.", "lupa_act", json!({"window": 11, "ops": [{"op": "move", "x": 300, "y": 400, "preset": "fast"}]}));
    push_tool(out, test, "Click the middle mouse button in the focused window.", "lupa_act", json!({"window": 0, "ops": [{"op": "click", "button": "middle"}]}));
    push_tool(out, test, "Double-click the right button in window 13.", "lupa_act", json!({"window": 13, "ops": [{"op": "double", "button": "right"}]}));
    push_tool(out, test, "Press alt+tab in the focused window.", "lupa_act", json!({"window": 0, "ops": [{"op": "key", "chord": "alt+tab"}]}));
    push_tool(out, test, "Type \"user@example.com\" into window 14.", "lupa_act", json!({"window": 14, "ops": [{"op": "type", "text": "user@example.com"}]}));
    push_tool(out, test, "Click the back button in window 5.", "lupa_act", json!({"window": 5, "ops": [{"op": "click", "button": "back"}]}));
    push_tool(out, test, "Scroll by dx -3 and dy 0 in window 4.", "lupa_act", json!({"window": 4, "ops": [{"op": "scroll", "dx": -3, "dy": 0}]}));
    push_tool(out, test, "Drag from 1, 2 to 3, 4 with the instant preset in window 15.", "lupa_act", json!({"window": 15, "ops": [{"op": "drag", "from_x": 1, "from_y": 2, "to_x": 3, "to_y": 4, "preset": "instant"}]}));
    push_tool(out, test, "Press enter in window 16.", "lupa_act", json!({"window": 16, "ops": [{"op": "key", "chord": "enter"}]}));
    push_tool(out, test, "Wait for a change with timeout 1500 ms in window 12.", "lupa_act", json!({"window": 12, "ops": [{"op": "wait_for_change", "timeout_ms": 1500}]}));
    push_tool(out, test, "Click the forward button in window 17.", "lupa_act", json!({"window": 17, "ops": [{"op": "click", "button": "forward"}]}));

    push_tool(out, test, "Find elements with the query \"Delete\" in window 3.", "lupa_find", json!({"window": 3, "query": "Delete"}));
    push_tool(out, test, "Find elements with the query \"Inbox\" in the focused window.", "lupa_find", json!({"window": 0, "query": "Inbox"}));
    push_tool(out, test, "Find elements with the query \"Settings\" in window 21.", "lupa_find", json!({"window": 21, "query": "Settings"}));
    push_tool(out, test, "Find elements with the query \"Attach file\" in window 2.", "lupa_find", json!({"window": 2, "query": "Attach file"}));
    push_tool(out, test, "Find elements with the query \"Profile\" in the focused window.", "lupa_find", json!({"window": 0, "query": "Profile"}));

    push_tool(out, test, "Get the elements for the focused window.", "lupa_elements", json!({"window": 0}));
    push_tool(out, test, "Get the elements for window 42.", "lupa_elements", json!({"window": 42}));
    push_tool(out, test, "Get the elements for window 9.", "lupa_elements", json!({"window": 9}));
    push_tool(out, test, "Get the elements for window 100.", "lupa_elements", json!({"window": 100}));

    push_tool(out, test, "Wait for the text \"Saved\" to appear in window 2 with timeout 3000 ms.", "lupa_wait_for", json!({"window": 2, "condition": {"kind": "text_appears", "text": "Saved"}, "timeout_ms": 3000}));
    push_tool(out, test, "Wait until the text \"Loading...\" disappears in the focused window with timeout 10000 ms.", "lupa_wait_for", json!({"window": 0, "condition": {"kind": "text_disappears", "text": "Loading..."}, "timeout_ms": 10000}));
    push_tool(out, test, "Wait for region x 10 y 20 w 100 h 50 to change in window 5 with timeout 2000 ms.", "lupa_wait_for", json!({"window": 5, "condition": {"kind": "region_changes", "rect": {"x": 10, "y": 20, "w": 100, "h": 50}}, "timeout_ms": 2000}));
    push_tool(out, test, "Wait for the text \"Upload finished\" to appear in window 8 with timeout 60000 ms.", "lupa_wait_for", json!({"window": 8, "condition": {"kind": "text_appears", "text": "Upload finished"}, "timeout_ms": 60000}));
    push_tool(out, test, "Wait until the text \"Connecting\" disappears in the focused window with timeout 7000 ms.", "lupa_wait_for", json!({"window": 0, "condition": {"kind": "text_disappears", "text": "Connecting"}, "timeout_ms": 7000}));

    push_tool(out, test, "List the manageable windows.", "lupa_windows", json!({}));
    push_tool(out, test, "Show me the open windows.", "lupa_windows", json!({}));

    push_tool(out, test, "Say \"Searching now\".", "lupa_say", json!({"text": "Searching now"}));
    push_tool(out, test, "Speak the text \"Download complete\".", "lupa_say", json!({"text": "Download complete"}));
    push_tool(out, test, "Say \"I could not find that setting\" aloud.", "lupa_say", json!({"text": "I could not find that setting"}));
    push_tool(out, test, "Say \"Opening the calendar\".", "lupa_say", json!({"text": "Opening the calendar"}));

    push_tool(out, test, "Stop the current agent.", "lupa_stop", json!({}));
    push_tool(out, test, "Stop this agent and release its cursor.", "lupa_stop", json!({}));
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn write_dataset(dir: &Path, items: &[LlmItem]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let manifest_lines: Vec<String> = items
        .iter()
        .map(|item| serde_json::to_string(item).map_err(|e| e.to_string()))
        .collect::<Result<_, _>>()?;
    let mut files: Vec<(&str, String)> = vec![("manifest.jsonl", String::new())];
    for line in &manifest_lines {
        files[0].1.push_str(line);
        files[0].1.push('\n');
    }
    for split in ["dev", "test"] {
        let mut text = String::new();
        for item in items.iter().filter(|item| item.split == split) {
            text.push_str(&serde_json::to_string(item).map_err(|e| e.to_string())?);
            text.push('\n');
        }
        files.push((if split == "dev" { "dev.jsonl" } else { "test.jsonl" }, text));
    }
    for (name, text) in &files {
        let path = dir.join(name);
        fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let dev = items.iter().filter(|item| item.split == "dev").count();
    let test = items.iter().filter(|item| item.split == "test").count();
    let provenance = format!(
        "# Synthetic LLM benchmark provenance\n\n\
         Generated deterministically by `lupa/eval/src/dataset/llm_gemma.rs` (version {VERSION}); no data is committed to git.\n\
         Synthetic task data only, with neutral placeholder labels and names. No third-party data or images.\n\n\
         | Dataset | Source | Licence | Items | Dev | Test | Local path |\n\
         |---|---|---|---:|---:|---:|---|\n\
         | llm-gemma | synthetic generator version {VERSION} | CC0-1.0 (original synthetic) | {} | {dev} | {test} | `{}` |\n\n\
         Splits: `dev.jsonl` and `test.jsonl`, also combined in `manifest.jsonl` with a `split` field per item.\n\
         Kinds: `action` (mind a11y next action), `tool_call` (MCP tool-call JSON).\n\
         Data manifest: `data-sha256.jsonl` (`path`, `relative`, `sha256`) covering the dataset files.\n",
        items.len(),
        dir.display()
    );
    let provenance_path = dir.join("PROVENANCE.md");
    fs::write(&provenance_path, &provenance)
        .map_err(|e| format!("{}: {e}", provenance_path.display()))?;
    let mut manifest_rows = String::new();
    for name in ["manifest.jsonl", "dev.jsonl", "test.jsonl", "PROVENANCE.md"] {
        let path = dir.join(name);
        let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let _ = writeln!(
            manifest_rows,
            "{}",
            json!({
                "path": path.display().to_string(),
                "relative": name,
                "sha256": sha256_hex(&bytes),
            })
        );
    }
    let manifest_path = dir.join("data-sha256.jsonl");
    fs::write(&manifest_path, manifest_rows)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))
}

pub fn ensure() -> Result<Vec<LlmItem>, String> {
    let dir = dir();
    let items = generate();
    write_dataset(&dir, &items)?;
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lupa_mind::Action;

    #[test]
    fn dataset_has_splits_kinds_and_balanced_categories() {
        let items = generate();
        assert_eq!(items.len(), 100);
        assert_eq!(items.iter().filter(|i| i.split == "dev").count(), 20);
        assert_eq!(items.iter().filter(|i| i.split == "test").count(), 80);
        for kind in KINDS {
            assert_eq!(items.iter().filter(|i| i.kind == kind && i.split == "test").count(), 40);
            assert_eq!(items.iter().filter(|i| i.kind == kind && i.split == "dev").count(), 10);
        }
        let ids: std::collections::BTreeSet<_> = items.iter().map(|i| i.id.clone()).collect();
        assert_eq!(ids.len(), items.len());
        for item in &items {
            assert!(!item.request.is_empty());
            assert!(item.id.starts_with(&item.kind) || item.kind == "tool_call");
        }
    }

    #[test]
    fn action_items_parse_and_cover_every_action() {
        let items = generate();
        let mut kinds = std::collections::BTreeSet::new();
        for item in items.iter().filter(|i| i.kind == "action") {
            let action = Action::parse(&item.expected).unwrap();
            let name = format!("{action:?}").split_whitespace().next().unwrap().to_string();
            kinds.insert(name);
            for element in &item.elements {
                assert!(item.screen_text.contains(&format!("#{} ", element.id)));
            }
            assert!(!item.screen_text.is_empty());
        }
        for kind in ["Click", "Type", "Key", "Scroll", "WaitText", "Delegate", "Say", "Point", "Tool", "Done"] {
            assert!(kinds.contains(kind), "missing action {kind}");
        }
    }

    #[test]
    fn tool_items_valid_and_cover_tools() {
        let items = generate();
        let mut tools = std::collections::BTreeSet::new();
        for item in items.iter().filter(|i| i.kind == "tool_call") {
            let value: Value = serde_json::from_str(&item.expected).unwrap();
            validate_tool_call(&value).unwrap();
            assert_eq!(value["name"], item.tool);
            assert_eq!(value["arguments"], item.arguments.clone().unwrap());
            tools.insert(item.tool.clone());
        }
        for tool in TOOL_NAMES {
            assert!(tools.contains(tool), "missing tool {tool}");
        }
    }

    #[test]
    fn write_dataset_hashes_all_files() {
        let dir = std::env::temp_dir().join(format!("lupa-llm-gemma-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let items = generate();
        write_dataset(&dir, &items).unwrap();
        let manifest = fs::read_to_string(dir.join("manifest.jsonl")).unwrap();
        assert_eq!(manifest.lines().count(), items.len());
        let hashes = fs::read_to_string(dir.join("data-sha256.jsonl")).unwrap();
        let rows: Vec<Value> =
            hashes.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(rows.len(), 4);
        for row in rows {
            let name = row["relative"].as_str().unwrap();
            let bytes = fs::read(dir.join(name)).unwrap();
            assert_eq!(row["sha256"].as_str().unwrap(), sha256_hex(&bytes));
        }
        let provenance = fs::read_to_string(dir.join("PROVENANCE.md")).unwrap();
        assert!(provenance.contains("Synthetic"));
        assert!(provenance.contains("CC0-1.0"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tool_validator_rejects_bad_shapes() {
        for bad in [
            json!({}),
            json!({"name": "lupa_nope", "arguments": {}}),
            json!({"name": "lupa_say", "arguments": {}}),
            json!({"name": "lupa_windows", "arguments": {"window": 0}}),
            json!({"name": "lupa_act", "arguments": {"window": 0, "ops": []}}),
            json!({"name": "lupa_act", "arguments": {"window": 0, "ops": [{"op": "click", "button": "side"}]}}),
            json!({"name": "lupa_wait_for", "arguments": {"condition": {"kind": "text_appears", "text": ""}}}),
            json!({"name": "lupa_say", "arguments": {"text": "hi"}, "extra": 1}),
        ] {
            assert!(validate_tool_call(&bad).is_err(), "{bad}");
        }
        assert!(validate_tool_call(&json!({"name": "lupa_wait_for", "arguments": {"window": 0, "condition": {"kind": "text_appears", "text": "Ready"}, "timeout_ms": 5000}})).is_ok());
    }


}
