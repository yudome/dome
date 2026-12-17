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

pub fn model_hash(dir: &Path, files: &[&str]) -> Result<String, String> {
    let mut names = files.to_vec();
    names.sort_unstable();
    let mut hasher = Sha256::new();
    hasher.update(b"lupa-stt-model-v1\0");
    let mut buf = vec![0u8; 256 * 1024];
    for name in names {
        let path = dir.join(name);
        let metadata = fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update(metadata.len().to_le_bytes());
        let mut file = File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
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

pub fn path_for(
    root: &Path,
    model_hash: &str,
    utterance_id: &str,
    decode_config: &str,
) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(CACHE_VERSION.to_le_bytes());
    hasher.update(model_hash.as_bytes());
    hasher.update([0]);
    hasher.update(utterance_id.as_bytes());
    hasher.update([0]);
    hasher.update(decode_config.as_bytes());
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
