use std::fs;
use std::path::{Path, PathBuf};

use super::cache::{self, Key};

pub fn path_for(root: &Path, model: &Path, audio: &Path) -> Result<PathBuf, String> {
    let model = cache::file_identity(model)?;
    let audio = cache::file_identity(audio)?;
    Ok(Key::new("wake")
        .field("model", &model)
        .field("sample", &audio)
        .prompt("", "", "")
        .path(root, "bin"))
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
