use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

const CACHE_VERSION: u32 = 1;

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn model_hash(files: &[(&str, &Path)]) -> Result<String, String> {
    let mut hasher = Sha256::new();
    hasher.update(b"lupa-grounding-model-v1\0");
    let mut buf = vec![0u8; 256 * 1024];
    for (role, path) in files {
        let metadata = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        hasher.update(role.as_bytes());
        hasher.update([0]);
        hasher.update(metadata.len().to_le_bytes());
        let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        loop {
            let read = file
                .read(&mut buf)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if read == 0 {
                break;
            }
            hasher.update(&buf[..read]);
        }
    }
    Ok(hex(&hasher.finalize()))
}

pub fn path_for(root: &Path, model_hash: &str, sample_key: &str, config: &str) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(CACHE_VERSION.to_le_bytes());
    hasher.update(model_hash.as_bytes());
    hasher.update([0]);
    hasher.update(sample_key.as_bytes());
    hasher.update([0]);
    hasher.update(config.as_bytes());
    root.join(format!("{}.txt", hex(&hasher.finalize())))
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
        let a = path_for(&root, "hash", "ssv2:1", "cfg");
        let b = path_for(&root, "hash", "ssv2:2", "cfg");
        let c = path_for(&root, "hash", "ssv2:1", "other");
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert!(read(&a).is_none());
        write(&a, "{\"x\": 10, \"y\": 20}").unwrap();
        assert_eq!(read(&a).as_deref(), Some("{\"x\": 10, \"y\": 20}"));
        let _ = fs::remove_dir_all(&root);
    }
}
