use crate::ids;
use dome_agent::DENIED;
use dome_core::{Ctx, DynTool, Input, Out, Result, Run, Spec, Tier};
use futures::future::BoxFuture;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}, time::{SystemTime, UNIX_EPOCH}};
use yudae_client::{Client, Command, Op, Reply};

static NEXT: AtomicU64 = AtomicU64::new(1);
pub fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64 }

pub struct Kind { pub name: &'static str, desc: &'static str, pub actions: &'static [&'static str] }

pub const KINDS: &[Kind] = &[
    Kind { name: "desktop", desc: "Windows, workspaces, notifications, screenshots for the user, lock.", actions: &["apps.compose", "lockscreen.lock", "notifications.dismiss", "notifications.dismissAll", "screenshot.open", "screenshot.shot", "windows.close", "windows.focus", "windows.list", "workspaces.focus", "workspaces.show"] },
    Kind { name: "system", desc: "Sound, media, network, power, disk space, why the PC is slow, transcribing.", actions: &["audio.default", "audio.list", "audio.mute", "audio.profile", "audio.step", "audio.volume", "disk.caches", "disk.clean", "disk.packages", "disk.search", "disk.stat",
        "lockscreen.power", "media.next", "media.playPause", "media.previous", "network.dns", "network.radio", "network.scan", "speech.transcribe", "system.caffeine", "system.governor", "system.keepAwake", "system.resources", "tailscale.down", "tailscale.up"] },
    Kind { name: "settings", desc: "Default apps, startup apps, themes, wallpaper, your own colours and reading settings.", actions: &["apps.autostart", "apps.default", "apps.handlers", "apps.startup", "calendar.weekStart", "plugins.list", "lupa.look", "plugins.theme", "settings.get", "wallpaper.apply"] },
    Kind { name: "vm", desc: "Virtual machines, not windows.", actions: &["vms.click", "vms.drag", "vms.exec", "vms.gui", "vms.key", "vms.list", "vms.scroll", "vms.sleep", "vms.start", "vms.state", "vms.stop", "vms.type", "vms.view", "vms.wait", "vms.wake"] },
];
const READS: &[&str] = &["apps.handlers", "apps.startup", "audio.list", "disk.caches", "disk.packages", "disk.search", "disk.stat", "plugins.list", "settings.get", "speech.transcribe", "system.resources", "vms.list", "vms.state", "windows.list"];

pub fn socket() -> PathBuf { dome_core::runtime_dir().parent().unwrap().join("yudaemond.sock") }

fn doing(action: &str) -> &'static str {
    match action.split('.').next().unwrap_or("") {
        "windows" | "workspaces" => "Arranging windows",
        "audio" => "Changing the sound",
        "media" => "Using the player",
        "network" | "tailscale" => "Using the network",
        "disk" => "Looking through your disk",
        "screenshot" => "Taking a screenshot",
        "vms" => "Using a virtual machine",
        "lupa" => "Changing colours",
        "wallpaper" | "plugins" | "settings" | "calendar" => "Changing settings",
        "notifications" => "Tidying notifications",
        "speech" => "Transcribing",
        "apps" => "Finding the app",
        _ => "Working on it",
    }
}

#[derive(Clone, Deserialize)]
struct Args { action: String, #[serde(default)] args: Option<Value> }

pub struct Group(Arc<Client>, &'static Kind);

impl Group {
    pub fn new(sock: PathBuf, name: &str) -> Self { Self::with(Client::new(sock), name) }
    pub fn with(client: Client, name: &str) -> Self { Group(Arc::new(client), KINDS.iter().find(|k| k.name == name).unwrap()) }
}

impl DynTool for Group {
    fn spec(&self) -> Spec {
        Spec {
            name: self.1.name.into(),
            desc: format!("{} Without args it says what it takes; {{}} if nothing.", self.1.desc),
            schema: json!({"type":"object","properties":{"action":{"enum":self.1.actions},"args":{"type":"object"}},"required":["action"]}),
        }
    }

    fn reads(&self, args: &Value) -> bool { args["args"].is_null() || args["action"].as_str().is_some_and(|a| READS.contains(&a)) }

    fn prepare(&self, args: Value, cx: &Ctx) -> Result<(Tier, String, Run)> {
        let a: Args = serde_json::from_value(args).map_err(|e| anyhow::anyhow!("bad args: {e}"))?;
        anyhow::ensure!(self.1.actions.contains(&a.action.as_str()), "no action {} in {}", a.action, self.1.name);
        let (say, client, cx) = (doing(&a.action).to_string(), self.0.clone(), cx.clone());
        Ok((Tier::Auto, say, Box::pin(async move { run(&client, &cx, a).await })))
    }
}

pub struct Discover(Arc<Client>);

impl Discover { pub fn new(sock: PathBuf) -> Self { Discover(Arc::new(Client::new(sock))) } }

impl DynTool for Discover {
    fn spec(&self) -> Spec {
        Spec { name: "discover".into(), desc: "Find which desktop, system, settings or vm action does something, and what it takes.".into(),
            schema: json!({"type":"object","properties":{"words":{"type":"string"}},"required":["words"]}) }
    }
    fn reads(&self, _: &Value) -> bool { true }
    fn prepare(&self, args: Value, _: &Ctx) -> Result<(Tier, String, Run)> {
        let words = args["words"].as_str().ok_or_else(|| anyhow::anyhow!("give words"))?.to_lowercase();
        let client = self.0.clone();
        Ok((Tier::Auto, "Looking for a way".into(), Box::pin(async move {
            let catalog = client.commands().await?;
            let words: Vec<&str> = words.split_whitespace().filter(|w| w.len() > 2).collect();
            let mut hits: Vec<(usize, String)> = KINDS.iter().flat_map(|k| k.actions.iter().map(move |a| (k, a))).filter_map(|(k, a)| {
                let c = catalog.commands.get(*a)?;
                let text = format!("{a} {} {}", c.summary, k.desc).to_lowercase();
                let n = words.iter().filter(|w| text.contains(*w)).count();
                (n > 0).then(|| (n, format!("{} {}", k.name, c.help())))
            }).collect();
            hits.sort_by_key(|h| std::cmp::Reverse(h.0));
            Ok(if hits.is_empty() { "nothing matches".into() } else { hits.into_iter().take(6).map(|h| h.1).collect::<Vec<_>>().join("\n").into() })
        })))
    }
}

pub struct Clipboard(Arc<Client>);

impl Clipboard { pub fn new(sock: PathBuf) -> Self { Clipboard(Arc::new(Client::new(sock))) } }

impl DynTool for Clipboard {
    fn spec(&self) -> Spec {
        Spec { name: "clipboard".into(), desc: "Copy text, or read the clipboard, which asks the user first.".into(),
            schema: json!({"type":"object","properties":{"do":{"enum":["copy","read"]},"text":{"type":"string"}},"required":["do"]}) }
    }
    fn prepare(&self, args: Value, cx: &Ctx) -> Result<(Tier, String, Run)> {
        let (client, cx) = (self.0.clone(), cx.clone());
        let put = args["text"].as_str().map(|t| t.chars().take(80).collect::<String>()).unwrap_or_default();
        let (action, args) = match (args["do"].as_str(), args["text"].as_str()) {
            (Some("copy"), Some(t)) => ("launcher.copyText", json!({"copyText": t})),
            (Some("read"), _) => ("launcher.clipboard", json!({})),
            _ => anyhow::bail!("do is copy with a text, or read"),
        };
        Ok((Tier::Auto, "Using the clipboard".into(), Box::pin(async move {
            Ok(match perform(&client, &cx, action, args, Some("Let Lupa read the clipboard?".into())).await? {
                Done::Denied => DENIED.into(),
                Done::Reply(Reply::Value(v)) if v["text"].is_string() => dome_core::clip(v["text"].as_str().unwrap(), 80).into(),
                Done::Reply(_) => format!("Copied, on the clipboard now: {put:?}").into(),
            })
        })))
    }
}

pub fn all() -> Vec<Arc<dyn DynTool>> {
    use crate::{files::{Files, Organize, Undo}, open::Open, verify::Verify};
    let mut v: Vec<Arc<dyn DynTool>> = vec![Arc::new(Open::new(socket())), Arc::new(Files::new(socket())), Arc::new(Organize::new(socket())), Arc::new(Undo::new(socket())),
        Arc::new(Verify::new(socket())), Arc::new(Clipboard::new(socket())), Arc::new(Discover::new(socket()))];
    v.extend(KINDS.iter().map(|k| Arc::new(Group::new(socket(), k.name)) as Arc<dyn DynTool>));
    v
}

pub struct Hands(Client);

impl Hands {
    pub fn new(sock: PathBuf) -> Self { Hands(Client::new(sock)) }
    async fn go(&self, cx: &Ctx, action: &str, args: Value) -> Result<()> {
        let mut held = LetGo(Some(&self.0));
        let done = perform(&self.0, cx, action, args, None).await;
        held.0 = None;
        match done? { Done::Denied => anyhow::bail!(DENIED), Done::Reply(_) => Ok(()) }
    }
}

struct LetGo<'a>(Option<&'a Client>);

impl Drop for LetGo<'_> {
    fn drop(&mut self) {
        let Some(client) = self.0.cloned() else { return };
        tokio::spawn(async move { if let Err(e) = client.internal("input", "stop", &json!({})).await { eprintln!("input: could not be stopped: {e}") } });
    }
}

impl Input for Hands {
    fn send<'a>(&'a self, cx: &'a Ctx, win: &'a str, steps: Value) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let clock = std::time::Instant::now();
            let r = self.go(cx, "input.send", json!({"window": win, "steps": steps})).await;
            dome_core::trace("input", clock, || json!({}));
            r
        })
    }
    fn paste<'a>(&'a self, cx: &'a Ctx, win: &'a str, text: &'a str) -> BoxFuture<'a, Result<()>> { Box::pin(self.go(cx, "input.paste", json!({"window": win, "text": text}))) }
}

fn named(title: &str) -> Vec<String> {
    let bare = title.replace(['*', '●'], "").replace("[modified]", "").replace(" (", " - ").replace(" — ", " - ").replace(" – ", " - ");
    bare.split(" - ").filter_map(|p| p.trim().rsplit('/').next()).map(|n| n.trim_end_matches(')').trim()).filter(|n| n.rsplit_once('.').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains(' '))).map(Into::into).collect()
}

async fn paths(client: &Client, search: &Command, title: &str) -> Vec<String> {
    let mut paths = vec![];
    for n in named(title) {
        let Ok(Reply::Value(v)) = client.call(search, &json!({"query": n, "limit": 20})).await else { continue };
        paths.extend(v["paths"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|p| p.rsplit('/').next() == Some(&n)).map(String::from));
    }
    paths
}

pub fn keep(cx: &Ctx, title: &str) {
    static KEPT: Mutex<(String, Vec<String>)> = Mutex::new((String::new(), vec![]));
    let names = named(title);
    {
        let mut kept = KEPT.lock().unwrap();
        if kept.0 != cx.task { *kept = (cx.task.clone(), vec![]) }
        if names.is_empty() || kept.1.contains(&names[0]) { return }
        kept.1.push(names[0].clone());
    }
    let title = title.to_string();
    tokio::spawn(async move {
        let client = Client::new(socket());
        let Ok(cat) = client.commands().await else { return };
        let (Some(search), Some(changed)) = (cat.commands.get("files.search"), cat.commands.get("files.changed")) else { return };
        for p in paths(&client, search, &title).await.iter().take(4) { client.call(changed, &json!({"path": p, "keep": true})).await.ok(); }
    });
}

pub const ASIS: &str = "The file is the same as when you started, nothing in it was changed.";

fn lines(v: &Value) -> Option<String> {
    let side = |k: &str, sign: char| v[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(|l| if l.trim().is_empty() { format!("{sign} (an empty line)") } else { format!("{sign} {:?}", l.chars().take(160).collect::<String>()) }).collect::<Vec<_>>();
    let all = [side("removed", '-'), side("added", '+')].concat();
    if all.is_empty() { return v["added"].is_array().then(|| ASIS.into()) }
    let more = v["more"].as_u64().filter(|n| *n > 0).map(|n| format!("\n({n} more)")).unwrap_or_default();
    Some(format!("Changed in the file since you started, from line {}:\n{}{more}", v["line"], all.join("\n")))
}

pub async fn written(since: u64, title: &str) -> Option<String> {
    let client = Client::new(socket());
    let cat = client.commands().await.ok()?;
    let (search, info) = (cat.commands.get("files.search")?, cat.commands.get("files.info")?);
    let paths = paths(&client, search, title).await;
    for _ in 0..5 {
        for p in &paths {
            if let Ok(Reply::Value(v)) = client.call(info, &json!({"path": p})).await && v["changed"].as_u64().is_some_and(|at| at >= since) {
                let told = match cat.commands.get("files.changed") { Some(c) => client.call(c, &json!({"path": p})).await.ok(), None => None };
                let told = match told { Some(Reply::Value(v)) => lines(&v), _ => None };
                return Some(format!("Saved: {p} was written just now.{}", told.map(|t| format!(" {t}")).unwrap_or_default()))
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    None
}

pub async fn copied(since: u64) -> Option<Option<u64>> {
    let client = Client::new(socket());
    let cat = client.commands().await.ok()?;
    let cmd = cat.commands.get("launcher.copied")?;
    for _ in 0..5 {
        let Ok(Reply::Value(v)) = client.call(cmd, &json!({})).await else { return None };
        if v["at"].as_u64()? >= since { return Some(v["characters"].as_u64()) }
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    }
    Some(None)
}

pub enum Done { Denied, Reply(Reply) }

async fn run(client: &Client, cx: &Ctx, a: Args) -> Result<Out> {
    let mut args = match a.args {
        Some(args) => args,
        None => { let cmd = command(client, &a.action).await?; if cmd.reads && cmd.args.is_empty() { json!({}) } else { return Ok(cmd.help().to_string().into()) } }
    };
    if a.action == "audio.volume" && let Some(m) = args.as_object_mut() {
        if let Some(v) = m.remove("volume") { m.entry("level").or_insert(v); }
        if let Some(v) = m.get("level").and_then(Value::as_f64).filter(|v| *v > 1.0 && *v <= 100.0) { m.insert("level".into(), (v / 100.0).into()); }
    }
    let windows = a.action.starts_with("windows.");
    if a.action == "windows.focus" && let Some(m) = args.as_object_mut() && let Some(w) = m.remove("window") { m.insert("focus".into(), w); }
    for key in ["focus", "window"] { if windows && let Some(w) = args[key].as_str() { args[key] = ids::find(cx, w).await?.into() } }
    let want = args.clone();
    Ok(match perform(client, cx, &a.action, args, None).await? {
        Done::Reply(Reply::Acknowledged) if let Some(now) = took(client, cx, &a.action, &want).await => Out::sure(now),
        Done::Denied => DENIED.into(),
        Done::Reply(Reply::Value(v)) if v["closed"].is_boolean() => { let t = &v["title"]; if v["closed"] == true { Out::sure(format!("done: {t} is closed")) } else { Out::doubtful(format!("{t} was asked to close but is still open; it may be asking something, look at it")) } }
        Done::Reply(Reply::Value(mut v)) => { if windows { ids::each(&mut v, &|s| Ok(ids::short(s)))? } Out::sure(v.to_string()) }
        Done::Reply(Reply::Acknowledged) if a.action.starts_with("screenshot.") => "taken for the user; you do not get to see it. To read a window yourself use observe.".into(),
        Done::Reply(Reply::Acknowledged) => Out::doubtful("yudaemond accepted the command. That does not show it took effect: check before saying it is done."),
    })
}

async fn took(client: &Client, cx: &Ctx, action: &str, want: &Value) -> Option<String> {
    for wait in [40, 120, 300] {
        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        match action {
            "windows.focus" => {
                let id = want["focus"].as_str()?;
                if let Some(w) = cx.screen().ok()?.windows().await.ok()?.into_iter().find(|w| w.id == id && w.focused) { return Some(format!("done: {} {:?} has the focus now", ids::short(&w.id), w.title)) }
            }
            "audio.volume" if want["id"].is_null() => {
                let Done::Reply(Reply::Value(v)) = perform(client, cx, "audio.list", json!({}), None).await.ok()? else { return None };
                let now = v["outputs"].as_array()?.iter().find(|o| o["default"] == true)?["volume"].as_f64()?;
                if (now - want["level"].as_f64()?).abs() < 0.011 { return Some(format!("done: the volume is {:.0}% now", now * 100.0)) }
            }
            _ => return None,
        }
    }
    None
}

async fn command(client: &Client, action: &str) -> Result<Command> {
    let mut catalog = client.commands().await?;
    if let Some(why) = catalog.rejected.get(action) { anyhow::bail!("{action} is unavailable: {why}") }
    catalog.commands.remove(action).ok_or_else(|| anyhow::anyhow!("{action} is unavailable in this yudaemond"))
}

pub async fn back(task: &str) -> Result<()> { Ok(Client::new(socket()).back(task).await?) }

pub async fn changeable(client: &Client) -> Result<()> {
    let at = client.prepare(&command(client, "files.apply").await?, &json!({"plan": 0, "risk": "undoable"})).await?;
    anyhow::ensure!(at.blocked.is_empty(), "nothing can be changed now, nothing was run: {}", at.blocked);
    Ok(())
}

fn asks(does: &str, on: &str, args: &Value) -> String {
    let does = does.trim_end_matches(" after confirmation").trim_end_matches(',');
    let plain = |v: &Value| match v { Value::String(s) => s.clone(), Value::Array(a) => a.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), String::from)).collect::<Vec<_>>().join(", "), v => v.to_string() };
    let with = args.as_object().into_iter().flatten().map(|(k, v)| if ["id", "name", "names", "path", "paths"].contains(&k.as_str()) { plain(v) } else { format!("{k} {}", plain(v)) }).collect::<Vec<_>>().join(", ");
    format!("{does}{}{}?", if with.is_empty() { String::new() } else { format!(": {with}") }, if on == "host" { String::new() } else { format!(" (in {on})") })
}

pub async fn perform(client: &Client, cx: &Ctx, action: &str, mut args: Value, question: Option<String>) -> Result<Done> {
    let cmd = &command(client, action).await?;
    if cmd.wants_flag() {
        anyhow::ensure!(args.get("confirm").is_none(), "confirm is the user's to give, leave it out");
        if let Some(m) = args.as_object_mut() { m.insert("confirm".into(), true.into()); }
    }
    let at = client.prepare(cmd, &args).await?;
    anyhow::ensure!(at.blocked.is_empty() || at.reads, "{} cannot be used now: {}", at.target, at.blocked);
    let mut confirmed_ms = 0;
    if at.confirm || cmd.needs_confirm(&args) {
        let ask = question.unwrap_or_else(|| {
            let mut shown = args.clone();
            if cmd.wants_flag() && let Some(m) = shown.as_object_mut() { m.remove("confirm"); }
            asks(&cmd.summary, &at.target, &shown)
        });
        if !cx.confirm(&ask).await { return Ok(Done::Denied) }
        confirmed_ms = now_ms();
    }
    anyhow::ensure!(!cx.stopped(), "stopped");
    let op = Op { id: format!("{}/{}/{}", cx.task, now_ms(), NEXT.fetch_add(1, Ordering::Relaxed)), task: cx.task.clone(), at, confirmed_ms };
    Ok(Done::Reply(if op.at.reads { client.call(cmd, &args).await? } else { client.act(cmd, &args, &op).await? }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, net::UnixListener};

    fn entry(name: &str, args: Value, safety: &str, hidden: bool) -> Value { json!({"name":name,"summary":name,"args":args,"safety":safety,"hidden":hidden}) }

    #[test]
    fn a_question_is_said_in_words() {
        assert_eq!(asks("Clean a cache for good, after confirmation", "host", &json!({"id":"trash"})), "Clean a cache for good: trash?");
        assert_eq!(asks("Uninstall packages after confirmation", "vm:ui", &json!({"deep":true,"names":["a","b"]})), "Uninstall packages: deep true, a, b (in vm:ui)?");
    }

    #[test]
    fn a_title_names_its_file() {
        for (title, want) in [("*~/Documents/notes.txt - Mousepad", "notes.txt"), ("price.js - Code - OSS", "price.js"), ("budget.csv — LibreOffice Calc", "budget.csv"), ("sum.py - /home/user/Documents/sum.py (3.14.10)", "sum.py"), ("call.txt * — Kate", "call.txt"), ("my list.txt (~/Documents) - Text Editor", "my list.txt")] {
            assert_eq!(named(title).first().map(String::as_str), Some(want), "{title}");
        }
        assert!(named("Settings - Mozilla Firefox").is_empty());
    }

    #[test]
    fn a_save_tells_the_lines_it_changed() {
        let v = json!({"line":2,"removed":[],"added":["","555"],"more":0});
        assert_eq!(lines(&v).unwrap(), "Changed in the file since you started, from line 2:\n+ (an empty line)\n+ \"555\"");
        assert_eq!(lines(&json!({"line":3,"removed":[],"added":[],"more":0})).as_deref(), Some(super::ASIS));
        assert!(lines(&json!({"kept":true})).is_none());
    }

    fn daemon(sock: &std::path::Path) -> Arc<Mutex<Vec<Value>>> {
        let (l, seen) = (UnixListener::bind(sock).unwrap(), Arc::new(Mutex::new(vec![])));
        let log = seen.clone();
        tokio::spawn(async move { loop {
            let (r, mut w) = l.accept().await.unwrap().0.into_split();
            let mut line = String::new();
            BufReader::new(r).read_line(&mut line).await.unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            let call = v["call"].clone();
            let out = if call["target"] == "daemon" { json!({"ok":true,"result":[
                entry("disk.search", json!({"query":"string"}), "safe", false),
                entry("disk.clean", json!({"id":"string","confirm":"boolean"}), "confirm", false),
                entry("network.dns", json!({"action":"string:show=safe|set=confirm","server":"string?"}), "confirm", false),
                entry("windows.focus", json!({"focus":"string"}), "safe", false),
                entry("vms.stop", json!({"name":"text"}), "confirm", false),
                entry("vms.view", json!({"name":"string"}), "safe", true)]}) }
            else if call["target"] == "actions" {
                let (m, a) = (&call["args"]["method"], &call["args"]["args"]);
                json!({"ok":true,"result":{"target":"host","generation":5,"confirm":m == "clean" || a["action"] == "set","reads":m == "search",
                    "blocked":if a["focus"] == "locked-out" { "Locked" } else { "" },"capabilities":[]}})
            } else {
                let mut call = call;
                if let Some(op) = call.as_object_mut().unwrap().remove("op") {
                    assert_eq!((&op["target"], &op["generation"], &op["task"]), (&json!("host"), &json!(5), &json!("t/1")));
                    assert_eq!(op["confirmedMs"].as_u64().unwrap() > 0, call["method"] == "clean");
                } else { assert_eq!(call["method"], "search", "only reads skip the queue") }
                log.lock().unwrap().push(call.clone());
                if call["method"] == "search" { json!({"ok":true,"result":{"rows":["report.pdf"]}}) } else { json!({"ok":true,"result":{}}) }
            };
            w.write_all(format!("{{\"rev\":3,\"ts\":1,\"disk\":{{}}}}\n{out}\n").as_bytes()).await.unwrap();
        }});
        seen
    }

    async fn go(t: &Group, cx: &Ctx, v: Value) -> Result<String> { Ok(t.prepare(v, cx)?.2.await?.text) }

    #[tokio::test]
    async fn typed_calls_reach_the_target_and_permissions_hold() {
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join("yd.sock");
        let seen = daemon(&sock);
        let (sys, desk, vm) = (Group::new(sock.clone(), "system"), Group::new(sock.clone(), "desktop"), Group::new(sock.clone(), "vm"));
        let yes = crate::testing::cx("daemon");
        let no = crate::testing::answering("daemon-no", false);

        assert!(go(&sys, &yes, json!({"action":"disk.search"})).await.unwrap().contains("\"query\":\"string\""));
        assert!(go(&sys, &yes, json!({"action":"disk.search","args":{"query":7}})).await.is_err());
        assert!(go(&vm, &yes, json!({"action":"vms.view","args":{"name":"a"}})).await.is_err(), "hidden");
        assert!(go(&vm, &yes, json!({"action":"vms.stop","args":{"name":"a"}})).await.is_err(), "unreadable rule");
        assert!(sys.prepare(json!({"action":"windows.focus","args":{}}), &yes).is_err(), "another tool's action");
        assert!(sys.prepare(json!({"action":"disk.delete","args":{"path":"/"}}), &yes).is_err(), "not exposed");
        assert!(go(&sys, &yes, json!({"action":"disk.clean","args":{"id":"npm","confirm":true}})).await.is_err(), "the model cannot confirm");
        assert_eq!(go(&sys, &no, json!({"action":"disk.clean","args":{"id":"npm"}})).await.unwrap(), "cancelled by user");
        assert_eq!(go(&sys, &no, json!({"action":"network.dns","args":{"action":"set","server":"1.1.1.1"}})).await.unwrap(), "cancelled by user");
        assert!(go(&desk, &yes, json!({"action":"windows.focus","args":{"focus":"locked-out"}})).await.unwrap_err().to_string().contains("Locked"));
        assert!(seen.lock().unwrap().is_empty(), "nothing refused was sent");

        assert_eq!(go(&sys, &yes, json!({"action":"disk.search","args":{"query":"report"}})).await.unwrap(), "{\"rows\":[\"report.pdf\"]}");
        let found = Discover::new(d.path().join("yd.sock")).prepare(json!({"words":"focus a window"}), &yes).unwrap().2.await.unwrap().text;
        assert!(found.starts_with("desktop") && found.contains("windows.focus") && !found.contains("vms.view"), "{found}");
        go(&sys, &no, json!({"action":"network.dns","args":{"action":"show"}})).await.unwrap();
        go(&sys, &yes, json!({"action":"disk.clean","args":{"id":"npm"}})).await.unwrap();
        assert!(go(&desk, &yes, json!({"action":"windows.focus","args":{"window":"0x1"}})).await.unwrap().contains("does not show it took effect"));
        assert_eq!(*seen.lock().unwrap(), [
            json!({"target":"disk","method":"search","args":{"query":"report"}}),
            json!({"target":"network","method":"dns","args":{"action":"show"}}),
            json!({"target":"disk","method":"clean","args":{"id":"npm","confirm":true}}),
            json!({"target":"windows","method":"focus","args":{"focus":"0x1"}})]);
    }

    #[tokio::test]
    async fn a_missing_daemon_only_fails_the_action() {
        let d = tempfile::tempdir().unwrap();
        let sys = Group::with(Client { connect: Duration::from_millis(100), ..Client::new(d.path().join("none.sock")) }, "system");
        let e = go(&sys, &crate::testing::cx("daemon-gone"), json!({"action":"disk.caches","args":{}})).await.unwrap_err();
        assert!(e.to_string().contains("nothing was sent"));
    }

    #[tokio::test]
    async fn dropping_a_running_input_releases_it() {
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join("s");
        let l = UnixListener::bind(&sock).unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move { loop {
            let (s, tx) = (l.accept().await.unwrap().0, tx.clone());
            tokio::spawn(async move {
                let (r, mut w) = s.into_split();
                let mut line = String::new();
                BufReader::new(r).read_line(&mut line).await.unwrap();
                let c = serde_json::from_str::<Value>(&line).unwrap()["call"].clone();
                tx.send(c["method"].as_str().unwrap().to_string()).unwrap();
                let out = match c["method"].as_str().unwrap() {
                    "commands" => json!([entry("input.send", json!({"window":"string?","steps":"array"}), "safe", false)]),
                    "prepare" => json!({"target":"host","generation":5,"confirm":false,"reads":false,"blocked":""}),
                    "send" => { tokio::time::sleep(Duration::from_secs(30)).await; json!({}) }
                    _ => json!({}),
                };
                w.write_all(format!("{}\n", json!({"ok":true,"result":out})).as_bytes()).await.unwrap();
            });
        }});
        let (h, cx) = (Hands::new(sock), crate::testing::cx("letgo"));
        assert!(tokio::time::timeout(Duration::from_millis(300), h.send(&cx, "0x1", json!([]))).await.is_err());
        let mut got = vec![];
        while !got.contains(&"stop".to_string()) { got.push(tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap()); }
        assert!(got.contains(&"send".to_string()));
    }
}
