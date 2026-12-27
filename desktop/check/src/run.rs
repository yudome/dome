use crate::{Limits, Problem, Rule};
use serde::Deserialize;
use std::{path::Path, process::Command};

#[derive(Clone, Debug, Deserialize)]
pub struct Measured { pub idle_draws: u32, pub frames: Vec<(String, f64)>, pub ram_mb: Option<f64>, pub software: bool }

fn ask(program: &Path, what: &str) -> Result<String, String> { asked(program, &[what]) }

fn asked(program: &Path, words: &[&str]) -> Result<String, String> {
    let done = Command::new(program).args(words).output().map_err(|e| format!("{}: {e}", program.display()))?;
    if !done.status.success() { return Err(format!("{} failed: {}", program.display(), String::from_utf8_lossy(&done.stderr).trim())) }
    Ok(String::from_utf8_lossy(&done.stdout).into_owned())
}

pub fn measure(program: &Path) -> Result<Measured, String> {
    let text = ask(program, "measure")?;
    text.lines().rev().find_map(|l| serde_json::from_str(l).ok()).ok_or_else(|| format!("{} measured nothing", program.display()))
}

const SCALES: [&str; 4] = ["1", "1.25", "1.5", "2"];

#[derive(Deserialize)]
struct Askew { part: String, what: String }

pub fn level(name: &str, program: &Path) -> Result<Vec<Problem>, String> {
    let mut out: Vec<Problem> = vec![];
    let said: Vec<_> = std::thread::scope(|s| SCALES.map(|scale| s.spawn(move || asked(program, &["level", "--scale", scale]))).into_iter().map(|t| t.join().unwrap()).collect());
    for text in said {
        for line in text?.lines() {
            let a: Askew = serde_json::from_str(line).map_err(|e| e.to_string())?;
            let at = format!("{name}#{}", a.part);
            if out.iter().all(|p| p.at != at) { out.push(Problem { rule: Rule::Askew, at, line: 0, what: a.what, instead: "`Box::center` with equal padding, or `Button`, and no `shift_x`, `shift_y` or `shift_up` to push it into place".into() }) }
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, Deserialize)]
pub struct Cost { pub part: String, pub build_ms: f64, pub draw_ms: f64, pub redraws: u32, pub ram: i64, pub grows: i64 }

pub fn blame(program: &Path) -> Result<Vec<Cost>, String> { ask(program, "blame")?.lines().map(|l| serde_json::from_str(l).map_err(|e| e.to_string())).collect() }

pub fn table(all: &[Cost]) -> String {
    let mut out = format!("{:>9} {:>9} {:>8} {:>9} {:>11}  part\n", "build ms", "draw ms", "redraws", "RAM KB", "grows");
    for c in all {
        let grows = if c.grows > 0 { format!("{} B/draw", c.grows) } else { "-".into() };
        out += &format!("{:>9.3} {:>9.3} {:>8} {:>9.1} {grows:>11}  {}\n", c.build_ms, c.draw_ms, c.redraws, c.ram as f64 / 1024.0, c.part);
    }
    out
}

pub fn judge(name: &str, m: &Measured, l: &Limits) -> Vec<Problem> {
    let problem = |rule, part: &str, what: String, instead: String| Problem { rule, at: if part.is_empty() { name.into() } else { format!("{name}#{part}") }, line: 0, what, instead };
    let mut out = vec![];
    if m.idle_draws > l.idle_draws {
        out.push(problem(Rule::Idle, "", format!("drew {} times in 2 s while nothing happened, the limit is {}", m.idle_draws, l.idle_draws), "`Motion` on a change, or `Shader` without `moving`".into()));
    }
    for (part, ms) in m.frames.iter().filter(|f| f.1 > l.frame_ms) {
        out.push(problem(Rule::FrameTime, part, format!("`{part}` takes {ms:.1} ms to draw, the limit is {} ms", l.frame_ms), "`Scroll` with fewer children, or a `Picture` decoded once and kept in the state".into()));
    }
    if let Some(mb) = m.ram_mb && mb > l.ram_mb {
        out.push(problem(Rule::Ram, "", format!("uses {mb:.0} MB of RAM, the limit is {:.0} MB", l.ram_mb), "`Picture::file` at the size it is shown, dropped once it is off screen".into()));
    }
    out
}
