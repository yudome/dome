use std::fs;
use std::path::{Path, PathBuf};

use super::cache::{self, Key};

pub fn model_hash(dir: &Path, files: &[&str]) -> Result<String, String> {
    let mut names = files.to_vec();
    names.sort_unstable();
    let paths: Vec<PathBuf> = names.iter().map(|name| dir.join(name)).collect();
    let refs: Vec<(&str, &Path)> = names
        .iter()
        .zip(&paths)
        .map(|(name, path)| (*name, path.as_path()))
        .collect();
    cache::model_hash("stt-model", &refs)
}

pub fn path_for(
    root: &Path,
    model_hash: &str,
    utterance_id: &str,
    decode_config: &str,
) -> PathBuf {
    Key::new("stt")
        .field("model", model_hash)
        .field("sample", utterance_id)
        .prompt("", "", decode_config)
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
            "lupa-stt-cache-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn model_hash_follows_content_not_path() {
        let first = temp_dir("first");
        let second = temp_dir("second");
        let files = ["encoder_step.onnx", "tokenizer.json"];
        for dir in [&first, &second] {
            fs::write(dir.join("encoder_step.onnx"), b"encoder-v1").unwrap();
            fs::write(dir.join("tokenizer.json"), b"tokens-v1").unwrap();
        }
        let a = model_hash(&first, &files).unwrap();
        let b = model_hash(&second, &files).unwrap();
        assert_eq!(a, b);
        fs::write(first.join("encoder_step.onnx"), b"encoder-v2").unwrap();
        assert_ne!(model_hash(&first, &files).unwrap(), a);
        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&second);
    }

    #[test]
    fn key_and_roundtrip() {
        let root = temp_dir("roundtrip");
        let model = model_hash(&root, &[]).unwrap();
        let a = path_for(&root, &model, "utt-1", "greedy");
        let b = path_for(&root, &model, "utt-2", "greedy");
        let c = path_for(&root, &model, "utt-1", "beam");
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert!(read(&a).is_none());
        write(&a, "hello there").unwrap();
        assert_eq!(read(&a).as_deref(), Some("hello there"));
        let _ = fs::remove_dir_all(&root);
    }
}
