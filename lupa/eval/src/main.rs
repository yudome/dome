use std::process::ExitCode;

use lupa_eval::{format_table, run, write_json_report, Suite};

fn usage() -> String {
    "usage: lupa-eval [--suite stt|wake|vad|ocr|detector|icon|intents|llm|llm-gemma|memory|smartturn|omni-tier|screenspot-v2|screenspot-pro|osworld-g|ui-vision|grounding-mix|grounding|all] [--json]".to_string()
}

fn main() -> ExitCode {
    let mut selected = Suite::All;
    let mut json = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--suite" => {
                let Some(value) = args.next() else {
                    eprintln!("{}", usage());
                    return ExitCode::from(2);
                };
                let Some(suite) = Suite::parse(&value) else {
                    eprintln!("unknown suite: {value}\n{}", usage());
                    return ExitCode::from(2);
                };
                selected = suite;
            }
            "--json" => json = true,
            "--help" | "-h" => {
                println!("{}", usage());
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown argument: {other}\n{}", usage());
                return ExitCode::from(2);
            }
        }
    }
    let report = run(selected);
    if json {
        if let Err(error) = write_json_report(selected, &report) {
            eprintln!("json summary: {error}");
            return ExitCode::from(2);
        }
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("json: {error}");
                return ExitCode::from(2);
            }
        }
    } else {
        print!("{}", format_table(&report));
    }
    if report.failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
