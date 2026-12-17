use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const CACHE_VERSION: u64 = 1;

fn mix(hash: &mut u64, bytes: &[u8]) {
    for &byte in bytes {
        *hash ^= u64::from(byte);
        *hash = hash.wrapping_mul(1099511628211);
    }
}

fn mix_file(hash: &mut u64, path: &Path) -> Result<(), String> {
    let metadata = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    mix(hash, path.to_string_lossy().as_bytes());
    mix(hash, &metadata.len().to_le_bytes());
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0u128, |duration| duration.as_nanos());
    mix(hash, &modified.to_le_bytes());
    Ok(())
}

pub fn path_for(root: &Path, model: &Path, audio: &Path) -> Result<PathBuf, String> {
    let mut hash = 14695981039346656037u64;
    mix(&mut hash, &CACHE_VERSION.to_le_bytes());
    mix_file(&mut hash, model)?;
    mix_file(&mut hash, audio)?;
    Ok(root.join(format!("{hash:016x}.bin")))
}

pub fn read(path: &Path) -> Option<Vec<f32>> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() % 4 != 0 {
        return None;
    }
    Some(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk))
            .collect(),
    )
}

pub fn write(path: &Path, scores: &[f32]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut bytes = Vec::with_capacity(scores.len() * 4);
    for &score in scores {
        bytes.extend_from_slice(&score.to_le_bytes());
    }
    fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}
