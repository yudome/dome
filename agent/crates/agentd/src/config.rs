use serde::Deserialize;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Config { pub model: dome_llm::Config, pub models: BTreeMap<String, dome_llm::Config>, pub session: Session, pub budget: Budget, pub eyes: Eyes, pub memory_dir: Option<PathBuf>, pub models_dir: Option<PathBuf> }

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Session { pub idle_secs: u64, pub max_steps: usize, pub confirm_secs: u64, pub recall: usize, pub only_local: bool, pub shell: bool, pub code: bool }
impl Default for Session { fn default() -> Self { Session { idle_secs: 300, max_steps: 8, confirm_secs: 60, recall: 4, only_local: false, shell: false, code: false } } }

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default)]
pub struct Budget { pub request_tokens: u64, pub day_tokens: u64 }
impl Default for Budget { fn default() -> Self { Budget { request_tokens: 300_000, day_tokens: 0 } } }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Eyes { pub detector: Option<PathBuf>, pub ocr: Option<PathBuf>, pub lang: Option<String> }

impl Config {
    pub fn load() -> anyhow::Result<Self> {
        let p = dome_core::config_dir().join("agent.toml");
        let s = std::fs::read_to_string(&p).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?;
        let mut c: Self = toml::from_str(&s)?;
        let dir = c.models_dir.clone().unwrap_or_else(|| dome_core::data_dir().join("models/llm"));
        c.found(&dir.strip_prefix("~").map(|r| dome_core::home().join(r)).unwrap_or(dir.clone()));
        Ok(c)
    }

    pub fn found(&mut self, dir: &std::path::Path) {
        let base = std::iter::once(&self.model).chain(self.models.values()).find(|m| m.local.is_some()).cloned().unwrap_or_default();
        let known: Vec<_> = std::iter::once(&self.model).chain(self.models.values()).filter_map(|m| Some(m.local.as_ref()?.gguf.file_name()?.to_owned())).collect();
        for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            let (Some(file), Some(stem)) = (p.file_name(), p.file_stem().and_then(|s| s.to_str())) else { continue };
            if p.extension().is_none_or(|x| x != "gguf") || stem.starts_with("mmproj") || known.iter().any(|k| k == file) { continue }
            let mut local = base.local.clone().unwrap_or_default();
            local.gguf = p.clone();
            local.template = None;
            self.models.entry(stem.into()).or_insert(dome_llm::Config { name: stem.into(), context: base.context.or(Some(16384)), local: Some(local), ..Default::default() });
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn model_files_in_the_folder_are_offered() {
        let d = tempfile::tempdir().unwrap();
        for f in ["a.gguf", "b.gguf", "mmproj-b.gguf", "notes.txt"] { std::fs::write(d.path().join(f), "").unwrap() }
        let mut c: super::Config = toml::from_str("[model]\nname = \"a\"\ncontext = 4096\nlocal = { gguf = \"~/x/a.gguf\", gpu_layers = 20, template = \"chatml\", args = [\"-fa\", \"on\"] }").unwrap();
        c.found(d.path());
        assert_eq!(c.models.keys().collect::<Vec<_>>(), ["b"]);
        let b = &c.models["b"];
        let l = b.local.as_ref().unwrap();
        assert_eq!((b.context, l.args.len(), l.gpu_layers, &l.template, &l.gguf), (Some(4096), 2, Some(20), &None, &d.path().join("b.gguf")));
    }

    #[test]
    fn parses_example_config() {
        let c: super::Config = toml::from_str(include_str!("../../../config/agent.toml")).unwrap();
        assert!(!c.model.name.is_empty());
        assert_eq!(c.session.idle_secs, 300);
    }
}
