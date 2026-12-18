use std::io::Write;
use std::path::PathBuf;

use lupa_mcp::{Client, MAX_BATCH_OPS, MAX_QUERY_BYTES, MAX_TEXT_BYTES, MAX_TIMEOUT_MS, bridge_stdio, content_text, socket_path};
use lupa_mind::{Action, ScrollDirection};
use serde_json::{Value, json};

const DEFAULT_WAIT_MS: u32 = 5_000;

const USAGE: &str = "usage: lupa [--socket PATH] <command>\n\ncommands:\n  serve\n  act [--window W] <script>\n  elements [--window W] [--json]\n  find [--window W] <query>\n  wait [--window W] [--timeout D] text <text> | text-gone <text> | region <x> <y> <w> <h>\n  windows\n  say <text>\n  stop\n  paths [key] [--json]\n  mcp\n";

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Act { window: u64, script: String },
    Elements { window: u64, json: bool },
    Find { window: u64, query: String },
    Wait { window: u64, condition: Value, timeout_ms: u32 },
    Windows,
    Say { text: String },
    Stop,
    Paths { key: Option<String>, json: bool },
    Mcp,
    Serve,
    Help,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Parsed {
    pub command: Command,
    pub socket: Option<PathBuf>,
}

pub fn parse_args(args: Vec<String>) -> Result<Parsed, String> {
    let mut rest = Vec::new();
    let mut socket = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--socket" {
            let value = args
                .get(index + 1)
                .ok_or_else(|| "--socket needs a path".to_owned())?;
            socket = Some(PathBuf::from(value));
            index += 2;
        } else if let Some(value) = arg.strip_prefix("--socket=") {
            if value.is_empty() {
                return Err("--socket needs a path".to_owned());
            }
            socket = Some(PathBuf::from(value));
            index += 1;
        } else {
            rest.push(arg.clone());
            index += 1;
        }
    }
    let Some(name) = rest.first() else {
        return Err("missing command (act, elements, find, wait, windows, say, stop, mcp)".to_owned());
    };
    let tail = &rest[1..];
    let command = match name.as_str() {
        "act" => {
            let opts = parse_common(tail, false, false)?;
            if opts.positional.len() != 1 {
                return Err("act needs one action script argument".to_owned());
            }
            let script = opts.positional[0].clone();
            parse_script(&script)?;
            Command::Act { window: opts.window, script }
        }
        "elements" => {
            let opts = parse_common(tail, false, true)?;
            if !opts.positional.is_empty() {
                return Err("elements takes no positional arguments".to_owned());
            }
            Command::Elements { window: opts.window, json: opts.json }
        }
        "find" => {
            let opts = parse_common(tail, false, false)?;
            if opts.positional.is_empty() {
                return Err("find needs a query".to_owned());
            }
            let query = opts.positional.join(" ");
            if query.trim().is_empty() {
                return Err("query must not be empty".to_owned());
            }
            if query.len() > MAX_QUERY_BYTES {
                return Err(format!("query exceeds {MAX_QUERY_BYTES} bytes"));
            }
            Command::Find { window: opts.window, query }
        }
        "wait" => {
            let opts = parse_common(tail, true, false)?;
            if opts.positional.len() < 2 {
                return Err("wait needs a condition: text <text>, text-gone <text>, or region <x> <y> <w> <h>".to_owned());
            }
            let kind = opts.positional[0].as_str();
            let args = &opts.positional[1..];
            let condition = match kind {
                "text" | "text-gone" => {
                    let text = args.join(" ");
                    if text.trim().is_empty() {
                        return Err("wait text must not be empty".to_owned());
                    }
                    if text.len() > MAX_QUERY_BYTES {
                        return Err(format!("wait text exceeds {MAX_QUERY_BYTES} bytes"));
                    }
                    let condition_kind = if kind == "text" { "text_appears" } else { "text_disappears" };
                    json!({ "kind": condition_kind, "text": text })
                }
                "region" => {
                    if args.len() != 4 {
                        return Err("wait region needs x y w h".to_owned());
                    }
                    let x = parse_int(&args[0], "x")?;
                    let y = parse_int(&args[1], "y")?;
                    let w = parse_int(&args[2], "w")?;
                    let h = parse_int(&args[3], "h")?;
                    if w <= 0 || h <= 0 {
                        return Err("wait region w and h must be positive".to_owned());
                    }
                    json!({ "kind": "region_changes", "rect": { "x": x, "y": y, "w": w, "h": h } })
                }
                other => return Err(format!("unknown wait condition: {other}")),
            };
            Command::Wait { window: opts.window, condition, timeout_ms: opts.timeout_ms }
        }
        "windows" => {
            if !tail.is_empty() {
                return Err("windows takes no arguments".to_owned());
            }
            Command::Windows
        }
        "say" => {
            let text = tail.join(" ");
            if text.trim().is_empty() {
                return Err("say needs text".to_owned());
            }
            if text.len() > MAX_TEXT_BYTES {
                return Err(format!("text exceeds {MAX_TEXT_BYTES} bytes"));
            }
            Command::Say { text }
        }
        "stop" => {
            if !tail.is_empty() {
                return Err("stop takes no arguments".to_owned());
            }
            Command::Stop
        }
        "paths" => {
            let mut json = false;
            let mut key = None;
            for arg in tail {
                if arg == "--json" {
                    json = true;
                } else if arg.starts_with('-') {
                    return Err(format!("unknown option: {arg}"));
                } else if key.is_some() {
                    return Err("paths takes at most one key".to_owned());
                } else {
                    key = Some(arg.clone());
                }
            }
            Command::Paths { key, json }
        }
        "mcp" => {
            if !tail.is_empty() {
                return Err("mcp takes no arguments".to_owned());
            }
            Command::Mcp
        }
        "serve" => {
            if !tail.is_empty() {
                return Err("serve takes no arguments".to_owned());
            }
            Command::Serve
        }
        "help" | "-h" | "--help" => Command::Help,
        other => return Err(format!("unknown command: {other}")),
    };
    Ok(Parsed { command, socket })
}

struct Opts {
    window: u64,
    timeout_ms: u32,
    json: bool,
    positional: Vec<String>,
}

fn parse_common(args: &[String], allow_timeout: bool, allow_json: bool) -> Result<Opts, String> {
    let mut window = 0u64;
    let mut timeout_ms = DEFAULT_WAIT_MS;
    let mut json = false;
    let mut positional = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if let Some(value) = arg.strip_prefix("--window=") {
            window = parse_window(value)?;
            index += 1;
        } else if arg == "--window" {
            let value = args.get(index + 1).ok_or_else(|| "--window needs a value".to_owned())?;
            window = parse_window(value)?;
            index += 2;
        } else if let Some(value) = arg.strip_prefix("--timeout=") {
            if !allow_timeout {
                return Err("--timeout is not valid here".to_owned());
            }
            timeout_ms = parse_duration_ms(value)?;
            index += 1;
        } else if arg == "--timeout" {
            if !allow_timeout {
                return Err("--timeout is not valid here".to_owned());
            }
            let value = args.get(index + 1).ok_or_else(|| "--timeout needs a duration".to_owned())?;
            timeout_ms = parse_duration_ms(value)?;
            index += 2;
        } else if arg == "--json" {
            if !allow_json {
                return Err("--json is not valid here".to_owned());
            }
            json = true;
            index += 1;
        } else if arg.starts_with("--") {
            return Err(format!("unknown option: {arg}"));
        } else {
            positional.push(arg.clone());
            index += 1;
        }
    }
    Ok(Opts { window, timeout_ms, json, positional })
}

fn parse_window(value: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .map_err(|_| format!("invalid window: {value:?}"))
}

fn parse_int(value: &str, name: &str) -> Result<i64, String> {
    value.parse::<i64>().map_err(|_| format!("invalid {name}: {value:?}"))
}

fn parse_duration_ms(value: &str) -> Result<u32, String> {
    let text = value.trim();
    if text.is_empty() {
        return Err("empty timeout".to_owned());
    }
    let (number, multiplier) = if let Some(number) = text.strip_suffix("ms") {
        (number, 1.0)
    } else if let Some(number) = text.strip_suffix('s') {
        (number, 1000.0)
    } else if let Some(number) = text.strip_suffix('m') {
        (number, 60_000.0)
    } else {
        (text, 1.0)
    };
    let number: f64 = number
        .parse()
        .map_err(|_| format!("invalid timeout: {value:?}"))?;
    if !number.is_finite() || number < 0.0 {
        return Err(format!("invalid timeout: {value:?}"));
    }
    let ms = number * multiplier;
    if ms.fract() != 0.0 || ms > f64::from(MAX_TIMEOUT_MS) {
        return Err(format!("timeout must be whole milliseconds up to {MAX_TIMEOUT_MS}ms"));
    }
    Ok(ms as u32)
}

fn split_script(script: &str) -> Result<Vec<&str>, String> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in script.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
        } else if ch == ';' {
            let part = script[start..index].trim();
            if !part.is_empty() {
                parts.push(part);
            }
            start = index + 1;
        }
    }
    if in_string {
        return Err("unterminated string".to_owned());
    }
    let tail = script[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    Ok(parts)
}

fn parse_script(script: &str) -> Result<Vec<Action>, String> {
    let parts = split_script(script)?;
    if parts.is_empty() {
        return Err("empty action script".to_owned());
    }
    parts
        .into_iter()
        .map(|part| Action::parse(part).map_err(|error| error.to_string()))
        .collect()
}

pub fn script_to_ops(script: &str, elements: &[Value]) -> Result<Vec<Value>, String> {
    let actions = parse_script(script)?;
    let mut ops = Vec::new();
    for action in actions {
        match action {
            Action::Click { element } => {
                let (x, y) = center(elements, element)?;
                ops.push(json!({ "op": "move", "x": x, "y": y, "preset": "balanced" }));
                ops.push(json!({ "op": "click", "button": "left" }));
            }
            Action::Type { element, text } => {
                let (x, y) = center(elements, element)?;
                ops.push(json!({ "op": "move", "x": x, "y": y, "preset": "balanced" }));
                ops.push(json!({ "op": "click", "button": "left" }));
                ops.push(json!({ "op": "type", "text": text }));
            }
            Action::Key { modifiers, key } => {
                let mut chord = modifiers.join("+");
                if !chord.is_empty() {
                    chord.push('+');
                }
                chord.push_str(&key);
                ops.push(json!({ "op": "key", "chord": chord }));
            }
            Action::Scroll { element, direction, amount } => {
                let (x, y) = center(elements, element)?;
                let amount = f64::from(amount);
                let (dx, dy) = match direction {
                    ScrollDirection::Up => (0.0, amount),
                    ScrollDirection::Down => (0.0, -amount),
                    ScrollDirection::Left => (-amount, 0.0),
                    ScrollDirection::Right => (amount, 0.0),
                };
                ops.push(json!({ "op": "move", "x": x, "y": y, "preset": "balanced" }));
                ops.push(json!({ "op": "scroll", "dx": dx, "dy": dy }));
            }
            Action::WaitText { .. } => {
                return Err("wait text is not an act op; use `lupa wait text`".to_owned());
            }
            Action::Delegate { .. } => return Err("delegate is not an act op".to_owned()),
            Action::Say { .. } => return Err("say is not an act op; use `lupa say`".to_owned()),
            Action::Point { .. } => return Err("point is not an act op".to_owned()),
            Action::Tool { .. } => return Err("tool is not an act op".to_owned()),
            Action::Open { .. } => return Err("open is not an act op".to_owned()),
            Action::Daemon { .. } => return Err("daemon requires an agent".to_owned()),
            Action::WatchClick { .. } | Action::WatchType { .. } => return Err("watch requires an agent".to_owned()),
            Action::Done => return Err("done is not an act op".to_owned()),
        }
    }
    if ops.is_empty() {
        return Err("empty action script".to_owned());
    }
    if ops.len() > MAX_BATCH_OPS {
        return Err(format!("too many ops (limit {MAX_BATCH_OPS})"));
    }
    Ok(ops)
}

fn center(elements: &[Value], id: u32) -> Result<(f64, f64), String> {
    let element = elements
        .iter()
        .find(|element| element.get("id").and_then(Value::as_u64) == Some(u64::from(id)))
        .ok_or_else(|| format!("unknown element #{id}"))?;
    let rect = element
        .get("rect")
        .ok_or_else(|| format!("element #{id} has no rect"))?;
    let x = rect.get("x").and_then(Value::as_f64).ok_or_else(|| "rect.x missing".to_owned())?;
    let y = rect.get("y").and_then(Value::as_f64).ok_or_else(|| "rect.y missing".to_owned())?;
    let w = rect.get("w").and_then(Value::as_f64).ok_or_else(|| "rect.w missing".to_owned())?;
    let h = rect.get("h").and_then(Value::as_f64).ok_or_else(|| "rect.h missing".to_owned())?;
    Ok((x + w / 2.0, y + h / 2.0))
}

fn io_error(error: std::io::Error) -> String {
    error.to_string()
}

fn emit_tool(out: &mut dyn Write, result: &Value) -> Result<(), String> {
    let text = content_text(result).ok_or_else(|| "tool result has no text content".to_owned())?;
    out.write_all(text.as_bytes()).map_err(io_error)?;
    if !text.ends_with('\n') {
        out.write_all(b"\n").map_err(io_error)?;
    }
    out.flush().map_err(io_error)
}

fn print_paths(key: Option<&str>, json: bool, out: &mut dyn Write) -> Result<(), String> {
    let entries = [
        ("data", lupa_core::paths::data()),
        ("models", lupa_core::paths::models()),
        ("cache", lupa_core::paths::cache()),
        ("memory", lupa_core::paths::memory()),
        ("eval", lupa_core::paths::eval()),
        ("train", lupa_core::paths::train()),
        ("runtime", lupa_core::paths::runtime()),
        ("llama_mtmd", lupa_core::paths::llama_mtmd()),
    ];
    if let Some(key) = key {
        let path = entries
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, path)| path)
            .ok_or_else(|| {
                let names: Vec<&str> = entries.iter().map(|(name, _)| *name).collect();
                format!("unknown path key: {key} (keys: {})", names.join(", "))
            })?;
        if json {
            let text = serde_json::to_string(&path.to_string_lossy()).map_err(|error| error.to_string())?;
            out.write_all(text.as_bytes()).map_err(io_error)?;
            out.write_all(b"\n").map_err(io_error)?;
        } else {
            writeln!(out, "{}", path.display()).map_err(io_error)?;
        }
        return out.flush().map_err(io_error);
    }
    if json {
        let map: serde_json::Map<String, Value> = entries
            .iter()
            .map(|(name, path)| ((*name).to_owned(), Value::String(path.to_string_lossy().into_owned())))
            .collect();
        let mut text = serde_json::to_string_pretty(&map).map_err(|error| error.to_string())?;
        text.push('\n');
        out.write_all(text.as_bytes()).map_err(io_error)?;
        return out.flush().map_err(io_error);
    }
    for (name, path) in entries {
        writeln!(out, "{name}\t{}", path.display()).map_err(io_error)?;
    }
    out.flush().map_err(io_error)
}

pub fn run(args: Vec<String>, out: &mut dyn Write) -> Result<(), String> {
    let Parsed { command, socket } = parse_args(args)?;
    if matches!(&command, Command::Help) {
        out.write_all(USAGE.as_bytes()).map_err(io_error)?;
        return out.flush().map_err(io_error);
    }
    if let Command::Paths { key, json } = &command {
        return print_paths(key.as_deref(), *json, out);
    }
    if matches!(&command, Command::Serve) {
        let mut config = lupa_app::Config::default();
        if let Some(path) = socket {
            config.mcp_socket = Some(path);
        }
        return lupa_app::run(config).map_err(|error| error.to_string());
    }
    let path = socket.unwrap_or_else(socket_path);
    if matches!(&command, Command::Mcp) {
        let stdin = std::io::stdin();
        let mut input = stdin.lock();
        return bridge_stdio(&path, &mut input, out)
            .map_err(|error| format!("mcp bridge: {error}"));
    }
    let mut client =
        Client::connect(&path).map_err(|error| format!("connect {}: {error}", path.display()))?;
    client.initialize("lupa-cli").map_err(|error| error.to_string())?;
    let result = match command {
        Command::Act { window, script } => {
            let elements_result = client
                .call_tool("lupa_elements", json!({ "window": window }))
                .map_err(|error| error.to_string())?;
            let elements = elements_result
                .get("structuredContent")
                .and_then(|value| value.get("elements"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let ops = script_to_ops(&script, &elements)?;
            client
                .call_tool("lupa_act", json!({ "window": window, "ops": ops }))
                .map_err(|error| error.to_string())?
        }
        Command::Elements { window, json } => {
            let result = client
                .call_tool("lupa_elements", json!({ "window": window }))
                .map_err(|error| error.to_string())?;
            if json {
                let structured = result
                    .get("structuredContent")
                    .ok_or_else(|| "tool result has no structuredContent".to_owned())?;
                let mut text = serde_json::to_string_pretty(structured).map_err(|error| error.to_string())?;
                text.push('\n');
                out.write_all(text.as_bytes()).map_err(io_error)?;
                out.flush().map_err(io_error)?;
                return Ok(());
            }
            result
        }
        Command::Find { window, query } => client
            .call_tool("lupa_find", json!({ "window": window, "query": query }))
            .map_err(|error| error.to_string())?,
        Command::Wait { window, condition, timeout_ms } => client
            .call_tool(
                "lupa_wait_for",
                json!({ "window": window, "condition": condition, "timeout_ms": timeout_ms }),
            )
            .map_err(|error| error.to_string())?,
        Command::Windows => client
            .call_tool("lupa_windows", json!({}))
            .map_err(|error| error.to_string())?,
        Command::Say { text } => client
            .call_tool("lupa_say", json!({ "text": text }))
            .map_err(|error| error.to_string())?,
        Command::Stop => client
            .call_tool("lupa_stop", json!({}))
            .map_err(|error| error.to_string())?,
        Command::Paths { .. } | Command::Mcp | Command::Serve | Command::Help => unreachable!(),
    };
    emit_tool(out, &result)
}
