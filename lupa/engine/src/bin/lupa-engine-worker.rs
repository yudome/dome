use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let start = if args.get(1).map(String::as_str) == Some("--worker") {
        2
    } else {
        1
    };
    let idle_ms = args
        .get(start)
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(60_000);
    let fds: Vec<i32> = args
        .iter()
        .skip(start + 1)
        .filter_map(|value| value.parse::<i32>().ok())
        .collect();
    if let Err(error) = lupa_engine::worker_run(Duration::from_millis(idle_ms), fds) {
        eprintln!("lupa-engine worker: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use lupa_engine::{BackendProvider, RealProvider};
    use lupa_eyes::Ep;
    use lupa_voice::ModelKind;

    #[test]
    fn worker_target_links_real_backends() {
        let provider: Box<dyn BackendProvider> =
            Box::new(RealProvider::new(Ep::Cpu, ModelKind::Linnet));
        let _ = provider.ears();
        let _ = provider.eyes();
        let _ = provider.omni();
    }
}
