use crate::rights::{Right, Rights};
use serde_json::{Value, json};

pub const UNKNOWN: &str = "not allowed from here";
pub const FORBIDDEN: &str = "this computer may not do that";

pub type Passed = (&'static str, &'static str, Value);

pub struct Call { pub name: &'static str, pub right: Right, shape: fn(&Value) -> Option<Passed> }

pub const CALLS: &[Call] = &[
    Call { name: "resources", right: Right::Resources, shape: |a| {
        let sort = a["sort"].as_str().filter(|s| ["cpu", "memory", "gpu", "disk"].contains(s))?;
        Some(("system", "resources", json!({"sort": sort, "query": a["query"].as_str().unwrap_or(""), "open": a["open"].as_u64().unwrap_or(0), "graphs": true})))
    } },
    Call { name: "end", right: Right::EndProcesses, shape: |a| Some(("system", "end", json!({"pid": a["pid"].as_u64()?, "started": a["started"].as_u64()?, "force": a["force"].as_bool()?}))) },
    Call { name: "power", right: Right::Power, shape: |a| Some(match a["do"].as_str()? {
        "lock" => ("lockscreen", "lock", json!({"lock": true})),
        "logout" => ("system", "logout", json!({"logout": true})),
        "sleep" => ("lockscreen", "turn", json!({"power": "suspend"})),
        "restart" => ("lockscreen", "turn", json!({"power": "reboot"})),
        "shutdown" => ("lockscreen", "turn", json!({"power": "poweroff"})),
        _ => return None,
    }) },
    Call { name: "hide", right: Right::Hide, shape: |a| Some(("remote", "hide", json!({"on": a["on"].as_bool()?, "width": a["width"].as_i64().unwrap_or(0), "height": a["height"].as_i64().unwrap_or(0)}))) },
    Call { name: "files", right: Right::ReadFiles, shape: |a| Some(("files", "list", json!({"path": a["path"].as_str()?, "hidden": a["hidden"] == true}))) },
    Call { name: "find", right: Right::ReadFiles, shape: |a| Some(("files", "search", json!({"query": a["query"].as_str()?, "limit": 100}))) },
    Call { name: "about", right: Right::ReadFiles, shape: |a| Some(("files", "info", json!({"path": a["path"].as_str()?}))) },
    Call { name: "change", right: Right::ChangeFiles, shape: |a| {
        let one = json!([a["path"].as_str()?]);
        Some(("files", "plan", match a["do"].as_str()? {
            "trash" => json!({"action": "trash", "paths": one}),
            "rename" => json!({"action": "rename", "paths": one, "name": a["name"].as_str()?}),
            _ => return None,
        }))
    } },
    Call { name: "apply", right: Right::ChangeFiles, shape: |a| Some(("files", "apply", json!({"plan": a["plan"].as_u64()?, "risk": if a["risky"] == true { "risky" } else { "undoable" }}))) },
    Call { name: "undo", right: Right::ChangeFiles, shape: |a| Some(("files", "undo", json!({"id": a["id"].as_u64().filter(|i| *i > 0)?}))) },
    Call { name: "shelf", right: Right::Lupa, shape: |a| {
        let tab = a["tab"].as_str().filter(|t| ["memory", "history", "jobs"].contains(t))?;
        Some(("lupa", "shelf", match a["query"].as_str() { Some(q) => json!({"tab": tab, "query": q}), None => json!({"tab": tab}) }))
    } },
    Call { name: "jobDrop", right: Right::Lupa, shape: |a| Some(("lupa", "jobDrop", json!({"id": a["id"].as_i64()?}))) },
    Call { name: "usage", right: Right::Lupa, shape: |a| Some(("lupa", "usage", json!({"days": a["days"].as_i64()?}))) },
    Call { name: "plan", right: Right::Answer, shape: |a| a["do"].as_str().filter(|d| ["in", "out"].contains(d)).map(|d| ("lupa", "plan", json!({"do": d}))) },
    Call { name: "pin", right: Right::Lupa, shape: |a| Some(("memory", "pin", json!({"id": a["id"].as_u64()?, "pinned": a["pinned"].as_bool()?}))) },
    Call { name: "correct", right: Right::Lupa, shape: |a| Some(("memory", "correct", json!({"id": a["id"].as_u64()?, "text": a["text"].as_str().filter(|t| !t.trim().is_empty())?}))) },
    Call { name: "forget", right: Right::Lupa, shape: |a| Some(("memory", "forget", json!({"ids": [a["id"].as_u64()?]}))) },
];

type Shape = fn(&Value) -> Option<Value>;

const OWN: &[(&str, &str, Shape)] = &[
    ("remote.status", "status", |_| Some(json!({}))),
    ("remote.alerts", "alerts", |_| Some(json!({}))),
    ("remote.devices", "devices", |_| Some(json!({}))),
    ("remote.log", "log", |_| Some(json!({}))),
    ("remote.link", "link", |_| Some(json!({}))),
    ("remote.set", "set", |a| match (a["on"].as_bool(), a["relay"].as_str()) { (Some(on), _) => Some(json!({"on": on})), (_, Some(r)) => Some(json!({"relay": r.trim()})), _ => None }),
    ("remote.remove", "remove", |a| Some(json!({"id": a["id"].as_str()?}))),
    ("remote.rights", "rights", |a| Some(json!({"id": a["id"].as_str()?, "rights": a["rights"].as_array().filter(|r| !r.is_empty() && r.iter().all(Value::is_string))?}))),
];

pub fn own(c: &Value) -> Option<Passed> { OWN.iter().find(|o| c["name"] == o.0).and_then(|o| Some(("remote", o.1, (o.2)(&c["args"])?))) }

pub fn call(c: &Value, rights: Rights) -> Result<Passed, &'static str> {
    let known = CALLS.iter().find(|k| c["name"] == k.name).ok_or(UNKNOWN)?;
    if !rights.has(known.right) { return Err(FORBIDDEN) }
    (known.shape)(&c["args"]).ok_or(UNKNOWN)
}

pub fn order(v: &Value, rights: Rights) -> Result<Value, &'static str> {
    let order = shaped(v, rights.has(Right::Answer)).ok_or(UNKNOWN)?;
    let answers = order.get("confirm").or(order.get("key")).is_none() || rights.has(Right::Answer);
    if rights.has(Right::Lupa) && answers { Ok(order) } else { Err(FORBIDDEN) }
}

fn shaped(v: &Value, answers: bool) -> Option<Value> {
    if let Some(a) = v.get("ask") {
        let text = a["text"].as_str().map(str::trim).filter(|t| !t.is_empty())?;
        let from = if a["from"] == "voice" { "voice" } else { "shell" };
        return Some(json!({"ask": {"text": text, "from": from, "local": a["local"] == true, "answers": answers}}));
    }
    if let Some(c) = v.get("confirm") {
        return Some(json!({"confirm": {"id": c["id"].as_u64()?, "yes": c["yes"].as_bool()?, "text": c["text"].as_str().unwrap_or("")}}));
    }
    if let Some(m) = v.get("load") { return (m.is_null() || m.is_string()).then(|| json!({"load": m})) }
    if let Some(m) = v.get("model") { return Some(json!({"model": m.as_str()?})) }
    if let Some(k) = v.get("key") { return (k["key"].is_null() || k["key"].is_string()).then_some(json!({"key": {"id": k["id"].as_str()?, "key": k["key"]}})) }
    if let Some(s) = v.get("resume") { return Some(json!({"resume": s.as_str()?})) }
    ["stop", "new", "logins", "chats"].into_iter().find(|k| v[*k] == true).map(|k| json!({k: true}))
}
