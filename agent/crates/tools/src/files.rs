use crate::daemon::{Done, perform};
use dome_agent::DENIED;
use dome_core::{Ctx, DynTool, Out, Result, Run, Spec, Tier, clip};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{path::PathBuf, sync::Arc};
use yudae_client::{Client, Reply};

pub const THERE: &str = "that folder is already there";
const LOOK: &[&str] = &["search", "recent", "list", "info", "read", "watch", "trashed"];
const CHANGE: &[&str] = &["move", "copy", "rename", "duplicate", "folder", "file", "edit", "merge", "trash", "delete", "restore", "archive", "extract"];

#[derive(Clone, Deserialize)]
struct Args { r#do: String, #[serde(default)] preview: bool, #[serde(flatten)] rest: Map<String, Value> }

pub struct Files(Arc<Client>);

impl Files { pub fn new(sock: PathBuf) -> Self { Files(Arc::new(Client::new(sock))) } }

impl DynTool for Files {
    fn spec(&self) -> Spec {
        let all: Vec<&str> = LOOK.iter().chain(CHANGE).copied().collect();
        Spec {
            name: "files".into(),
            desc: "Nothing is overwritten; undo works. To delete use trash; delete is final, only when asked for good; preview=true only shows. search uses query; watch uses paths[0]; rename uses name; file makes a new one from to and text; edit swaps every find for text in all paths at once, the user must say yes; read with find gives only the lines that have it and counts them; restore takes from trashed; archive needs a .tar.* name in to.".into(),
            schema: json!({"type":"object","required":["do"],"properties":{
                "do":{"enum":all},
                "paths":{"type":"array","items":{"type":"string"},"description":"May end in a glob: $DOWNLOAD/*.pdf"},
                "to":{"type":"string"},"name":{"type":"string"},"text":{"type":"string"},"find":{"type":"string"},"query":{"type":"string"},"limit":{"type":"integer"},"seconds":{"type":"integer"},
                "preview":{"type":"boolean"}}}),
        }
    }

    fn reads(&self, args: &Value) -> bool { args["preview"] == true || args["do"].as_str().is_some_and(|d| LOOK.contains(&d)) }

    fn prepare(&self, args: Value, cx: &Ctx) -> Result<(Tier, String, Run)> {
        let a: Args = serde_json::from_value(args).map_err(|e| anyhow::anyhow!("bad args: {e}"))?;
        anyhow::ensure!(LOOK.contains(&a.r#do.as_str()) || CHANGE.contains(&a.r#do.as_str()), "no file action {}", a.r#do);
        let (say, client, cx) = (format!("files {}", a.r#do), self.0.clone(), cx.clone());
        Ok((Tier::Auto, say, Box::pin(async move { run(&client, &cx, a).await })))
    }
}

pub struct Organize(Arc<Client>);
impl Organize { pub fn new(sock: PathBuf) -> Self { Organize(Arc::new(Client::new(sock))) } }

impl DynTool for Organize {
    fn spec(&self) -> Spec {
        let list = json!({"type":"array","items":{"type":"string"}});
        Spec {
            name: "organize".into(),
            desc: "Sort the files of one folder into subfolders, by rules (a word or glob in the name, and the subfolder) or by; preview=true only shows. by project: into the folders in to whose name they mention.".into(),
            schema: json!({"type":"object","required":["paths"],"properties":{"paths":list,"to":{"type":"string"},"by":{"enum":["kind","extension","month","project"]},"except":list,
                "rules":{"type":"array","items":{"type":"object","properties":{"match":{"type":"string"},"to":{"type":"string"}}}},"preview":{"type":"boolean"}}}),
        }
    }
    fn reads(&self, args: &Value) -> bool { args["preview"] == true }
    fn prepare(&self, mut args: Value, cx: &Ctx) -> Result<(Tier, String, Run)> {
        args.as_object_mut().ok_or_else(|| anyhow::anyhow!("bad args"))?.insert("do".into(), "organize".into());
        let a: Args = serde_json::from_value(args).map_err(|e| anyhow::anyhow!("bad args: {e}"))?;
        let (client, cx) = (self.0.clone(), cx.clone());
        Ok((Tier::Auto, "organizing".into(), Box::pin(async move { run(&client, &cx, a).await })))
    }
}

pub struct Undo(Arc<Client>);
impl Undo { pub fn new(sock: PathBuf) -> Self { Undo(Arc::new(Client::new(sock))) } }

impl DynTool for Undo {
    fn spec(&self) -> Spec { Spec { name: "undo".into(), desc: "Take back every file change of the last request that made any, all in one call.".into(), schema: json!({"type":"object","properties":{}}) } }
    fn prepare(&self, _: Value, cx: &Ctx) -> Result<(Tier, String, Run)> {
        let (client, cx) = (self.0.clone(), cx.clone());
        Ok((Tier::Auto, "undoing".into(), Box::pin(async move { Ok(match value(&client, &cx, "files.undo", json!({}), None).await.map_err(foreign)? { Some(v) => outcome("undid", &v), None => DENIED.into() }.into()) })))
    }
}

fn crowd(e: anyhow::Error) -> anyhow::Error {
    if e.to_string().ends_with("TooManyItems") { anyhow::anyhow!("nothing was done: that is more than 2000 items at once. Name the folder itself to take it whole, or go in parts by pattern, such as a* then b*") } else { e }
}

fn foreign(e: anyhow::Error) -> anyhow::Error {
    if e.to_string().ends_with("NotFromLupa") { anyhow::anyhow!("the last file change was not made by Lupa, so it was left alone") } else { e }
}

pub fn full(cx: &Ctx, s: &str) -> String {
    let s = ['"', '\''].iter().find_map(|q| s.strip_prefix(*q)?.strip_suffix(*q)).unwrap_or(s);
    if s.starts_with(['/', '~', '$']) { s.into() } else { cx.cwd.join(s).display().to_string() }
}

async fn value(client: &Client, cx: &Ctx, action: &str, args: Value, ask: Option<String>) -> Result<Option<Value>> {
    match perform(client, cx, action, args, ask).await? {
        Done::Denied => Ok(None),
        Done::Reply(Reply::Value(v)) => Ok(Some(v)),
        Done::Reply(Reply::Acknowledged) => anyhow::bail!("{action} gave no result"),
    }
}

async fn run(client: &Client, cx: &Ctx, a: Args) -> Result<Out> {
    let mut m = a.rest;
    if let Some(ps) = m.get_mut("paths").and_then(Value::as_array_mut) {
        for p in ps { if let Some(s) = p.as_str() { *p = full(cx, s).into() } }
    }
    if let Some(s) = m.get("to").and_then(Value::as_str) { let s = full(cx, s); m.insert("to".into(), s.into()); }
    if ["folder", "file"].contains(&a.r#do.as_str()) && !m.contains_key("to") && let Some(Value::Array(ps)) = m.get("paths") {
        anyhow::ensure!(ps.len() == 1, "{} makes one at a time, its path goes in to", a.r#do);
        let to = ps[0].clone();
        m.remove("paths");
        m.insert("to".into(), to);
    }
    anyhow::ensure!(a.r#do != "file" || !m.contains_key("paths"), "nothing was made: the path of a new file goes in to, its words in text");
    if a.r#do == "folder" && let Some(Value::String(name)) = m.remove("name") && let Some(to) = m.get("to").and_then(Value::as_str) {
        let to = std::path::Path::new(to);
        if !to.ends_with(&name) { let to = to.join(name).display().to_string(); m.insert("to".into(), to.into()); }
    }
    let many: Vec<String> = m.get("paths").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(|p| match p.rsplit_once('/') { Some((dir, name)) if name.contains(['*', '?']) => dir.into(), _ => p.into() }).collect();
    if ["list", "info", "read"].contains(&a.r#do.as_str()) && !many.is_empty() {
        let mut out = vec![];
        for p in &many {
            let mut args = json!({"path": p});
            if a.r#do == "read" && let Some(f) = m.get("find") { args["find"] = f.clone() }
            let v = value(client, cx, &format!("files.{}", a.r#do), args, None).await;
            let text = match v { Ok(v) => look(cx, &a.r#do, &v.unwrap_or_default()), Err(e) if many.len() > 1 => e.to_string(), Err(e) => return Err(e) };
            out.push(if many.len() > 1 { format!("{p}:\n{text}") } else { text });
        }
        let most = if a.r#do == "read" { 400 } else { 80 };
        return Ok(clip(&out.join("\n"), most).into())
    }
    let first = m.get("paths").and_then(|p| p[0].as_str()).map(String::from).unwrap_or_else(|| cx.cwd.display().to_string());
    let args = match a.r#do.as_str() {
        "search" | "recent" => { m.retain(|k, _| k == "query" || k == "limit"); Value::Object(m.clone()) }
        "list" | "info" | "read" => json!({"path": first}),
        "watch" => json!({"path": first, "seconds": m.get("seconds").and_then(Value::as_i64).unwrap_or(5).clamp(1, 60)}),
        "trashed" => json!({}),
        _ => {
            m.retain(|k, _| ["paths", "to", "name", "text", "find", "by", "rules", "except"].contains(&k.as_str()));
            m.insert("action".into(), a.r#do.clone().into());
            return change(client, cx, &a.r#do, Value::Object(m), a.preview).await;
        }
    };
    let v = value(client, cx, &format!("files.{}", a.r#do), args, None).await?.unwrap_or_default();
    Ok(clip(&look(cx, &a.r#do, &v), 80).into())
}

fn look(cx: &Ctx, what: &str, v: &Value) -> String {
    let lines = |items: &Value, f: &dyn Fn(&Value) -> String| {
        let s = items.as_array().map(|a| a.iter().map(f).collect::<Vec<_>>().join("\n")).unwrap_or_default();
        if s.is_empty() { "none".into() } else { s }
    };
    let short = |v: &Value| crate::rel(cx, std::path::Path::new(v.as_str().unwrap_or("")));
    match what {
        "search" => lines(&v["paths"], &short),
        "recent" => lines(&v["items"], &|i| short(&i["path"])),
        "list" => lines(&v["items"], &|i| format!("{}{}", i["name"].as_str().unwrap_or(""), if i["kind"] == "folder" { "/" } else { "" })),
        "read" => {
            let text = dome_memory::redact(v["text"].as_str().unwrap_or(""));
            let text = match v["found"].as_u64() { Some(n) => format!("{n} line{} with it\n{text}", if n == 1 { "" } else { "s" }), None => text };
            match v["more"].as_u64() { Some(n) if n > 0 => format!("{text}\n({n} more lines are not shown, open the file for them)"), _ if text.is_empty() => "the file is empty".into(), _ => text }
        }
        "watch" => match v["changed"].as_array() { Some(c) if !c.is_empty() => format!("changed: {}", c.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")), _ => "nothing changed during the wait; an earlier change is not shown".into() },
        "trashed" => lines(&v["items"], &|i| format!("{} was {} ({})", i["file"].as_str().unwrap_or(""), short(&i["path"]), i["deleted"].as_str().unwrap_or(""))),
        _ => v.to_string(),
    }
}

async fn change(client: &Client, cx: &Ctx, what: &str, args: Value, preview: bool) -> Result<Out> {
    let swap = (args["find"].as_str().unwrap_or("").to_string(), args["text"].as_str().unwrap_or("").to_string());
    let Some(plan) = value(client, cx, "files.plan", args, None).await.map_err(crowd)? else { return Ok(DENIED.into()) };
    let shown = describe(cx, what, &plan);
    if preview || (plan["items"] == 0 && plan["first"].as_array().is_none_or(Vec::is_empty)) {
        anyhow::ensure!(preview || what == "folder", "{shown}");
        return Ok(shown.into())
    }
    let done = value(client, cx, "files.apply", json!({"plan": plan["plan"], "risk": plan["risk"]}), Some(if what == "edit" { swaps(cx, &swap.0, &swap.1, &plan) } else if what == "delete" { format!("{shown}? This cannot be undone.") } else { format!("{shown}?") })).await?;
    let Some(done) = done else { return Ok(DENIED.into()) };
    let left = if plan["skipped"].as_u64().unwrap_or(0) > 0 { format!("; {}", reasons("skipped", &plan)) } else { String::new() };
    let text = format!("{}{left}", outcome(&format!("{what}:"), &done));
    let (went, failed) = (done["done"].as_u64().unwrap_or(0), done["failed"].as_u64().unwrap_or(0));
    anyhow::ensure!(went > 0, "{text}");
    Ok(if failed == 0 && done["left"].as_u64().unwrap_or(0) == 0 { Out::sure(text) } else { Out::doubtful(text) })
}

fn swaps(cx: &Ctx, find: &str, text: &str, plan: &Value) -> String {
    let show = |s: &str| if s.chars().count() > 300 { format!("{:?}… ({} characters)", s.chars().take(300).collect::<String>(), s.chars().count()) } else { format!("{s:?}") };
    let n = plan["items"].as_u64().unwrap_or(0) as usize;
    let some: Vec<_> = plan["first"].as_array().into_iter().flatten().take(5).map(|f| crate::rel(cx, std::path::Path::new(f["from"].as_str().unwrap_or("")))).collect();
    let more = if n > some.len() { format!(" and {} more", n - some.len()) } else { String::new() };
    format!("Change {} to {} in {n} file{}: {}{more}?", show(find), show(text), if n == 1 { "" } else { "s" }, some.join(", "))
}

fn describe(cx: &Ctx, what: &str, plan: &Value) -> String {
    let n = plan["items"].as_u64().unwrap_or(0);
    let to: Vec<_> = plan["folders"].as_array().into_iter().flatten().take(12)
        .map(|f| format!("{} {}", crate::rel(cx, std::path::Path::new(f["to"].as_str().unwrap_or(""))), f["count"])).collect();
    let some: Vec<_> = plan["first"].as_array().into_iter().flatten().take(3)
        .map(|f| f["from"].as_str().filter(|s| !s.is_empty()).or(f["to"].as_str()).unwrap_or("")).map(|s| crate::rel(cx, std::path::Path::new(s))).collect();
    let mut s = if n == 0 && some.is_empty() { if what == "folder" { format!("{THERE}, nothing was made; to is the whole path of the new one") } else { format!("nothing to {what}") } } else if what == "delete" { format!("delete {n} for good ({}{})", some.join(", "), if n as usize > some.len() { ", …" } else { "" }) } else { format!("{what} {n} into {} (such as {})", to.join(", "), some.join(", ")) };
    if plan["skipped"].as_u64().unwrap_or(0) > 0 { s += &format!("; {}", reasons("skipped", plan)) }
    s
}

fn reasons(key: &str, v: &Value) -> String {
    let why: Vec<_> = v["why"].as_array().into_iter().flatten().take(5)
        .map(|w| format!("{} ({})", std::path::Path::new(w["path"].as_str().unwrap_or("")).file_name().unwrap_or_default().to_string_lossy(), w["why"].as_str().unwrap_or(""))).collect();
    format!("{key} {}: {}", v[key], why.join(", "))
}

fn outcome(what: &str, v: &Value) -> String {
    let mut s = if what == "undid" { format!("undid {} change{}", v["done"], if v["done"] == 1 { "" } else { "s" }) } else { format!("{what} {} done", v["done"]) };
    if what == "trash:" && v["done"].as_u64().unwrap_or(0) > 0 { s += ", now in the trash, where it can be restored" }
    if v["left"].as_u64().unwrap_or(0) > 0 { s += &format!(", stopped with {} left", v["left"]) }
    if v["failed"].as_u64().unwrap_or(0) > 0 { format!("{s}, {}", reasons("failed", v)) } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, net::UnixListener};

    fn daemon(sock: &std::path::Path) -> Arc<Mutex<Vec<Value>>> {
        let (l, seen) = (UnixListener::bind(sock).unwrap(), Arc::new(Mutex::new(vec![])));
        let log = seen.clone();
        tokio::spawn(async move { loop {
            let (r, mut w) = l.accept().await.unwrap().0.into_split();
            let mut line = String::new();
            BufReader::new(r).read_line(&mut line).await.unwrap();
            let call = serde_json::from_str::<Value>(&line).unwrap()["call"].clone();
            let entry = |n: &str, args: Value, s: &str, r: bool| json!({"name":n,"summary":n,"args":args,"safety":s,"hidden":false,"reads":r});
            let out = match (call["target"].as_str().unwrap(), call["method"].as_str().unwrap()) {
                ("daemon", _) => json!([entry("files.read", json!({"path":"string"}), "safe", true), entry("files.plan", json!({"action":"string","paths":"array?","to":"string?"}), "safe", true),
                    entry("files.apply", json!({"plan":"integer","risk":"string:undoable=safe|risky=confirm"}), "confirm", false)]),
                ("actions", _) => json!({"target":"host","generation":5,"confirm":call["args"]["args"]["risk"] == "risky","reads":call["args"]["method"] != "apply","blocked":if call["args"]["args"]["plan"] == 0 { "Locked" } else { "" }}),
                (_, "read") => json!({"text":"Lunch at one.\npassword: hunter2\n","more":3}),
                (_, "plan") => { let risky = call["args"]["to"] == "/mnt/x" || call["args"]["action"] == "delete";
                    json!({"plan":9,"risk":if risky { "risky" } else { "undoable" },"items":2,"folders":[{"to":"/mnt/x","count":2}],"first":[{"from":"/a/b.pdf","to":"/mnt/x/b.pdf"}],
                        "skipped":1,"why":[{"path":"/a/c.pdf","why":"AlreadyExists"}]}) }
                _ => json!({"undo":4,"done":1,"failed":1,"why":[{"path":"/a/d.pdf","why":"TargetChanged"}]}),
            };
            log.lock().unwrap().push(call);
            w.write_all(format!("{}\n", json!({"ok":true,"result":out})).as_bytes()).await.unwrap();
        }});
        seen
    }

    #[tokio::test]
    async fn an_edit_asks_with_both_texts_and_the_files() {
        let plan = json!({"items": 7, "first": [{"from": "/a/n0.txt"}, {"from": "/a/n1.txt"}]});
        assert_eq!(swaps(&crate::testing::cx("swaps"), "blue\nroom", "green", &plan), "Change \"blue\\nroom\" to \"green\" in 7 files: /a/n0.txt, /a/n1.txt and 5 more?");
        assert!(swaps(&crate::testing::cx("swaps"), &"x".repeat(900), "", &plan).contains("(900 characters)"));
    }

    #[test]
    fn an_undo_tells_what_was_left_and_what_was_not_hers() {
        assert_eq!(outcome("undid", &json!({"done":2,"left":1,"failed":0})), "undid 2 changes, stopped with 1 left");
        assert_eq!(foreign(anyhow::anyhow!("yudaemond refused: NotFromLupa")).to_string(), "the last file change was not made by Lupa, so it was left alone");
        assert!(crowd(anyhow::anyhow!("yudaemond refused: TooManyItems")).to_string().contains("2000") && crowd(anyhow::anyhow!("yudaemond refused: Locked")).to_string().ends_with("Locked"));
        assert_eq!(foreign(anyhow::anyhow!("yudaemond refused: Locked")).to_string(), "yudaemond refused: Locked");
    }

    #[tokio::test]
    async fn a_risky_change_shows_its_preview_and_a_denied_one_is_never_applied() {
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join("s");
        let seen = daemon(&sock);
        assert!(crate::daemon::changeable(&yudae_client::Client::new(sock.clone())).await.unwrap_err().to_string().contains("Locked"));
        let t = Files::new(sock);
        let applied = || seen.lock().unwrap().iter().filter(|c| c["method"] == "apply").count();
        let go = |cx: Ctx, v: Value| { let r = t.prepare(v, &cx).unwrap().2; async move { r.await.unwrap().text } };
        let no = crate::testing::answering("files-no", false);
        assert_eq!(go(no.clone(), json!({"do":"move","paths":["*.pdf"],"to":"/mnt/x"})).await, DENIED);
        assert!(t.prepare(json!({"do":"file","paths":["/a/total.txt"],"to":"345"}), &no).unwrap().2.await.unwrap_err().to_string().contains("goes in to"));
        assert!(go(no.clone(), json!({"do":"move","paths":["*.pdf"],"to":"/mnt/x","preview":true})).await.starts_with("move 2 into /mnt/x 2 (such as /a/b.pdf)"));
        assert_eq!(go(no.clone(), json!({"do":"delete","paths":["b.pdf"]})).await, DENIED);
        assert!(go(no.clone(), json!({"do":"delete","paths":["b.pdf"],"preview":true})).await.starts_with("delete 2 for good (/a/b.pdf, …)"));
        assert_eq!(applied(), 0);
        assert_eq!(go(no.clone(), json!({"do":"move","paths":["*.pdf"],"to":"sub"})).await,
            "move: 1 done, failed 1: d.pdf (TargetChanged); skipped 1: c.pdf (AlreadyExists)");
        assert_eq!(applied(), 1);
        let plan = seen.lock().unwrap().iter().rfind(|c| c["method"] == "plan").unwrap().clone();
        assert_eq!(plan["args"]["paths"][0], no.cwd.join("*.pdf").display().to_string());
        go(no.clone(), json!({"do":"folder","paths":["a"],"name":"new"})).await;
        let plan = seen.lock().unwrap().iter().rfind(|c| c["method"] == "plan").unwrap().clone();
        assert_eq!(plan["args"], json!({"action":"folder","to":no.cwd.join("a/new").display().to_string()}));
        let both = go(no.clone(), json!({"do":"list","paths":["/a","/b/*.pdf"]})).await;
        assert!(both.contains("/a:\n") && both.contains("/b:\n") && !both.contains('*'));
        assert_eq!(go(no.clone(), json!({"do":"read","paths":["a.txt"]})).await, "Lunch at one.\npassword: [hidden]\n\n(3 more lines are not shown, open the file for them)");
        assert!(t.prepare(json!({"do":"shred"}), &no).is_err());
    }
}
