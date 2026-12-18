use std::path::{Path, PathBuf};
use std::process::ExitCode;

use lupa_bench::baseline::Baseline;
use lupa_bench::report::{print_table, to_json};
use lupa_bench::runner;

const USAGE: &str = "usage: lupa-bench [--filter TEXT] [--json] [--require-all] [--update]

  --filter TEXT  run only metrics whose id contains TEXT
  --json         machine-readable results
  --require-all  fail on any skipped or incomplete metric (also LUPA_BENCH_REQUIRE_ALL=1)
  --update       ratchet and persist bench/lupa.json";

fn main() -> ExitCode {
    match run() {
        Ok(false) => ExitCode::SUCCESS,
        Ok(true) => ExitCode::FAILURE,
        Err(message) => {
            eprintln!("lupa-bench: {message}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<bool, String> {
    let mut filter: Option<String> = None;
    let mut json = false;
    let mut update = false;
    let mut require_all = env_flag("LUPA_BENCH_REQUIRE_ALL");
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--json" => json = true,
            "--update" => update = true,
            "--require-all" => require_all = true,
            "--filter" => filter = Some(arguments.next().ok_or_else(|| usage("--filter needs a value"))?),
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(false);
            }
            other => match other.strip_prefix("--filter=") {
                Some(value) => filter = Some(value.to_string()),
                None => return Err(usage(&format!("unknown argument {other}"))),
            },
        }
    }

    let path = baseline_path();
    let mut baseline = Baseline::load(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let reports = runner::run_all_with(filter.as_deref(), &baseline, require_all);
    let failed = runner::failed(&reports);
    if json {
        print!("{}", to_json(&reports));
    } else {
        print_table(&reports);
        println!();
        println!("{}", if failed { "bench over gate" } else { "bench within gates" });
    }
    if update {
        if failed {
            if !json {
                println!("baseline not updated: bench over gate");
            }
        } else {
            let previous = baseline.clone();
            runner::apply_update(&mut baseline, &reports);
            if baseline != previous {
                baseline.save(&path).map_err(|error| format!("{}: {error}", path.display()))?;
                if !json {
                    println!("baseline updated: {}", path.display());
                }
            }
        }
    }
    Ok(failed)
}

fn usage(message: &str) -> String {
    format!("{message}\n\n{USAGE}")
}

fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

fn baseline_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("bench").join("lupa.json")
}
