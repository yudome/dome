use dome_core::{Ask, Front};
use serde_json::{Value, json};
use std::{io::Write, path::{Path, PathBuf}, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, net::UnixStream};

pub mod tui;
mod paper;
mod usage;

pub fn socket() -> PathBuf { dome_core::runtime_dir().join("agent.sock") }

pub fn app(link: Option<&String>) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    let at = std::env::current_exe().and_then(|p| p.canonicalize()).unwrap_or_default().with_file_name("../lib/dome/dome-app");
    if !at.is_file() { return std::io::Error::other("the Dome app is not installed: nix run .#build -- dome-app && nix run .#install -- dome-app") }
    std::process::Command::new(at).args(link).exec()
}

pub fn pairing(args: &[String]) -> bool {
    matches!(args.iter().map(String::as_str).collect::<Vec<_>>()[..], ["pair"] | ["pair", "list" | "off"] | ["pair", "remove", _])
}

pub fn pair(args: &[String]) -> String {
    let now = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] { ["list"] => "devices".into(), ["off"] => "off".into(), ["remove", id] => format!("remove {id}"), _ => "link".into() };
    format!("Pairing moved to Dome. Run: yudae remote {now}")
}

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
    turn(sock, Ask { text: text.into(), from: Front::Cli, cwd, local: false, answers: true }, out, err, yes).await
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

#[cfg(test)]
mod tests {
    #[test]
    fn a_request_that_starts_with_pair_is_still_a_request() {
        let is = |t: &str| super::pairing(&t.split(' ').map(String::from).collect::<Vec<_>>());
        assert!(["pair", "pair list", "pair off", "pair remove 1f"].into_iter().all(is));
        assert!(!["pair my headphones", "pair remove", "list"].into_iter().any(is));
    }

    #[test]
    fn the_old_pair_command_names_the_new_one() {
        let said = |t: &str| super::pair(&t.split_whitespace().map(String::from).collect::<Vec<_>>());
        for (old, new) in [("", "link"), ("list", "devices"), ("off", "off"), ("remove 1f", "remove 1f")] { assert!(said(old).ends_with(&format!("yudae remote {new}")), "{old}") }
    }
}
