use agentd::{Daemon, Parts, config::Config};
use dome_core::*;
use std::{path::PathBuf, sync::Arc};
use tokio::net::UnixListener;

fn expand(p: &std::path::Path) -> PathBuf {
    p.strip_prefix("~").map(|r| home().join(r)).unwrap_or_else(|_| p.to_path_buf())
}

fn listener() -> anyhow::Result<UnixListener> {
    if std::env::var("LISTEN_FDS").is_ok_and(|n| n == "1") {
        use std::os::fd::FromRawFd;
        let l = unsafe { std::os::unix::net::UnixListener::from_raw_fd(3) };
        l.set_nonblocking(true)?;
        return Ok(UnixListener::from_std(l)?);
    }
    let p = runtime_dir().join("agent.sock");
    std::fs::create_dir_all(p.parent().unwrap())?;
    let _ = std::fs::remove_file(&p);
    Ok(UnixListener::bind(p)?)
}

async fn monitors() -> Vec<Rect> {
    let o = tokio::process::Command::new("hyprctl").args(["monitors", "-j"]).output().await.ok();
    let mut v: Vec<serde_json::Value> = o.and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default();
    v.sort_by_key(|m| m["focused"] != true);
    let all: Vec<Rect> = v.iter().map(|m| {
        let (scale, turned) = (m["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0), m["transform"].as_i64().unwrap_or(0) % 2 == 1);
        let size = |key: &str, or: f64| (m[key].as_f64().unwrap_or(or) / scale) as i32;
        let (w, h) = (size("width", 1920.0), size("height", 1080.0));
        Rect { x: m["x"].as_i64().unwrap_or(0) as i32, y: m["y"].as_i64().unwrap_or(0) as i32, w: if turned { h } else { w }, h: if turned { w } else { h } }
    }).collect();
    if all.is_empty() { vec![Rect { x: 0, y: 0, w: 1920, h: 1080 }] } else { all }
}

fn eyes(c: &agentd::config::Eyes) -> anyhow::Result<dome_eyes::Engine> {
    let det: Box<dyn dome_eyes::Detector> = match &c.detector {
        #[cfg(feature = "onnx")] Some(p) => Box::new(dome_eyes::onnx::Yolo::load(&expand(p).to_string_lossy())?),
        #[cfg(not(feature = "onnx"))] Some(_) => anyhow::bail!("eyes.detector needs agentd built with --features onnx"),
        None => Box::new(dome_eyes::Blobs),
    };
    #[cfg(feature = "onnx")]
    let ocr = {
        let dir = c.ocr.as_deref().map(expand).unwrap_or_else(|| data_dir().join("models/ocr"));
        dome_eyes::paddle::Paddle::load(&dir).map_err(|e| eprintln!("eyes: no text reading, {}: {e:#}", dir.display())).ok().map(|p| Box::new(p) as Box<dyn dome_eyes::Ocr>)
    };
    #[cfg(not(feature = "onnx"))]
    let ocr = dome_eyes::tesseract::Tesseract::find(c.lang.as_deref().unwrap_or("eng+spa")).map(|t| Box::new(t) as Box<dyn dome_eyes::Ocr>);
    Ok(dome_eyes::Engine::new(det, ocr))
}

fn main() -> anyhow::Result<()> {
    unsafe { std::env::set_var("ORT_DISABLE_TELEMETRY", "1") };
    tokio::runtime::Runtime::new()?.block_on(run())
}

async fn run() -> anyhow::Result<()> {
    dome_tools::link();
    let verb = std::env::args().nth(1).unwrap_or_default();
    if verb == "login" {
        dome_llm::chatgpt::login(|url| println!("Continue with ChatGPT:\n\n{url}\n")).await?;
        println!("You're using your ChatGPT plan. Set [model] provider = \"chatgpt\" and a name from `agentd models`. Manage usage: https://chatgpt.com/settings/usage");
        return Ok(());
    }
    if verb == "logout" { return dome_llm::chatgpt::logout().await }
    let mut cfg = Config::load()?;
    if verb == "models" {
        print!("{}", dome_llm::models::list(&cfg.model).await?);
        return Ok(());
    }
    let mem = dome_memory::Store::daemon(dome_tools::daemon::socket());
    let notes = cfg.memory_dir.as_deref().map(expand).unwrap_or_else(|| data_dir().join("memory"));
    let imported = state_dir().join("memory-imported");
    if notes.is_dir() && !imported.exists() {
        match mem.import(&notes).await {
            Ok(v) => { std::fs::create_dir_all(state_dir())?; std::fs::write(&imported, v.to_string())? }
            Err(e) => eprintln!("memory: the old notes were not copied yet: {e}"),
        }
    }
    if !cfg.session.only_local && !cfg.models.contains_key("chatgpt") {
        cfg.models.insert("chatgpt".into(), serde_json::from_value(serde_json::json!({"provider": "chatgpt", "name": dome_llm::chatgpt::MODEL, "reasoning": "low"}))?);
    }
    let model: Arc<dyn Model> = Arc::new(dome_llm::Models::new(cfg.model.clone(), cfg.models.clone(), cfg.session.only_local)?);
    let mut tools = registry();
    if !cfg.session.shell { tools.retain(|t| t.spec().name != "bash") }
    tools.extend(dome_tools::daemon::all());
    let desk = Arc::new(dome_hand::Desk::new(eyes(&cfg.eyes)?, dome_tools::daemon::socket()));
    let l = listener()?;
    let screens = monitors().await;
    desk.warm(screens[0].w as u32, screens[0].h as u32);
    let d = Daemon::new(cfg.session.clone(), Parts { budget: cfg.budget, model, tools, mem, screen: Some(desk), input: Some(Arc::new(dome_tools::daemon::Hands::new(dome_tools::daemon::socket()))), screens });

    let parked = agentd::park::take();
    d.resume(parked.as_ref().map(|p| p.task.as_str())).await;
    if let Some(p) = parked { let d = d.clone(); tokio::spawn(async move { if let Err(e) = dome_tools::daemon::back(&p.task).await { eprintln!("the desktop did not take the task back: {e}") } let _ = d.go_on(p).await; }); }
    let ev = d.s.events.clone();
    tokio::spawn(async move {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let Ok(s) = tokio::net::UnixStream::connect(dome_hand::event_socket()).await else { return };
        let mut lines = BufReader::new(s).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            let Some((kind, rest)) = l.split_once(">>") else { continue };
            if !["openwindow", "closewindow", "activewindowv2", "movewindowv2"].contains(&kind) { continue }
            let _ = ev.send(Event::Window { kind: kind.into(), id: format!("0x{}", rest.split(',').next().unwrap_or("")) });
        }
    });
    agentd::serve(d, l).await;
    Ok(())
}
