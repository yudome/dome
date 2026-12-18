use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

const CACHE_VERSION: u32 = 2;

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub struct Key {
    hasher: Sha256,
}

impl Key {
    pub fn new(kind: &str) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(CACHE_VERSION.to_le_bytes());
        hasher.update(kind.as_bytes());
        hasher.update([0]);
        Self { hasher }
    }

    pub fn field(mut self, name: &str, value: &str) -> Self {
        self.hasher.update(name.as_bytes());
        self.hasher.update([0]);
        self.hasher.update(value.as_bytes());
        self.hasher.update([0]);
        self
    }

    pub fn prompt(self, prompt: &str, grammar: &str, sampling: &str) -> Self {
        self.field("prompt", prompt)
            .field("grammar", grammar)
            .field("sampling", sampling)
    }

    fn file_bytes(mut self, role: &str, path: &Path) -> Result<Self, String> {
        let metadata = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.hasher.update(role.as_bytes());
        self.hasher.update([0]);
        self.hasher.update(metadata.len().to_le_bytes());
        let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let read = file.read(&mut buf).map_err(|e| format!("{}: {e}", path.display()))?;
            if read == 0 {
                break;
            }
            self.hasher.update(&buf[..read]);
        }
        Ok(self)
    }

    pub fn finish(self) -> String {
        hex(&self.hasher.finalize())
    }

    pub fn path(self, root: &Path, ext: &str) -> PathBuf {
        root.join(format!("{}.{ext}", self.finish()))
    }
}

pub fn model_hash(kind: &str, files: &[(&str, &Path)]) -> Result<String, String> {
    let mut key = Key::new(kind);
    for (role, path) in files {
        key = key.file_bytes(role, path)?;
    }
    Ok(key.finish())
}

pub fn file_identity(path: &Path) -> Result<String, String> {
    let metadata = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0u128, |duration| duration.as_nanos());
    Ok(format!("{}:{}:{}", path.display(), metadata.len(), modified))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path_for(prompt: &str, grammar: &str, sampling: &str, model: &str, sample: &str) -> PathBuf {
        Key::new("test")
            .field("model", model)
            .field("sample", sample)
            .prompt(prompt, grammar, sampling)
            .path(Path::new("/cache"), "txt")
    }

    #[test]
    fn changing_prompt_text_invalidates_key() {
        let original = path_for("prompt v1", "grammar", "temp=0", "model-v1", "item-1");
        let changed = path_for("prompt v2", "grammar", "temp=0", "model-v1", "item-1");
        assert_ne!(original, changed);
        assert_eq!(
            original,
            path_for("prompt v1", "grammar", "temp=0", "model-v1", "item-1")
        );
    }

    #[test]
    fn grammar_sampling_model_and_sample_change_key() {
        let original = path_for("prompt", "grammar", "temp=0", "model-v1", "item-1");
        assert_ne!(
            original,
            path_for("prompt", "grammar2", "temp=0", "model-v1", "item-1")
        );
        assert_ne!(
            original,
            path_for("prompt", "grammar", "temp=1", "model-v1", "item-1")
        );
        assert_ne!(
            original,
            path_for("prompt", "grammar", "temp=0", "model-v2", "item-1")
        );
        assert_ne!(
            original,
            path_for("prompt", "grammar", "temp=0", "model-v1", "item-2")
        );
    }

    #[test]
    fn model_hash_follows_content_not_path() {
        let first = std::env::temp_dir().join(format!("lupa-cache-model-first-{}", std::process::id()));
        let second = std::env::temp_dir().join(format!("lupa-cache-model-second-{}", std::process::id()));
        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&second);
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        fs::write(first.join("model.gguf"), b"weights-v1").unwrap();
        fs::write(second.join("model.gguf"), b"weights-v1").unwrap();
        let a = model_hash("model", &[("model", &first.join("model.gguf"))]).unwrap();
        let b = model_hash("model", &[("model", &second.join("model.gguf"))]).unwrap();
        assert_eq!(a, b);
        fs::write(first.join("model.gguf"), b"weights-v2").unwrap();
        let changed = model_hash("model", &[("model", &first.join("model.gguf"))]).unwrap();
        assert_ne!(a, changed);
        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&second);
    }
}
