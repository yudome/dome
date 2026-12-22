use dome_core::{Fault, Kind, Result};
use serde::Deserialize;
use std::{path::PathBuf, process::Stdio, time::{Duration, Instant}};
use tokio::process::{Child, Command};

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Local { pub gguf: PathBuf, pub server: Option<PathBuf>, pub gpu_layers: Option<i32>, pub template: Option<String>, pub args: Vec<String>, pub start_secs: Option<u64> }

pub struct Server { _child: Child, pub url: String }

pub fn command(l: &Local, port: u16, context: Option<u32>) -> Vec<String> {
    let mut a: Vec<String> = ["-m", &l.gguf.to_string_lossy(), "--host", "127.0.0.1", "--port", &port.to_string(), "--jinja"].map(String::from).into();
    if let Some(c) = context { a.extend(["-c".into(), c.to_string()]) }
    a.extend(["-ngl".into(), l.gpu_layers.unwrap_or(99).to_string()]);
    if let Some(t) = &l.template { a.extend([if t.contains('/') { "--chat-template-file" } else { "--chat-template" }.into(), t.clone()]) }
    a.extend(l.args.iter().cloned());
    a
}

pub async fn start(l: &Local, context: Option<u32>, web: &reqwest::Client) -> Result<Server> {
    let bad = |t: String| Fault::new(Kind::Unready, t);
    let mut l = l.clone();
    if let Ok(r) = l.gguf.strip_prefix("~") { l.gguf = dome_core::home().join(r) }
    if !l.gguf.is_file() { return Err(bad(format!("there is no model file {}", l.gguf.display())).into()) }
    let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let program = l.server.clone().unwrap_or_else(|| "llama-server".into());
    let mut run = if cfg!(target_os = "linux") { let mut c = Command::new("setpriv"); c.args(["--pdeathsig", "TERM"]).arg(&program); c } else { Command::new(&program) };
    let mut child = run.args(command(&l, port, context)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .kill_on_drop(true).spawn().map_err(|e| bad(format!("{}: {e}", program.display())))?;
    let (url, end) = (format!("http://127.0.0.1:{port}"), Instant::now() + Duration::from_secs(l.start_secs.unwrap_or(120)));
    loop {
        if let Some(s) = child.try_wait()? { return Err(bad(format!("{} ended with {s}", program.display())).into()) }
        if web.get(format!("{url}/health")).send().await.is_ok_and(|r| r.status().is_success()) { return Ok(Server { _child: child, url: format!("{url}/v1/") }) }
        if Instant::now() >= end { return Err(bad("it took too long to load".into()).into()) }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
