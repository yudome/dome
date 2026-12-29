use check::{Allow, Limits, Problem, Rule, Rules, blame, code, judge, level, measure, table};
use std::{path::{Path, PathBuf}, process::Command, sync::{Mutex, OnceLock}};

const LIMITS: Limits = Limits { idle_draws: 0, frame_ms: 30.0, ram_mb: 300.0 };

fn check_root() -> PathBuf {
    if let Ok(path) = std::env::var("DOME_SEEDED") { return PathBuf::from(path); }
    let cwd = std::env::current_dir().unwrap();
    if cwd.join("tests/seeded").is_dir() { return cwd }
    if cwd.join("desktop/check/tests/seeded").is_dir() { return cwd.join("desktop/check") }
    cwd
}

fn seeded(name: &str) -> Vec<Problem> { code(&check_root().join("tests/seeded").join(name)).unwrap() }

fn seen(name: &str) -> Vec<(Rule, String, usize)> { seeded(name).into_iter().map(|p| (p.rule, p.at, p.line)).collect() }

fn at(rule: Rule, at: &str, line: usize) -> (Rule, String, usize) { (rule, at.into(), line) }

fn example(name: &str) -> PathBuf {
    let cwd = std::env::current_dir().unwrap();
    for base in [cwd.clone(), cwd.join("desktop/check"), cwd.join("_main/desktop/check")] {
        let candidate = base.join(name);
        if candidate.is_file() { return candidate }
    }
    if let Ok(base) = std::env::var("DOME_EXAMPLES") {
        let candidate = PathBuf::from(base).join(name);
        if candidate.is_file() { return candidate }
    }
    static BUILT: OnceLock<bool> = OnceLock::new();
    let manifest = std::env::var("CARGO_MANIFEST_DIR").map(PathBuf::from).unwrap_or_else(|_| check_root());
    let target = manifest.parent().unwrap().join("target");
    let build = || Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())).current_dir(&manifest).env("CARGO_TARGET_DIR", &target).args(["build", "--quiet", "--locked", "--examples"]).args((!cfg!(debug_assertions)).then_some("--release")).status().is_ok_and(|s| s.success());
    assert!(BUILT.get_or_init(build));
    let folder = target.join(if cfg!(debug_assertions) { "debug" } else { "release" }).join("examples");
    folder.join(name)
}

fn alone<T>(name: &str, work: impl FnOnce(&Path) -> T) -> T {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    work(&example(name))
}

fn ran(name: &str) -> Vec<Rule> {
    let measured = alone(name, |p| measure(p).unwrap());
    let found = judge(name, &measured, &LIMITS);
    assert!(found.iter().all(|p| !p.instead.is_empty()));
    found.into_iter().map(|p| p.rule).collect()
}

#[test]
fn clean_code_passes() { assert_eq!(seeded("clean"), []) }

#[test]
fn rune_outside_the_kit_is_caught() {
    assert_eq!(seen("rune"), [at(Rule::Rune, "shell/Cargo.toml", 0), at(Rule::Rune, "shell/src/direct.rs", 1), at(Rule::Rune, "shell/src/hidden.rs", 1), at(Rule::Rune, "shell/src/import.rs", 1)]);
}

#[test]
fn raw_looks_are_caught() {
    let color = |line| at(Rule::Raw, "shell/src/color.rs", line);
    assert_eq!(seen("raw"), [at(Rule::Raw, "shell/loose.wgsl", 0), color(1), color(2), color(3), at(Rule::Raw, "shell/src/shader.rs", 1), at(Rule::Raw, "shell/src/size.rs", 1)]);
}

#[test]
fn a_copy_names_the_first_one() {
    let found = seeded("copy");
    assert_eq!(found.len(), 1);
    assert!(found[0].rule == Rule::Copy && found[0].at == "shell/src/copy.rs#columns" && found[0].instead.contains("`spread` in kit/src/lib.rs:13"), "{found:?}");
}

#[test]
fn the_same_tree_names_the_part() {
    let found = seeded("tree");
    assert_eq!(found.len(), 1);
    assert!(found[0].rule == Rule::SameTree && found[0].at == "shell/src/battery.rs#battery" && found[0].instead.contains("`Meter::from` in kit/src/lib.rs"), "{found:?}");
}

#[test]
fn a_calm_shell_passes() { assert_eq!(ran("seeded-calm"), []) }

#[test]
fn what_sits_off_the_middle_is_caught() {
    let found = |name: &str| alone(name, |p| level(name, p).unwrap());
    assert_eq!(found("seeded-calm"), []);
    let off = found("seeded-askew");
    assert!(off.iter().all(|p| p.rule == Rule::Askew), "{off:?}");
    let lines: Vec<_> = off.iter().map(|p| (p.at.rsplit(':').next().unwrap(), p.what.split(" inside").next().unwrap())).collect();
    assert_eq!(lines, [("12 Text", "is 2.5 px too far down"), ("13 Icon", "is 1.9 px too far up"), ("14 Text", "is 2.1 px too far right"), ("15 Text", "is 1.5 px too far down")], "{off:?}");
}

#[test]
fn drawing_while_idle_is_caught() { assert!(ran("seeded-busy").contains(&Rule::Idle)) }

#[test]
fn slow_frames_are_caught() { assert_eq!(ran("seeded-slow"), [Rule::FrameTime]) }

#[test]
fn too_much_ram_is_caught() { assert_eq!(ran("seeded-heavy"), [Rule::Ram]) }

#[test]
fn drawing_without_a_graphics_card_has_its_own_limits() {
    let soft = Limits { frame_ms: 500.0, ..LIMITS };
    let rules = |software| Rules { allow: vec![], limits: LIMITS, software };
    assert_eq!((rules(Some(soft)).limits_on(true).frame_ms, rules(Some(soft)).limits_on(false).frame_ms), (500.0, 30.0));
    assert_eq!(rules(None).limits_on(true).frame_ms, 30.0);
}

#[test]
fn an_exception_hides_one_problem_and_must_be_needed() {
    let allow = |at: &str| Rules { allow: vec![Allow { rule: Rule::Copy, at: at.into(), why: "a test".into() }], limits: LIMITS, software: None };
    assert_eq!(allow("shell/src/copy.rs#columns").sift(seeded("copy"), |_| true), Ok(vec![]));
    assert!(allow("shell/src/gone.rs#columns").sift(seeded("copy"), |_| true).unwrap_err().contains("no longer needed"));
}

#[test]
fn blame_finds_the_slow_and_the_leaky_widget() {
    let all = alone("seeded-blame", |p| blame(p).unwrap());
    eprintln!("{}", table(&all));
    let slow = all.iter().max_by(|a, b| a.build_ms.total_cmp(&b.build_ms)).unwrap();
    assert!(slow.part.contains("seeded-blame.rs:19 Text") && slow.build_ms > 5.0);
    let leaks: Vec<_> = all.iter().filter(|c| c.grows > 1000).collect();
    assert!(leaks.len() == 1 && leaks[0].part.contains("seeded-blame.rs:20 Text") && (10_000..11_000).contains(&leaks[0].grows));
}

#[test]
fn blame_finds_what_never_rests() {
    let all = alone("seeded-busy", |p| blame(p).unwrap());
    eprintln!("{}", table(&all));
    let busy: Vec<_> = all.iter().filter(|c| c.redraws > 60).collect();
    assert!(busy.len() == 1 && busy[0].part.ends_with("Shader"));
}
