use dome_core::{Fault, Kind, Result};
use serde::Deserialize;
use std::{path::PathBuf, process::Stdio, time::{Duration, Instant}};
use tokio::process::{Child, Command};

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Local { pub gguf: PathBuf, pub server: Option<PathBuf>, pub gpu_layers: Option<i32>, pub template: Option<String>, pub args: Vec<String>, pub start_secs: Option<u64> }

impl Local {
    fn at_home(&self) -> Self {
        let full = |p: &std::path::Path| p.strip_prefix("~").map_or(p.into(), |r| dome_core::home().join(r));
        Local { gguf: full(&self.gguf), server: self.server.as_deref().map(full), template: self.template.as_deref().map(|t| full(t.as_ref()).to_string_lossy().into()), ..self.clone() }
    }
}

pub struct Server { child: Child, pub url: String }

impl Server {
    pub fn alive(&mut self) -> bool { matches!(self.child.try_wait(), Ok(None)) }
    pub async fn end(mut self) { let _ = self.child.kill().await; }
}

fn predicts(gguf: &std::path::Path) -> bool {
    use std::io::Read;
    let mut head = vec![];
    let read = std::fs::File::open(gguf).and_then(|f| f.take(1 << 16).read_to_end(&mut head));
    read.is_ok() && head.windows(20).any(|w| w == b"nextn_predict_layers")
}

pub fn command(l: &Local, port: u16, context: Option<u32>) -> Vec<String> {
    let mut a: Vec<String> = ["-m", &l.gguf.to_string_lossy(), "--host", "127.0.0.1", "--port", &port.to_string(), "--jinja", "-np", "2", "-kvu"].map(String::from).into();
    if let Some(c) = context { a.extend(["-c".into(), c.to_string()]) }
    a.extend(["-ngl".into(), l.gpu_layers.unwrap_or(99).to_string()]);
    if let Some(t) = &l.template { a.extend([if t.contains('/') { "--chat-template-file" } else { "--chat-template" }.into(), t.clone()]) }
    if !l.args.iter().any(|x| x == "--spec-type") && predicts(&l.gguf) { a.extend(["--spec-type".into(), "draft-mtp".into()]) }
    a.extend(l.args.iter().cloned());
    a
}

pub async fn start(l: &Local, context: Option<u32>, web: &reqwest::Client) -> Result<Server> {
    let bad = |t: String| Fault::new(Kind::Unready, t);
    let l = l.at_home();
    if !l.gguf.is_file() { return Err(bad(format!("there is no model file {}", l.gguf.display())).into()) }
    let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let program = l.server.clone().unwrap_or_else(|| "llama-server".into());
    let log = dome_core::state_dir().join("llama-server.log");
    let _ = std::fs::create_dir_all(dome_core::state_dir());
    let said = std::fs::File::create(&log).map_or_else(|_| Stdio::null(), Stdio::from);
    let mut run = if cfg!(target_os = "linux") { let mut c = Command::new("setpriv"); c.args(["--pdeathsig", "TERM"]).arg(&program); c } else { Command::new(&program) };
    let mut child = run.args(command(&l, port, context)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(said)
        .kill_on_drop(true).spawn().map_err(|e| bad(format!("{}: {e}", program.display())))?;
    let (url, end) = (format!("http://127.0.0.1:{port}"), Instant::now() + Duration::from_secs(l.start_secs.unwrap_or(120)));
    loop {
        if let Some(s) = child.try_wait()? { return Err(bad(format!("{} ended with {s}; {} says why", program.display(), log.display())).into()) }
        if web.get(format!("{url}/health")).send().await.is_ok_and(|r| r.status().is_success()) { return Ok(Server { child, url: format!("{url}/v1/") }) }
        if Instant::now() >= end { return Err(bad("it took too long to load".into()).into()) }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_in_the_home_folder_are_found() {
        let l = Local { gguf: "~/m.gguf".into(), server: Some("~/bin/llama-server".into()), template: Some("~/t.jinja".into()), ..Default::default() }.at_home();
        let home = dome_core::home();
        assert_eq!((l.gguf, l.server, l.template), (home.join("m.gguf"), Some(home.join("bin/llama-server")), Some(home.join("t.jinja").to_string_lossy().into())));
        let l = Local { server: Some("llama-server".into()), template: Some("chatml".into()), ..Default::default() };
        assert_eq!(l.at_home(), l);
    }
}
