use anyhow::{Result, ensure};
use lupa_server::{Gate, PORT, away::Away, keys::{CODE_SECS, Keys}, serve};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::net::{TcpListener, TcpStream};

fn yudaemond() -> PathBuf { dome_core::runtime_dir().with_file_name("yudaemond.sock") }

async fn running() -> Result<()> {
    if TcpStream::connect(("127.0.0.1", PORT)).await.is_ok() { return Ok(()) }
    let _ = tokio::process::Command::new("systemctl").args(["--user", "enable", "--now", "lupa-server.service"]).output().await;
    for _ in 0..50 {
        if TcpStream::connect(("127.0.0.1", PORT)).await.is_ok() { return Ok(()) }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    anyhow::bail!("lupa-server is not running and could not be started")
}

#[tokio::main]
async fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dir = dome_core::state_dir().join("server");
    let (keys, away) = (Keys::new(dir.clone()), Away::new(dir));
    match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => {
            let l = TcpListener::bind(("127.0.0.1", PORT)).await?;
            tokio::spawn(away.keep(PORT));
            serve(Arc::new(Gate { keys, agent: dome_core::runtime_dir().join("agent.sock"), daemon: yudae_client::Client::new(yudaemond()), name: std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().into() }), l).await;
        }
        ["code"] => { running().await?; println!("{}", keys.code()?) }
        ["pair"] => {
            running().await?;
            away.open()?;
            if away.address().is_none() { eprintln!("Opening an address for this PC, the first time takes a minute or two.") }
            let address = away.ready().await?;
            println!("In the Lupa app on the other computer, type:\n\nAddress  {address}\nCode     {}\n\nThe code works once, for {} minutes.", keys.code()?, CODE_SECS / 60)
        }
        ["pair", "list"] => {
            let all = keys.devices()?;
            if all.is_empty() { println!("No computers are paired.") }
            for d in all { println!("{}  {}", d.id, d.name) }
        }
        ["pair", "remove", id] => println!("{} can no longer connect.", keys.forget(id)?.name),
        ["pair", "off"] => { away.close()?; println!("This PC can no longer be reached from other computers. Run \"lupa pair\" to open it again.") }
        _ => { ensure!(false, "usage: lupa pair [list | remove <id> | off]") }
    }
    Ok(())
}
