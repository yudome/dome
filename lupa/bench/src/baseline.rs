use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::metrics::{Direction, Stat};

pub const VERSION: u32 = 1;

fn current_version() -> u32 {
    VERSION
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub value: f64,
    pub streak: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Baseline {
    #[serde(default = "current_version")]
    version: u32,
    pub entries: BTreeMap<String, Entry>,
}

impl Default for Baseline {
    fn default() -> Self {
        Self { version: VERSION, entries: BTreeMap::new() }
    }
}

impl Baseline {
    pub fn key(metric: &str, stat: Stat) -> String {
        format!("{metric}@{}", stat.as_str())
    }

    pub fn get(&self, metric: &str, stat: Stat) -> Option<&Entry> {
        self.entries.get(&Self::key(metric, stat))
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read_to_string(path) {
            Ok(body) => Self::from_json(&body).map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("tmp");
        fs::write(&temp, self.to_json())?;
        fs::rename(temp, path)
    }

    pub fn from_json(body: &str) -> Result<Self, String> {
        let baseline: Self = serde_json::from_str(body).map_err(|error| error.to_string())?;
        if baseline.version != VERSION {
            return Err(format!("unsupported baseline version {}", baseline.version));
        }
        Ok(baseline)
    }

    pub fn to_json(&self) -> String {
        let mut out = serde_json::to_string_pretty(self).expect("baseline serializes");
        out.push('\n');
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    GateMiss,
    Regression,
}

pub fn evaluate(direction: Direction, gate: f64, value: f64, baseline: Option<f64>) -> Verdict {
    let within_gate = match direction {
        Direction::Lower => value <= gate,
        Direction::Higher => value >= gate,
    };
    if !within_gate {
        return Verdict::GateMiss;
    }
    if let Some(baseline) = baseline {
        let regressed = match direction {
            Direction::Lower => value > baseline * 1.05,
            Direction::Higher => value < baseline * 0.95,
        };
        if regressed {
            return Verdict::Regression;
        }
    }
    Verdict::Pass
}

pub fn ratchet(direction: Direction, gate: f64, value: f64, entry: Option<Entry>) -> Entry {
    let previous = entry.unwrap_or(Entry { value, streak: 0 });
    let beats_gate = match direction {
        Direction::Lower => value <= gate * 0.8,
        Direction::Higher => value >= gate * 1.2,
    };
    if !beats_gate {
        return Entry { value: previous.value, streak: 0 };
    }
    let streak = previous.streak + 1;
    if streak < 3 {
        return Entry { value: previous.value, streak };
    }
    let tightened = match direction {
        Direction::Lower => previous.value.min(value),
        Direction::Higher => previous.value.max(value),
    };
    Entry { value: tightened, streak: 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratchet_tightens_after_three_runs() {
        let first = ratchet(Direction::Lower, 100.0, 70.0, None);
        assert_eq!(first, Entry { value: 70.0, streak: 1 });
        let second = ratchet(Direction::Lower, 100.0, 60.0, Some(first));
        assert_eq!(second, Entry { value: 70.0, streak: 2 });
        let third = ratchet(Direction::Lower, 100.0, 50.0, Some(second));
        assert_eq!(third, Entry { value: 50.0, streak: 0 });
    }

    #[test]
    fn ratchet_never_loosens() {
        let entry = Entry { value: 40.0, streak: 0 };
        let first = ratchet(Direction::Lower, 100.0, 75.0, Some(entry));
        assert_eq!(first.value, 40.0);
        let second = ratchet(Direction::Lower, 100.0, 75.0, Some(Entry { streak: 1, ..first }));
        assert_eq!(second.value, 40.0);
        let third = ratchet(Direction::Lower, 100.0, 75.0, Some(Entry { streak: 2, ..second }));
        assert_eq!(third.value, 40.0);
        assert_eq!(third.streak, 0);
    }

    #[test]
    fn ratchet_breaks_on_missed_streak() {
        let first = ratchet(Direction::Lower, 100.0, 70.0, None);
        let broken = ratchet(Direction::Lower, 100.0, 90.0, Some(first));
        assert_eq!(broken, Entry { value: 70.0, streak: 0 });
    }

    #[test]
    fn ratchet_higher_direction() {
        let first = ratchet(Direction::Higher, 300.0, 400.0, None);
        assert_eq!(first, Entry { value: 400.0, streak: 1 });
        let second = ratchet(Direction::Higher, 300.0, 450.0, Some(first));
        let third = ratchet(Direction::Higher, 300.0, 420.0, Some(second));
        assert_eq!(third, Entry { value: 420.0, streak: 0 });
    }

    #[test]
    fn gate_miss_fails() {
        assert_eq!(evaluate(Direction::Lower, 2.0, 2.5, None), Verdict::GateMiss);
        assert_eq!(evaluate(Direction::Higher, 300.0, 250.0, None), Verdict::GateMiss);
    }

    #[test]
    fn regression_over_five_percent_fails() {
        assert_eq!(evaluate(Direction::Lower, 100.0, 42.0, Some(40.0)), Verdict::Pass);
        assert_eq!(evaluate(Direction::Lower, 100.0, 42.1, Some(40.0)), Verdict::Regression);
        assert_eq!(evaluate(Direction::Higher, 300.0, 570.0, Some(600.0)), Verdict::Pass);
        assert_eq!(evaluate(Direction::Higher, 300.0, 569.0, Some(600.0)), Verdict::Regression);
    }

    #[test]
    fn json_round_trip() {
        let mut baseline = Baseline::default();
        baseline.entries.insert("wake.first_motion@p50".into(), Entry { value: 42.5, streak: 2 });
        baseline.entries.insert("hands.clicks_per_min@p50".into(), Entry { value: 640.0, streak: 0 });
        baseline.entries.insert("idle.rss@max".into(), Entry { value: 0.0001, streak: 1 });
        let body = baseline.to_json();
        assert_eq!(Baseline::from_json(&body).unwrap(), baseline);
    }

    #[test]
    fn json_rejects_garbage() {
        assert!(Baseline::from_json("not json").is_err());
        assert!(Baseline::from_json("{\"version\": 2, \"entries\": {}}").is_err());
        assert!(Baseline::from_json("{\"version\": 1}").is_err());
        assert!(Baseline::from_json("{\"version\": 1, \"entries\": {\"a@b\": {}}}").is_err());
    }

    #[test]
    fn save_and_load_round_trip() {
        let path = std::env::temp_dir().join(format!("lupa-bench-baseline-{}.json", std::process::id()));
        let mut baseline = Baseline::default();
        baseline.entries.insert("eyes.full_rescan@p99".into(), Entry { value: 6.25, streak: 1 });
        baseline.save(&path).unwrap();
        assert_eq!(Baseline::load(&path).unwrap(), baseline);
        fs::remove_file(&path).unwrap();
        assert_eq!(Baseline::load(&path).unwrap(), Baseline::default());
    }
}
