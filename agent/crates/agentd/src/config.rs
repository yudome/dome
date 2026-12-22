use serde::Deserialize;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Config { pub model: dome_llm::Config, pub models: BTreeMap<String, dome_llm::Config>, pub session: Session, pub budget: Budget, pub eyes: Eyes, pub memory_dir: Option<PathBuf> }

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Session { pub idle_secs: u64, pub max_steps: usize, pub confirm_secs: u64, pub recall: usize, pub only_local: bool, pub shell: bool }
impl Default for Session { fn default() -> Self { Session { idle_secs: 300, max_steps: 8, confirm_secs: 60, recall: 4, only_local: false, shell: false } } }

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default)]
pub struct Budget { pub request_tokens: u64, pub day_tokens: u64 }
impl Default for Budget { fn default() -> Self { Budget { request_tokens: 300_000, day_tokens: 0 } } }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Eyes { pub detector: Option<PathBuf>, pub ocr_det: Option<PathBuf>, pub ocr_rec: Option<PathBuf>, pub lang: Option<String> }

impl Config {
    pub fn load() -> anyhow::Result<Self> {
        let p = dome_core::config_dir().join("agent.toml");
        let s = std::fs::read_to_string(&p).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?;
        Ok(toml::from_str(&s)?)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_example_config() {
        let c: super::Config = toml::from_str(include_str!("../../../config/agent.toml")).unwrap();
        assert!(!c.model.name.is_empty());
        assert_eq!(c.session.idle_secs, 300);
    }
}
