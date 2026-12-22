use dome_core::Usage;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Mutex, time::{SystemTime, UNIX_EPOCH}};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Day { day: u64, used: Usage }

pub struct Spend { path: PathBuf, now: Mutex<(Day, Usage)> }

fn day() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() / 86_400 }

impl Spend {
    pub fn open(path: PathBuf) -> Self {
        let d = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Spend { path, now: Mutex::new((d, Usage::default())) }
    }

    pub fn today(&self) -> Usage { let g = self.now.lock().unwrap(); if g.0.day == day() { g.0.used } else { Usage::default() } }

    pub fn add(&self, u: Usage) -> (Usage, Usage) {
        let mut g = self.now.lock().unwrap();
        if g.0.day != day() { g.0 = Day { day: day(), used: Usage::default() } }
        g.0.used += u;
        g.1 += u;
        let part = self.path.with_extension("part");
        let _ = std::fs::create_dir_all(self.path.parent().unwrap()).and_then(|_| std::fs::write(&part, serde_json::to_vec(&g.0).unwrap())).and_then(|_| std::fs::rename(&part, &self.path));
        (g.1, g.0.used)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_day_survives_a_restart_and_a_new_day_starts_at_zero() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("x/usage.json");
        Spend::open(p.clone()).add(Usage { calls: 1, input: 10, output: 5, ..Default::default() });
        let s = Spend::open(p.clone());
        assert_eq!(s.today().total(), 15);
        let (session, today) = s.add(Usage { input: 1, ..Default::default() });
        assert_eq!((session.total(), today.total()), (1, 16));
        std::fs::write(&p, r#"{"day":3,"used":{"input":99}}"#).unwrap();
        assert_eq!(Spend::open(p).today().total(), 0);
    }
}
