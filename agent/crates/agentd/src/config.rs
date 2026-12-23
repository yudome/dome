use serde::Deserialize;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Config { pub mode: Mode, pub model: dome_llm::Config, pub session: Session, pub voice: Voice, pub eyes: Eyes, pub memory_dir: Option<PathBuf> }

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode { #[default] Think, Decide }

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Session { pub idle_secs: u64, pub max_steps: usize, pub confirm_secs: u64, pub recall: usize }
impl Default for Session { fn default() -> Self { Session { idle_secs: 300, max_steps: 8, confirm_secs: 10, recall: 4 } } }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Voice { pub model: Option<PathBuf>, pub vad: Option<PathBuf>, pub lang: Option<String> }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Eyes { pub detector: Option<PathBuf>, pub ocr_det: Option<PathBuf>, pub ocr_rec: Option<PathBuf>, pub max_width: Option<u32> }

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
        assert_eq!(c.mode, super::Mode::Think);
        let d: super::Config = toml::from_str("mode = \"decide\"").unwrap();
        assert_eq!(d.mode, super::Mode::Decide);
    }
}
