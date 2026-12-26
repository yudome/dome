mod alike;
mod code;
mod raw;
mod run;
mod tree;

pub use run::{Cost, Measured, blame, judge, level, measure, table};

use serde::Deserialize;
use std::{collections::HashSet, fmt, fs, path::{Path, PathBuf}};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum Rule { Rune, Raw, Copy, SameTree, Idle, FrameTime, Ram, Askew }

#[derive(Clone, Debug, PartialEq)]
pub struct Problem { pub rule: Rule, pub at: String, pub line: usize, pub what: String, pub instead: String }

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let line = if self.line > 0 { format!(":{}", self.line) } else { String::new() };
        write!(f, "{}{line}: {}\n    use instead: {}", self.at, self.what, self.instead)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Allow { pub rule: Rule, pub at: String, pub why: String }

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Limits { pub idle_draws: u32, pub frame_ms: f64, pub ram_mb: f64 }

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules { pub allow: Vec<Allow>, pub limits: Limits, pub software: Option<Limits> }

impl Rules {
    pub fn limits_on(&self, software: bool) -> &Limits { self.software.as_ref().filter(|_| software).unwrap_or(&self.limits) }

    pub fn read(path: &Path) -> Result<Rules, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let rules: Rules = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        match rules.allow.iter().find(|a| a.why.trim().is_empty()) { Some(a) => Err(format!("{}: the exception for {} needs a reason in `why`", path.display(), a.at)), None => Ok(rules) }
    }

    pub fn sift(&self, found: Vec<Problem>, mine: impl Fn(&Allow) -> bool) -> Result<Vec<Problem>, String> {
        let mut used = HashSet::new();
        let left = found.into_iter().filter(|p| {
            let hit = self.allow.iter().position(|a| a.rule == p.rule && a.at == p.at);
            hit.is_none_or(|i| { used.insert(i); false })
        }).collect();
        match self.allow.iter().enumerate().find(|(i, a)| mine(a) && !used.contains(i)) { Some((_, a)) => Err(format!("the exception for {} is no longer needed, remove it", a.at)), None => Ok(left) }
    }
}

pub(crate) fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut all: Vec<PathBuf> = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.map(|e| e.map(|e| e.path()).map_err(|e| e.to_string())).collect::<Result<_, _>>()?;
    all.sort();
    for p in all {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "target" || name == "seeded" || fs::read_to_string(p.join("Cargo.toml")).is_ok_and(|t| t.lines().any(|l| l.trim() == "[workspace]")) { continue }
        if p.is_dir() { walk(&p, out)? } else { out.push(p) }
    }
    Ok(())
}

pub fn code(root: &Path) -> Result<Vec<Problem>, String> {
    let mut paths = vec![];
    walk(root, &mut paths)?;
    let files = code::read(root, &paths)?;
    let mut found = raw::problems(root, &paths, &files)?;
    let parts = code::parts(&files);
    let copies = alike::problems(&files);
    let known: HashSet<String> = copies.iter().map(|p| p.at.clone()).collect();
    found.extend(copies);
    found.extend(tree::problems(&files, &parts).into_iter().filter(|p| !known.contains(&p.at)));
    found.sort_by(|a, b| (&a.at, a.line).cmp(&(&b.at, b.line)));
    Ok(found)
}
