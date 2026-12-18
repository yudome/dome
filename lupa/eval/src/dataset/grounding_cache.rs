use std::fs;
use std::path::{Path, PathBuf};

use super::cache::{self, Key};

pub fn model_hash(files: &[(&str, &Path)]) -> Result<String, String> {
    cache::model_hash("grounding-model", files)
}

pub fn path_for(
    root: &Path,
    model_hash: &str,
    sample_key: &str,
    prompt: &str,
    grammar: &str,
    sampling: &str,
) -> PathBuf {
    Key::new("grounding")
        .field("model", model_hash)
        .field("sample", sample_key)
        .prompt(prompt, grammar, sampling)
        .path(root, "txt")
}

pub fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

pub fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lupa-grounding-cache-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn hash_follows_content_not_path() {
        let a_dir = temp_dir("a");
        let b_dir = temp_dir("b");
        fs::write(a_dir.join("model.gguf"), b"weights-v1").unwrap();
        fs::write(b_dir.join("model.gguf"), b"weights-v1").unwrap();
        let a = model_hash(&[("model", &a_dir.join("model.gguf"))]).unwrap();
        let b = model_hash(&[("model", &b_dir.join("model.gguf"))]).unwrap();
        assert_eq!(a, b);
        fs::write(a_dir.join("model.gguf"), b"weights-v2").unwrap();
        let changed = model_hash(&[("model", &a_dir.join("model.gguf"))]).unwrap();
        assert_ne!(a, changed);
        let _ = fs::remove_dir_all(&a_dir);
        let _ = fs::remove_dir_all(&b_dir);
    }

    #[test]
    fn key_and_roundtrip() {
        let root = temp_dir("roundtrip");
        let a = path_for(&root, "hash", "ssv2:1", "prompt", "grammar", "cfg");
        let b = path_for(&root, "hash", "ssv2:2", "prompt", "grammar", "cfg");
        let c = path_for(&root, "hash", "ssv2:1", "prompt", "grammar", "other");
        let d = path_for(&root, "hash", "ssv2:1", "prompt-v2", "grammar", "cfg");
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
        assert!(read(&a).is_none());
        write(&a, "{\"x\": 10, \"y\": 20}").unwrap();
        assert_eq!(read(&a).as_deref(), Some("{\"x\": 10, \"y\": 20}"));
        let _ = fs::remove_dir_all(&root);
    }
}
