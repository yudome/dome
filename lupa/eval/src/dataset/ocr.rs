use std::fs;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use super::root;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OcrItem {
    pub image: String,
    pub text: String,
    pub font: String,
    pub size: u32,
}

pub fn dir() -> std::path::PathBuf {
    root().join("ocr")
}

pub fn ensure() -> Result<Vec<OcrItem>, String> {
    let dir = dir();
    let manifest = dir.join("manifest.jsonl");
    if let Ok(items) = load_manifest(&manifest)
        && !items.is_empty()
        && items.iter().all(|item| dir.join(&item.image).is_file())
    {
        return Ok(items);
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/render_ocr.py");
    let output = Command::new("python3")
        .arg(&script)
        .arg(&dir)
        .output()
        .map_err(|e| format!("python3: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "render_ocr.py failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    load_manifest(&manifest)
}

fn load_manifest(path: &Path) -> Result<Vec<OcrItem>, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).map_err(|e| format!("{}: {e}", path.display())))
        .collect()
}
