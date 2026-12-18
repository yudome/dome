use lupa_eyes::a11y::{
    A11yEvent, A11yEventKind, A11yNode, A11yReader, A11ySnapshot, A11yTarget, WindowQuery,
};
use serde_json::{Value, json};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

fn timeout() -> Duration {
    std::env::var("A11Y_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(lupa_eyes::a11y::DEFAULT_TIMEOUT, Duration::from_millis)
}

fn hypr_clients() -> Vec<Value> {
    let output = std::process::Command::new("hyprctl")
        .args(["clients", "-j"])
        .output()
        .ok();
    let Some(output) = output else {
        return Vec::new();
    };
    serde_json::from_slice::<Vec<Value>>(&output.stdout).unwrap_or_default()
}

fn parse_window(value: &Value) -> Option<u64> {
    let address = value.get("address")?.as_str()?;
    let hex = address.strip_prefix("0x").unwrap_or(address);
    u64::from_str_radix(hex, 16).ok()
}

fn query_of(client: &Value) -> Option<(u64, WindowQuery)> {
    let window = parse_window(client)?;
    let pid = client.get("pid")?.as_u64()? as u32;
    let title = client
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut query = WindowQuery::new(window, pid, title);
    if let (Some(at), Some(size)) = (
        client.get("at").and_then(Value::as_array),
        client.get("size").and_then(Value::as_array),
    ) && at.len() == 2
        && size.len() == 2
    {
        let ox = at[0].as_i64().unwrap_or(0) as i32;
        let oy = at[1].as_i64().unwrap_or(0) as i32;
        let w = size[0].as_u64().unwrap_or(0) as u32;
        let h = size[1].as_u64().unwrap_or(0) as u32;
        query = query.with_bounds((ox, oy), (w, h));
    }
    Some((window, query))
}

fn resolve_window(arg: &str) -> Option<Value> {
    let clients = hypr_clients();
    if let Ok(key) = u64::from_str_radix(arg.strip_prefix("0x").unwrap_or(arg), 16)
        && let Some(client) = clients.iter().find(|c| parse_window(c) == Some(key))
    {
        return Some(client.clone());
    }
    if let Ok(pid) = arg.parse::<u64>() {
        let matching: Vec<&Value> = clients
            .iter()
            .filter(|c| c.get("pid").and_then(Value::as_u64) == Some(pid))
            .collect();
        if matching.len() == 1 {
            return Some(matching[0].clone());
        }
        if let Some(first) = matching.first() {
            return Some((*first).clone());
        }
    }
    clients
        .iter()
        .find(|c| {
            c.get("title")
                .and_then(Value::as_str)
                .is_some_and(|t| t.contains(arg))
        })
        .cloned()
}

fn target_json(target: &A11yTarget) -> Value {
    json!({"bus": target.bus, "path": target.path})
}

fn node_json(node: &A11yNode) -> Value {
    json!({
        "target": target_json(&node.target),
        "parent": node.parent.as_ref().map(target_json),
        "role": node.role,
        "kind": node.kind.to_string(),
        "name": node.name,
        "description": node.description,
        "states": node.states,
        "interfaces": node.interfaces,
        "rect": [node.rect.x, node.rect.y, node.rect.w, node.rect.h],
        "text": node.text,
        "label": node.label(),
    })
}

fn snapshot_json(snap: &A11ySnapshot, elapsed_ms: f64) -> Value {
    json!({
        "window": snap.window,
        "app": snap.app.as_ref().map(target_json),
        "coverage": snap.coverage.to_string(),
        "source": snap.source().to_string(),
        "ms": elapsed_ms,
        "count": snap.nodes.len(),
        "usable": snap.usable_nodes().len(),
        "bogus": snap.bogus.iter().map(|r| json!({
            "target": target_json(&r.target),
            "rect": [r.rect.x, r.rect.y, r.rect.w, r.rect.h],
            "issue": r.issue.to_string(),
        })).collect::<Vec<_>>(),
        "nodes": snap.nodes.iter().map(node_json).collect::<Vec<_>>(),
    })
}

fn event_json(event: &A11yEvent) -> Value {
    let kind = match &event.kind {
        A11yEventKind::NameChanged(name) => json!({"type": "name-changed", "name": name}),
        A11yEventKind::ChildrenChanged {
            operation,
            index,
            child,
        } => json!({
            "type": "children-changed",
            "operation": operation,
            "index": index,
            "child": child.as_ref().map(target_json),
        }),
        A11yEventKind::StateChanged { state, enabled } => json!({
            "type": "state-changed",
            "state": state,
            "enabled": enabled,
        }),
        A11yEventKind::BoundsChanged => json!({"type": "bounds-changed"}),
        A11yEventKind::Focus => json!({"type": "focus"}),
    };
    json!({"target": target_json(&event.target), "kind": kind})
}

fn find_node<'a>(snap: &'a A11ySnapshot, needle: &str) -> Option<&'a A11yNode> {
    snap.nodes.iter().find(|node| {
        node.name == needle
            || node.target.path == needle
            || node.label().as_deref().is_some_and(|label| label == needle)
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("list");
    match command {
        "list" => {
            let list: Vec<Value> = hypr_clients()
                .iter()
                .filter_map(|c| {
                    let window = parse_window(c)?;
                    Some(json!({
                        "window": window,
                        "address": c.get("address"),
                        "pid": c.get("pid"),
                        "title": c.get("title"),
                        "class": c.get("class"),
                        "at": c.get("at"),
                        "size": c.get("size"),
                        "mapped": c.get("mapped"),
                        "hidden": c.get("hidden"),
                    }))
                })
                .collect();
            println!("{}", json!({"windows": list}));
        }
        "snapshot" => {
            let Some(arg) = args.get(1) else {
                eprintln!("usage: snapshot <window|pid>");
                std::process::exit(2);
            };
            let Some(client) = resolve_window(arg) else {
                eprintln!("window not found");
                std::process::exit(1);
            };
            let Some((_, query)) = query_of(&client) else {
                eprintln!("bad client");
                std::process::exit(1);
            };
            let reader = match A11yReader::new(timeout()) {
                Ok(reader) => reader,
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            };
            let start = Instant::now();
            match reader.snapshot(&query) {
                Ok(snap) => {
                    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
                    println!("{}", snapshot_json(&snap, elapsed));
                }
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            }
        }
        "activate" | "set-text" => {
            let Some(arg) = args.get(1) else {
                eprintln!("usage: {command} <window|pid> <node> [text]");
                std::process::exit(2);
            };
            let Some(client) = resolve_window(arg) else {
                eprintln!("window not found");
                std::process::exit(1);
            };
            let Some((_, query)) = query_of(&client) else {
                eprintln!("bad client");
                std::process::exit(1);
            };
            let Some(needle) = args.get(2) else {
                eprintln!("missing node");
                std::process::exit(2);
            };
            let reader = match A11yReader::new(timeout()) {
                Ok(reader) => reader,
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            };
            let snap = match reader.snapshot(&query) {
                Ok(snap) => snap,
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            };
            let Some(node) = find_node(&snap, needle) else {
                eprintln!("node not found: {needle}");
                std::process::exit(1);
            };
            let start = Instant::now();
            let at_before = now_ms();
            if command == "activate" {
                match reader.activate(&node.target) {
                    Ok(action) => println!(
                        "{}",
                        json!({
                            "action": action,
                            "name": node.name,
                            "role": node.role,
                            "ms": start.elapsed().as_secs_f64() * 1000.0,
                            "at_before": at_before,
                            "at_after": now_ms(),
                        })
                    ),
                    Err(error) => {
                        eprintln!("{error}");
                        std::process::exit(1);
                    }
                }
            } else {
                let Some(text) = args.get(3) else {
                    eprintln!("missing text");
                    std::process::exit(2);
                };
                match reader.set_text(&node.target, text) {
                    Ok(ok) => println!(
                        "{}",
                        json!({
                            "ok": ok,
                            "name": node.name,
                            "role": node.role,
                            "ms": start.elapsed().as_secs_f64() * 1000.0,
                            "at_before": at_before,
                            "at_after": now_ms(),
                        })
                    ),
                    Err(error) => {
                        eprintln!("{error}");
                        std::process::exit(1);
                    }
                }
            }
        }
        "watch" => {
            let Some(arg) = args.get(1) else {
                eprintln!("usage: watch <window|pid> [ms]");
                std::process::exit(2);
            };
            let Some(client) = resolve_window(arg) else {
                eprintln!("window not found");
                std::process::exit(1);
            };
            let Some((_, query)) = query_of(&client) else {
                eprintln!("bad client");
                std::process::exit(1);
            };
            let duration = args
                .get(2)
                .and_then(|v| v.parse::<u64>().ok())
                .map(Duration::from_millis)
                .unwrap_or(Duration::from_millis(5000));
            let reader = match A11yReader::new(timeout()) {
                Ok(reader) => reader,
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            };
            let start = Instant::now();
            let mut snapshot = match reader.snapshot(&query) {
                Ok(snap) => snap,
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            };
            println!(
                "{}",
                json!({
                    "ready": true,
                    "at": now_ms(),
                    "ms": start.elapsed().as_secs_f64() * 1000.0,
                    "snapshot": snapshot_json(&snapshot, 0.0),
                })
            );
            loop {
                let elapsed = start.elapsed();
                if elapsed >= duration {
                    break;
                }
                let remaining = duration - elapsed;
                match reader.wait_update(&query, &mut snapshot, remaining) {
                    Ok(Some(event)) => println!(
                        "{}",
                        json!({
                            "at": now_ms(),
                            "event_ms": start.elapsed().as_secs_f64() * 1000.0,
                            "event": event_json(&event),
                            "coverage": snapshot.coverage.to_string(),
                            "count": snapshot.nodes.len(),
                            "usable": snapshot.usable_nodes().len(),
                        })
                    ),
                    Ok(None) => break,
                    Err(error) => {
                        eprintln!("{error}");
                        break;
                    }
                }
            }
        }
        "bench" => {
            let Some(arg) = args.get(1) else {
                eprintln!("usage: bench <window|pid> [n]");
                std::process::exit(2);
            };
            let Some(client) = resolve_window(arg) else {
                eprintln!("window not found");
                std::process::exit(1);
            };
            let Some((_, query)) = query_of(&client) else {
                eprintln!("bad client");
                std::process::exit(1);
            };
            let n = args
                .get(2)
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(5);
            let reader = match A11yReader::new(timeout()) {
                Ok(reader) => reader,
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            };
            let mut times = Vec::new();
            let mut coverage = String::new();
            let mut count = 0usize;
            for _ in 0..n {
                let start = Instant::now();
                match reader.snapshot(&query) {
                    Ok(snap) => {
                        times.push(start.elapsed().as_secs_f64() * 1000.0);
                        coverage = snap.coverage.to_string();
                        count = snap.nodes.len();
                    }
                    Err(error) => {
                        eprintln!("{error}");
                        std::process::exit(1);
                    }
                }
            }
            let min = times.iter().copied().fold(f64::INFINITY, f64::min);
            let max = times.iter().copied().fold(0.0_f64, f64::max);
            let avg = times.iter().sum::<f64>() / times.len() as f64;
            println!(
                "{}",
                json!({
                    "times": times,
                    "min_ms": min,
                    "avg_ms": avg,
                    "max_ms": max,
                    "coverage": coverage,
                    "count": count,
                })
            );
        }
        _ => {
            eprintln!("commands: list | snapshot | activate | set-text | watch | bench");
            std::process::exit(2);
        }
    }
}
