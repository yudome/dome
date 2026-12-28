use check::{Problem, Rule, Rules, blame, code, judge, level, measure, table};
use std::{env, path::{Path, PathBuf}, process::{Command, ExitCode, exit}};

const USE: &str = "use: check [--root FOLDER] [PROGRAM]... [run PROGRAM [ARGUMENTS]...] | check blame PROGRAM";

fn built(root: &Path, names: &[String], extra: &[&str]) -> Result<Vec<PathBuf>, String> {
    if let Some(dir) = env::var_os("DOME_GATE_BIN_DIR") {
        let folder = PathBuf::from(dir);
        return Ok(names.iter().map(|n| folder.join(n)).collect());
    }
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut build = Command::new(&cargo);
    build.current_dir(root).args(["build", "--release", "--quiet"]).args(extra);
    for n in names { build.args(["--bin", n]); }
    if !build.status().map_err(|e| e.to_string())?.success() { return Err("the build failed".into()) }
    let about = Command::new(&cargo).current_dir(root).args(["metadata", "--format-version=1", "--no-deps"]).output().map_err(|e| e.to_string())?;
    let about: serde_json::Value = serde_json::from_slice(&about.stdout).map_err(|e| e.to_string())?;
    let folder = PathBuf::from(about["target_directory"].as_str().ok_or("cargo named no target folder")?).join("release");
    Ok(names.iter().map(|n| folder.join(n)).collect())
}

fn is_run(rule: Rule) -> bool { matches!(rule, Rule::Idle | Rule::FrameTime | Rule::Ram | Rule::Askew) }

fn go() -> Result<Vec<Problem>, String> {
    let mut words = env::args().skip(1);
    let (mut root, mut names, mut start) = (PathBuf::from("."), vec![], None);
    while let Some(w) = words.next() {
        match w.as_str() {
            "--root" => root = words.next().ok_or(USE)?.into(),
            "blame" => {
                let program = built(&root, &[words.next().ok_or(USE)?], &["--workspace", "--features", "run/blame"])?;
                print!("{}", table(&blame(&program[0])?));
                exit(0);
            }
            "run" => { let name = words.next().ok_or(USE)?; names.push(name.clone()); start = Some((name, words.by_ref().collect::<Vec<_>>())) }
            w if w.starts_with('-') => return Err(format!("unknown word {w}\n{USE}")),
            _ => names.push(w),
        }
    }
    let rules = Rules::read(&root.join("allowed.toml"))?;
    let mut left = rules.sift(code(&root)?, |a| !is_run(a.rule))?;
    if !left.is_empty() || names.is_empty() { return Ok(left) }
    let programs = built(&root, &names, &[])?;
    let mut found = vec![];
    for (name, program) in names.iter().zip(&programs) {
        let m = measure(program)?;
        let slowest = m.frames.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map_or(String::new(), |(n, ms)| format!(", slowest {n} {ms:.2} ms"));
        eprintln!("{name}: {} draws while idle{slowest}{}", m.idle_draws, m.ram_mb.map_or(String::new(), |r| format!(", {r:.0} MB")));
        found.extend(judge(name, &m, rules.limits_on(m.software)));
        found.extend(level(name, program)?);
    }
    left = rules.sift(found, |a| is_run(a.rule) && names.iter().any(|n| a.at.split('#').next() == Some(n)))?;
    if left.is_empty() && let Some((name, args)) = start {
        let at = names.iter().position(|n| *n == name).unwrap();
        let done = Command::new(&programs[at]).args(args).status().map_err(|e| e.to_string())?;
        exit(done.code().unwrap_or(1));
    }
    Ok(left)
}

fn main() -> ExitCode {
    match go() {
        Ok(left) if left.is_empty() => { eprintln!("check passed"); ExitCode::SUCCESS }
        Ok(left) => { for p in &left { println!("{p}") } println!("{} to fix", left.len()); ExitCode::FAILURE }
        Err(why) => { eprintln!("{why}"); ExitCode::from(2) }
    }
}
