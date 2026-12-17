use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{http_get, root};

pub const SUBSET_SIZE: usize = 200;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Utterance {
    pub id: String,
    pub text: String,
    pub file: String,
}

pub fn dir(split: &str) -> PathBuf {
    root().join("librispeech").join(split)
}

pub fn ensure(split: &str) -> Result<Vec<Utterance>, String> {
    let dir = dir(split);
    let manifest = dir.join("manifest.json");
    if let Ok(text) = fs::read_to_string(&manifest)
        && let Ok(items) = serde_json::from_str::<Vec<Utterance>>(&text)
        && items.len() >= SUBSET_SIZE
        && items.iter().all(|item| dir.join(&item.file).is_file())
    {
        return Ok(items);
    }
    let config = match split {
        "test-clean" => "clean",
        "test-other" => "other",
        other => return Err(format!("unknown librispeech split: {other}")),
    };
    let base = format!(
        "https://datasets-server.huggingface.co/rows?dataset=openslr/librispeech_asr&config={config}&split=test"
    );
    let first_url = format!("{base}&offset=0&length=100");
    let first = fetch_rows(&first_url)?;
    let total = first
        .get("num_rows_total")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as usize;
    if total < SUBSET_SIZE {
        return Err(format!("librispeech {split} too small: {total}"));
    }
    let second_url = format!("{base}&offset={}&length=100", total / 2);
    let second = fetch_rows(&second_url)?;
    let mut rows = Vec::new();
    for value in [first, second] {
        let entries = value
            .get("rows")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| format!("librispeech {split}: malformed rows response"))?;
        for entry in entries {
            let row = entry.get("row").ok_or_else(|| "row missing".to_string())?;
            let id = row.get("id").and_then(serde_json::Value::as_str).ok_or("id missing")?.to_string();
            let text = row.get("text").and_then(serde_json::Value::as_str).ok_or("text missing")?.to_string();
            let src = row
                .pointer("/audio/0/src")
                .and_then(serde_json::Value::as_str)
                .ok_or("audio src missing")?
                .to_string();
            if id.is_empty()
                || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                return Err(format!("librispeech {split}: unsafe id {id:?}"));
            }
            rows.push((id, text, src));
        }
    }
    rows.truncate(SUBSET_SIZE);
    if rows.len() < SUBSET_SIZE {
        return Err(format!("librispeech {split}: got {} rows", rows.len()));
    }
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut items = Vec::with_capacity(rows.len());
    for (id, text, src) in rows {
        let file = format!("{id}.flac");
        let path = dir.join(&file);
        if !path.is_file() {
            let bytes = http_get(&src)?;
            fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        items.push(Utterance { id, text, file });
    }
    fs::write(
        &manifest,
        serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("{}: {e}", manifest.display()))?;
    Ok(items)
}

fn fetch_rows(url: &str) -> Result<serde_json::Value, String> {
    let bytes = http_get(url)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("librispeech rows json: {e}"))
}

pub fn decode(path: &Path) -> Result<Vec<f32>, String> {
    crate::audio::decode_file(path)
}
