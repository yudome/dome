use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::Duration;

use lupa_engine::{EngineConfig, ProcessServer};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--worker") {
        let exe = match lupa_engine::worker_exe() {
            Ok(exe) => exe,
            Err(error) => {
                eprintln!("lupa-engine: {error}");
                std::process::exit(1);
            }
        };
        let error = Command::new(exe).args(args.iter().skip(1)).exec();
        eprintln!("lupa-engine: {error}");
        std::process::exit(1);
    }
    let mut config = EngineConfig {
        ep: lupa_eyes::Ep::from_env(),
        placement_overrides: lupa_engine::overrides_from_env(),
        ..EngineConfig::default()
    };
    if let Some(path) = std::env::var_os("LUPA_ENGINE_SOCKET") {
        config.socket = path.into();
    }
    if let Ok(ms) = std::env::var("LUPA_ENGINE_IDLE_MS")
        && let Ok(ms) = ms.parse::<u64>()
    {
        config.idle_timeout = Duration::from_millis(ms);
    }
    if let Ok(mb) = std::env::var("LUPA_VRAM_BUDGET_MB")
        && let Ok(mb) = mb.trim().parse::<u64>()
    {
        config.vram_budget_mb = mb;
    }
    let server = match ProcessServer::bind(config) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("lupa-engine: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = server.run() {
        eprintln!("lupa-engine: {error}");
        std::process::exit(1);
    }
}
