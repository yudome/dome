use dome_core::{Ask, Front};
use serde_json::{Value, json};
use std::{io::Write, path::{Path, PathBuf}, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, net::UnixStream};

pub mod tui;
mod paper;
mod usage;

pub fn socket() -> PathBuf { dome_core::runtime_dir().join("agent.sock") }

pub async fn connect(sock: &Path) -> anyhow::Result<UnixStream> {
    if let Ok(s) = UnixStream::connect(sock).await { return Ok(s) }
    std::process::Command::new("agentd").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).spawn()?;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if let Ok(s) = UnixStream::connect(sock).await { return Ok(s) }
    }
    anyhow::bail!("agentd did not start")
}

pub async fn ask(sock: &Path, text: &str, cwd: Option<PathBuf>, out: &mut dyn Write, err: &mut dyn Write,
    yes: &mut dyn FnMut(&str) -> bool) -> anyhow::Result<String> {
    turn(sock, Ask { text: text.into(), from: Front::Cli, cwd, local: false }, out, err, yes).await
}

pub async fn turn(sock: &Path, a: Ask, out: &mut dyn Write, err: &mut dyn Write, yes: &mut dyn FnMut(&str) -> bool) -> anyhow::Result<String> {
    let (r, mut w) = connect(sock).await?.into_split();
    w.write_all(format!("{}\n", json!({"ask": a})).as_bytes()).await?;
    let mut lines = BufReader::new(r).lines();
    while let Some(l) = lines.next_line().await? {
        let v: Value = serde_json::from_str(&l)?;
        match v["ev"].as_str().unwrap_or("") {
            "reply" => { write!(out, "{}", v["text"].as_str().unwrap_or(""))?; out.flush()?; }
            "status" => writeln!(err, "\x1b[2m· {}\x1b[0m", v["text"].as_str().unwrap_or(""))?,
            "confirm" => {
                let labels: Vec<&str> = v["choices"].as_array().into_iter().flatten().filter_map(|c| c["label"].as_str()).collect();
                let q = v["q"].as_str().unwrap_or("");
                let said = if v["fill"] == true { None } else if labels.is_empty() { yes(q).then_some("") } else { labels.iter().copied().find(|l| yes(&format!("{q} {l}"))) };
                if v["fill"] == true { writeln!(err, "{q} (say it in the next request)")? }
                w.write_all(format!("{}\n", json!({"confirm": {"id": v["id"], "yes": said.is_some(), "text": said.unwrap_or("")}})).as_bytes()).await?;
            }
            "done" => { writeln!(out)?; return Ok(v["text"].as_str().unwrap_or("").into()) }
            "error" => anyhow::bail!("{}", v["text"].as_str().unwrap_or("")),
            _ => {}
        }
    }
    anyhow::bail!("agentd closed the connection")
}

pub async fn send(sock: &Path, msg: Value) -> anyhow::Result<()> {
    connect(sock).await?.write_all(format!("{msg}\n").as_bytes()).await?;
    Ok(())
}
