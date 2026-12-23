use agentd::{Daemon, Parts, config::{Config, Mode}};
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

async fn monitor() -> Rect {
    let o = tokio::process::Command::new("hyprctl").args(["monitors", "-j"]).output().await.ok();
    let v: Vec<serde_json::Value> = o.and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default();
    v.iter().find(|m| m["focused"] == true).map(|m| Rect { x: m["x"].as_i64().unwrap_or(0) as i32, y: m["y"].as_i64().unwrap_or(0) as i32,
        w: (m["width"].as_f64().unwrap_or(1920.0) / m["scale"].as_f64().unwrap_or(1.0)) as i32,
        h: (m["height"].as_f64().unwrap_or(1080.0) / m["scale"].as_f64().unwrap_or(1.0)) as i32 })
        .unwrap_or(Rect { x: 0, y: 0, w: 1920, h: 1080 })
}

fn eyes(c: &agentd::config::Eyes) -> anyhow::Result<dome_eyes::Engine> {
    let det: Box<dyn dome_eyes::Detector> = match &c.detector {
        #[cfg(feature = "onnx")] Some(p) => Box::new(dome_eyes::onnx::Yolo::load(&expand(p).to_string_lossy())?),
        #[cfg(not(feature = "onnx"))] Some(_) => anyhow::bail!("eyes.detector needs agentd built with --features onnx"),
        None => Box::new(dome_eyes::Blobs),
    };
    #[cfg(feature = "ocrs")]
    let ocr: Option<Box<dyn dome_eyes::Ocr>> = match (&c.ocr_det, &c.ocr_rec) {
        (Some(d), Some(r)) => Some(Box::new(dome_eyes::ocr::Ocrs::load(&expand(d).to_string_lossy(), &expand(r).to_string_lossy())?)),
        _ => None,
    };
    #[cfg(not(feature = "ocrs"))]
    let ocr = None;
    let mut e = dome_eyes::Engine::new(det, ocr);
    if let Some(w) = c.max_width { e.max_w = w }
    Ok(e)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dome_tools::link();
    let cfg = Config::load()?;
    if std::env::args().nth(1).is_some_and(|a| a == "models") {
        print!("{}", dome_llm::models::list(&cfg.model).await?);
        return Ok(());
    }
    let mem = Arc::new(dome_memory::Store::open(cfg.memory_dir.as_deref().map(expand).unwrap_or_else(|| data_dir().join("memory")))?);
    let model: Arc<dyn Model> = Arc::new(dome_llm::Llm::new(cfg.model.clone())?.deciding(cfg.mode == Mode::Decide));
    let mut tools = registry();
    tools.extend(dome_tools::daemon::load(dome_tools::daemon::socket()).await);
    let desk = Arc::new(dome_hand::Desk::new(eyes(&cfg.eyes)?));
    let l = listener()?;
    let d = Daemon::new(cfg.session.clone(), Parts { model, tools, mem, screen: Some(desk.clone()), input: Some(desk), screen_rect: monitor().await });

    #[cfg(feature = "voice")]
    if let (Some(m), Some(v)) = (&cfg.voice.model, &cfg.voice.vad) {
        let ears = dome_voice::Ears::load(&expand(m).to_string_lossy(), &expand(v).to_string_lossy(), cfg.voice.lang.as_deref().unwrap_or("en"))?;
        let vo = agentd::voice::Voice::new(Arc::new(ears), cfg.session.confirm_secs);
        let (dv, vc) = (d.clone(), vo.clone());
        let _ = d.confirm.voice.set(Arc::new(move |q| Box::pin(vc.clone().confirm(dv.clone(), q))));
        let _ = d.voice.set(vo);
    }

    for (sock, hypr) in [(dome_hand::event_socket(), true), (dome_tools::daemon::socket(), false)] {
        let ev = d.s.events.clone();
        tokio::spawn(async move {
            use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
            let Ok(mut s) = tokio::net::UnixStream::connect(&sock).await else { return };
            if !hypr && s.write_all(b"{\"sub\":true}\n").await.is_err() { return }
            let mut lines = BufReader::new(s).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                let e = if hypr {
                    let Some((kind, rest)) = l.split_once(">>") else { continue };
                    if !["openwindow", "closewindow", "activewindowv2", "movewindowv2"].contains(&kind) { continue }
                    Event::Window { kind: kind.into(), id: format!("0x{}", rest.split(',').next().unwrap_or("")) }
                } else {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&l) else { continue };
                    Event::Daemon { name: v["event"].as_str().unwrap_or("").into(), data: v }
                };
                let _ = ev.send(e);
            }
        });
    }
    agentd::serve(d, l).await;
    Ok(())
}
