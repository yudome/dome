use dome_core::{Ctx, Result};
use serde::{Deserialize, Serialize};
use std::{io::Write, path::PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op { Mv { from: PathBuf, to: PathBuf }, Mkdir { path: PathBuf }, Trash { path: PathBuf } }

#[derive(Serialize, Deserialize)]
struct Line { b: u128, #[serde(flatten)] op: Op }

fn file(cx: &Ctx) -> PathBuf { cx.s.state_dir.join("agent/undo.jsonl") }

pub fn batch() -> u128 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() }

pub fn add(cx: &Ctx, b: u128, op: Op) -> Result<()> {
    let f = file(cx);
    std::fs::create_dir_all(f.parent().unwrap())?;
    let mut w = std::fs::OpenOptions::new().create(true).append(true).open(f)?;
    writeln!(w, "{}", serde_json::to_string(&Line { b, op })?)?;
    Ok(())
}

pub fn pop(cx: &Ctx) -> Result<Vec<Op>> {
    let f = file(cx);
    let lines: Vec<Line> = std::fs::read_to_string(&f).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let Some(last) = lines.last().map(|l| l.b) else { return Ok(vec![]) };
    let (keep, undo): (Vec<_>, Vec<_>) = lines.into_iter().partition(|l| l.b != last);
    std::fs::write(&f, keep.iter().map(|l| serde_json::to_string(l).unwrap() + "\n").collect::<String>())?;
    Ok(undo.into_iter().rev().map(|l| l.op).collect())
}
