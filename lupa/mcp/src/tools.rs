use lupa_hands::motion::{Point, Preset};
use lupa_hands::{Batch, Button};
use lupa_eyes::WaitCondition;
use serde_json::{Map, Value, json};

use crate::{
    AgentHandle, Control, Element, MAX_BATCH_OPS, MAX_QUERY_BYTES, MAX_TEXT_BYTES, MAX_TIMEOUT_MS,
};

const MAX_COORD: f64 = 1_000_000.0;
const DEFAULT_WINDOW: u64 = 0;
const DEFAULT_WAIT_MS: u32 = 5_000;

pub(crate) fn schemas() -> Vec<Value> {
    vec![
        json!({
            "name": "lupa_act",
            "description": "Run a batch of input ops (move, click, double, drag, scroll, key, type, wait_for_change) against a window for this agent.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "window": {
                        "type": ["integer", "string"],
                        "description": "Target window id; 0 means the focused window."
                    },
                    "ops": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_BATCH_OPS,
                        "items": {
                            "oneOf": [
                                {
                                    "type": "object",
                                    "properties": {
                                        "op": { "const": "move" },
                                        "x": { "type": "number" },
                                        "y": { "type": "number" },
                                        "preset": { "type": "string", "enum": ["deliberate", "balanced", "fast", "instant"] }
                                    },
                                    "required": ["op", "x", "y"],
                                    "additionalProperties": false
                                },
                                {
                                    "type": "object",
                                    "properties": {
                                        "op": { "const": "click" },
                                        "button": { "type": "string", "enum": ["left", "right", "middle", "back", "forward"] }
                                    },
                                    "required": ["op"],
                                    "additionalProperties": false
                                },
                                {
                                    "type": "object",
                                    "properties": {
                                        "op": { "const": "double" },
                                        "button": { "type": "string", "enum": ["left", "right", "middle", "back", "forward"] }
                                    },
                                    "required": ["op"],
                                    "additionalProperties": false
                                },
                                {
                                    "type": "object",
                                    "properties": {
                                        "op": { "const": "drag" },
                                        "from_x": { "type": "number" },
                                        "from_y": { "type": "number" },
                                        "to_x": { "type": "number" },
                                        "to_y": { "type": "number" }
                                    },
                                    "required": ["op", "from_x", "from_y", "to_x", "to_y"],
                                    "additionalProperties": false
                                },
                                {
                                    "type": "object",
                                    "properties": {
                                        "op": { "const": "scroll" },
                                        "dx": { "type": "number" },
                                        "dy": { "type": "number" }
                                    },
                                    "required": ["op", "dx", "dy"],
                                    "additionalProperties": false
                                },
                                {
                                    "type": "object",
                                    "properties": {
                                        "op": { "const": "key" },
                                        "chord": { "type": "string", "minLength": 1, "maxLength": 64 }
                                    },
                                    "required": ["op", "chord"],
                                    "additionalProperties": false
                                },
                                {
                                    "type": "object",
                                    "properties": {
                                        "op": { "const": "type" },
                                        "text": { "type": "string", "maxLength": MAX_TEXT_BYTES }
                                    },
                                    "required": ["op", "text"],
                                    "additionalProperties": false
                                },
                                {
                                    "type": "object",
                                    "properties": {
                                        "op": { "const": "wait_for_change" },
                                        "timeout_ms": { "type": "integer", "minimum": 0, "maximum": MAX_TIMEOUT_MS }
                                    },
                                    "required": ["op", "timeout_ms"],
                                    "additionalProperties": false
                                }
                            ]
                        }
                    }
                },
                "required": ["ops"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "lupa_elements",
            "description": "Return the current element index for a window as set-of-marks text plus structured elements with ids and rects.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "window": { "type": ["integer", "string"], "description": "Target window id; 0 means the focused window." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "lupa_find",
            "description": "Find element ids in a window whose text matches a query.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "window": { "type": ["integer", "string"], "description": "Target window id; 0 means the focused window." },
                    "query": { "type": "string", "minLength": 1, "maxLength": MAX_QUERY_BYTES }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "lupa_wait_for",
            "description": "Block until a text appears or disappears, or a region changes, or the timeout expires.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "window": { "type": ["integer", "string"], "description": "Target window id; 0 means the focused window." },
                    "condition": {
                        "oneOf": [
                            {
                                "type": "object",
                                "properties": {
                                    "kind": { "const": "text_appears" },
                                    "text": { "type": "string", "minLength": 1, "maxLength": MAX_QUERY_BYTES }
                                },
                                "required": ["kind", "text"],
                                "additionalProperties": false
                            },
                            {
                                "type": "object",
                                "properties": {
                                    "kind": { "const": "text_disappears" },
                                    "text": { "type": "string", "minLength": 1, "maxLength": MAX_QUERY_BYTES }
                                },
                                "required": ["kind", "text"],
                                "additionalProperties": false
                            },
                            {
                                "type": "object",
                                "properties": {
                                    "kind": { "const": "region_changes" },
                                    "rect": {
                                        "type": "object",
                                        "properties": {
                                            "x": { "type": "integer" },
                                            "y": { "type": "integer" },
                                            "w": { "type": "integer", "minimum": 1 },
                                            "h": { "type": "integer", "minimum": 1 }
                                        },
                                        "required": ["x", "y", "w", "h"],
                                        "additionalProperties": false
                                    }
                                },
                                "required": ["kind", "rect"],
                                "additionalProperties": false
                            }
                        ]
                    },
                    "timeout_ms": { "type": "integer", "minimum": 0, "maximum": MAX_TIMEOUT_MS, "default": DEFAULT_WAIT_MS }
                },
                "required": ["condition"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "lupa_windows",
            "description": "List manageable windows with id, title and app.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "lupa_say",
            "description": "Speak text aloud through lupa.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "minLength": 1, "maxLength": MAX_TEXT_BYTES }
                },
                "required": ["text"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "lupa_stop",
            "description": "Stop this agent and release its cursor and held inputs.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
    ]
}

pub(crate) fn call(
    control: &dyn Control,
    agent: AgentHandle,
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    let obj = args.as_object().ok_or_else(|| "arguments must be an object".to_owned())?;
    match name {
        "lupa_act" => {
            let (window, batch) = parse_act(obj)?;
            match control.submit(agent, batch, window) {
                Ok(ack) => {
                    let structured = json!({
                        "accepted": ack.accepted,
                        "agent": agent.id.0,
                        "color": agent.color
                    });
                    Ok(ok_result(structured, None))
                }
                Err(error) => Ok(tool_error(error.to_string())),
            }
        }
        "lupa_elements" => {
            check_keys(obj, &["window"])?;
            let window = parse_window(obj)?;
            match control.elements(window) {
                Ok(result) => {
                    let elements: Vec<Value> = result.elements.iter().map(element_json).collect();
                    let structured = json!({
                        "window": window,
                        "marks": result.marks,
                        "elements": elements
                    });
                    Ok(ok_result(structured, Some(result.marks)))
                }
                Err(error) => Ok(tool_error(error.to_string())),
            }
        }
        "lupa_find" => {
            check_keys(obj, &["window", "query"])?;
            let window = parse_window(obj)?;
            let query = required_str(obj, "query", MAX_QUERY_BYTES)?;
            if query.trim().is_empty() {
                return Err("query must not be empty".to_owned());
            }
            match control.find(window, &query) {
                Ok(ids) => {
                    let ids: Vec<u32> = ids.into_iter().map(|id| id.0).collect();
                    let structured = json!({ "ids": ids });
                    Ok(ok_result(structured, None))
                }
                Err(error) => Ok(tool_error(error.to_string())),
            }
        }
        "lupa_wait_for" => {
            check_keys(obj, &["window", "condition", "timeout_ms"])?;
            let window = parse_window(obj)?;
            let condition = parse_condition(obj.get("condition"))?;
            let timeout_ms = match obj.get("timeout_ms") {
                None | Some(Value::Null) => DEFAULT_WAIT_MS,
                Some(value) => parse_timeout_ms(value, "timeout_ms")?,
            };
            match control.wait_for(window, condition, timeout_ms) {
                Ok(outcome) => {
                    let structured = json!({ "outcome": outcome.as_str() });
                    Ok(ok_result(structured, Some(outcome.as_str().to_owned())))
                }
                Err(error) => Ok(tool_error(error.to_string())),
            }
        }
        "lupa_windows" => {
            check_keys(obj, &[])?;
            let windows: Vec<Value> = control
                .windows()
                .into_iter()
                .map(|w| json!({ "id": w.id, "title": w.title, "app": w.app }))
                .collect();
            let structured = json!({ "windows": windows });
            Ok(ok_result(structured, None))
        }
        "lupa_say" => {
            check_keys(obj, &["text"])?;
            let text = required_str(obj, "text", MAX_TEXT_BYTES)?;
            if text.trim().is_empty() {
                return Err("text must not be empty".to_owned());
            }
            match control.say(&text) {
                Ok(()) => Ok(ok_result(json!({ "ok": true }), Some("ok".to_owned()))),
                Err(error) => Ok(tool_error(error.to_string())),
            }
        }
        "lupa_stop" => {
            check_keys(obj, &[])?;
            match control.stop(agent) {
                Ok(()) => Ok(ok_result(json!({ "ok": true }), Some("ok".to_owned()))),
                Err(error) => Ok(tool_error(error.to_string())),
            }
        }
        other => Err(format!("unknown tool: {other}")),
    }
}

fn parse_act(obj: &Map<String, Value>) -> Result<(u64, Batch), String> {
    check_keys(obj, &["window", "ops"])?;
    let window = parse_window(obj)?;
    let ops = obj
        .get("ops")
        .ok_or_else(|| "missing ops".to_owned())?
        .as_array()
        .ok_or_else(|| "ops must be an array".to_owned())?;
    if ops.is_empty() {
        return Err("ops must not be empty".to_owned());
    }
    if ops.len() > MAX_BATCH_OPS {
        return Err(format!("ops exceeds {MAX_BATCH_OPS} operations"));
    }
    let mut batch = Batch::new();
    for (index, value) in ops.iter().enumerate() {
        let op = value.as_object().ok_or_else(|| format!("ops[{index}] must be an object"))?;
        let kind = op
            .get("op")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("ops[{index}].op must be a string"))?;
        batch = match kind {
            "move" => {
                check_keys(op, &["op", "x", "y", "preset"])?;
                let x = number(op, "x")?;
                let y = number(op, "y")?;
                let preset = match op.get("preset") {
                    None | Some(Value::Null) => Preset::Balanced,
                    Some(value) => parse_preset(value.as_str().ok_or_else(|| "preset must be a string".to_owned())?)?,
                };
                batch.move_to(Point::new(x as f32, y as f32), preset)
            }
            "click" => {
                check_keys(op, &["op", "button"])?;
                batch.click(parse_button(op)?)
            }
            "double" => {
                check_keys(op, &["op", "button"])?;
                batch.double(parse_button(op)?)
            }
            "drag" => {
                check_keys(op, &["op", "from_x", "from_y", "to_x", "to_y", "preset"])?;
                let from_x = number(op, "from_x")?;
                let from_y = number(op, "from_y")?;
                let to_x = number(op, "to_x")?;
                let to_y = number(op, "to_y")?;
                let preset = match op.get("preset") {
                    None | Some(Value::Null) => Preset::Balanced,
                    Some(value) => parse_preset(value.as_str().ok_or_else(|| "preset must be a string".to_owned())?)?,
                };
                batch.drag(
                    Point::new(from_x as f32, from_y as f32),
                    Point::new(to_x as f32, to_y as f32),
                    preset,
                )
            }
            "scroll" => {
                check_keys(op, &["op", "dx", "dy"])?;
                let dx = number(op, "dx")?;
                let dy = number(op, "dy")?;
                batch.scroll(dx as f32, dy as f32)
            }
            "key" => {
                check_keys(op, &["op", "chord"])?;
                let chord = op
                    .get("chord")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "chord must be a string".to_owned())?;
                if chord.is_empty() || chord.len() > 64 {
                    return Err("chord must be 1..64 bytes".to_owned());
                }
                batch
                    .key(chord)
                    .map_err(|error| format!("ops[{index}].chord: {error}"))?
            }
            "type" => {
                check_keys(op, &["op", "text"])?;
                let text = op
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "text must be a string".to_owned())?;
                if text.len() > MAX_TEXT_BYTES {
                    return Err(format!("text exceeds {MAX_TEXT_BYTES} bytes"));
                }
                batch.type_text(text)
            }
            "wait_for_change" => {
                check_keys(op, &["op", "timeout_ms"])?;
                let timeout_ms = parse_timeout_ms(
                    op.get("timeout_ms")
                        .ok_or_else(|| "missing timeout_ms".to_owned())?,
                    "timeout_ms",
                )?;
                batch.wait_for_change(timeout_ms)
            }
            other => return Err(format!("ops[{index}].op: unknown op {other:?}")),
        };
    }
    Ok((window, batch))
}

fn parse_window(obj: &Map<String, Value>) -> Result<u64, String> {
    match obj.get("window") {
        None | Some(Value::Null) => Ok(DEFAULT_WINDOW),
        Some(Value::Number(number)) => number
            .as_u64()
            .ok_or_else(|| "window must be a non-negative integer".to_owned()),
        Some(Value::String(text)) => text
            .parse::<u64>()
            .map_err(|_| "window must be an integer or decimal string".to_owned()),
        Some(_) => Err("window must be an integer or string".to_owned()),
    }
}

fn parse_condition(value: Option<&Value>) -> Result<WaitCondition, String> {
    let obj = value
        .ok_or_else(|| "missing condition".to_owned())?
        .as_object()
        .ok_or_else(|| "condition must be an object".to_owned())?;
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| "condition.kind must be a string".to_owned())?;
    match kind {
        "text_appears" => {
            check_keys(obj, &["kind", "text"])?;
            let text = required_str(obj, "text", MAX_QUERY_BYTES)?;
            if text.trim().is_empty() {
                return Err("condition.text must not be empty".to_owned());
            }
            Ok(WaitCondition::TextAppears(text))
        }
        "text_disappears" => {
            check_keys(obj, &["kind", "text"])?;
            let text = required_str(obj, "text", MAX_QUERY_BYTES)?;
            if text.trim().is_empty() {
                return Err("condition.text must not be empty".to_owned());
            }
            Ok(WaitCondition::TextDisappears(text))
        }
        "region_changes" => {
            check_keys(obj, &["kind", "rect"])?;
            let rect = obj
                .get("rect")
                .ok_or_else(|| "missing condition.rect".to_owned())?
                .as_object()
                .ok_or_else(|| "condition.rect must be an object".to_owned())?;
            check_keys(rect, &["x", "y", "w", "h"])?;
            let x = integer_i32(rect, "x")?;
            let y = integer_i32(rect, "y")?;
            let w = integer_i32(rect, "w")?;
            let h = integer_i32(rect, "h")?;
            if w <= 0 || h <= 0 {
                return Err("condition.rect w and h must be positive".to_owned());
            }
            Ok(WaitCondition::RegionChanges(lupa_eyes::Rect::new(x, y, w, h)))
        }
        other => Err(format!("unknown condition kind: {other:?}")),
    }
}

fn parse_button(obj: &Map<String, Value>) -> Result<Button, String> {
    match obj.get("button") {
        None | Some(Value::Null) => Ok(Button::Left),
        Some(Value::String(name)) => match name.as_str() {
            "left" => Ok(Button::Left),
            "right" => Ok(Button::Right),
            "middle" => Ok(Button::Middle),
            "back" => Ok(Button::Back),
            "forward" => Ok(Button::Forward),
            other => Err(format!("unknown button: {other:?}")),
        },
        Some(_) => Err("button must be a string".to_owned()),
    }
}

fn parse_preset(name: &str) -> Result<Preset, String> {
    match name {
        "deliberate" => Ok(Preset::Deliberate),
        "balanced" => Ok(Preset::Balanced),
        "fast" => Ok(Preset::Fast),
        "instant" => Ok(Preset::Instant),
        other => Err(format!("unknown preset: {other:?}")),
    }
}

fn parse_timeout_ms(value: &Value, field: &str) -> Result<u32, String> {
    let number = value.as_u64().ok_or_else(|| format!("{field} must be a non-negative integer"))?;
    if number > u64::from(MAX_TIMEOUT_MS) {
        return Err(format!("{field} exceeds {MAX_TIMEOUT_MS}"));
    }
    Ok(number as u32)
}

fn required_str(obj: &Map<String, Value>, field: &str, max_bytes: usize) -> Result<String, String> {
    let value = obj.get(field).ok_or_else(|| format!("missing {field}"))?;
    let text = value.as_str().ok_or_else(|| format!("{field} must be a string"))?;
    if text.len() > max_bytes {
        return Err(format!("{field} exceeds {max_bytes} bytes"));
    }
    Ok(text.to_owned())
}

fn number(obj: &Map<String, Value>, field: &str) -> Result<f64, String> {
    let value = obj
        .get(field)
        .ok_or_else(|| format!("missing {field}"))?
        .as_f64()
        .ok_or_else(|| format!("{field} must be a number"))?;
    if !value.is_finite() || value.abs() > MAX_COORD {
        return Err(format!("{field} out of range"));
    }
    Ok(value)
}

fn integer_i32(obj: &Map<String, Value>, field: &str) -> Result<i32, String> {
    let value = obj
        .get(field)
        .ok_or_else(|| format!("missing {field}"))?
        .as_i64()
        .ok_or_else(|| format!("{field} must be an integer"))?;
    if value.abs() > MAX_COORD as i64 {
        return Err(format!("{field} out of range"));
    }
    i32::try_from(value).map_err(|_| format!("{field} out of range"))
}

fn check_keys(obj: &Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("unexpected argument: {key}"));
        }
    }
    Ok(())
}

fn element_json(element: &Element) -> Value {
    let mut obj = Map::new();
    obj.insert("id".to_owned(), json!(element.id.0));
    obj.insert("kind".to_owned(), json!(element.kind.to_string()));
    obj.insert(
        "rect".to_owned(),
        json!({
            "x": element.rect.x,
            "y": element.rect.y,
            "w": element.rect.w,
            "h": element.rect.h
        }),
    );
    obj.insert("score".to_owned(), json!(element.score));
    if let Some(text) = &element.text {
        obj.insert("text".to_owned(), json!(text));
    }
    if let Some(label) = &element.icon_label {
        obj.insert("icon_label".to_owned(), json!(label));
    }
    Value::Object(obj)
}

fn ok_result(structured: Value, text: Option<String>) -> Value {
    let text = text.unwrap_or_else(|| structured.to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": structured,
        "isError": false
    })
}

fn tool_error(message: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}
