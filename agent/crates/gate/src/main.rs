use lupa_server::{Gate, PORT, keys::{CODE_SECS, Keys}, serve};
use std::{path::PathBuf, sync::Arc};
use tokio::net::TcpListener;

fn yudaemond() -> PathBuf { dome_core::runtime_dir().with_file_name("yudaemond.sock") }

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let keys = Keys::new(dome_core::state_dir().join("server"));
    match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => {
            let l = TcpListener::bind(("127.0.0.1", PORT)).await?;
            serve(Arc::new(Gate { keys, agent: dome_core::runtime_dir().join("agent.sock"), daemon: yudae_client::Client::new(yudaemond()), name: std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().into() }), l).await;
        }
        ["pair"] => println!("{}\n\nType this code in the Lupa app within {} minutes.", keys.code()?, CODE_SECS / 60),
        ["computers"] => for d in keys.devices()? { println!("{}  {}", d.id, d.name) },
        ["forget", id] => println!("{} can no longer connect.", keys.forget(id)?.name),
        _ => { eprintln!("usage: lupa-server [pair | computers | forget <id>]"); std::process::exit(2) }
    }
    Ok(())
}
