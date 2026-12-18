pub mod audiogen;
pub mod coco;
pub mod grounding;
pub mod grounding_cache;
pub mod intents;
pub mod librispeech;
pub mod ocr;
pub mod onnx;
pub mod stt_cache;
pub mod wake_cache;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("LUPA_DATA").filter(|dir| !dir.is_empty()) {
        return PathBuf::from(dir);
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("lupa-data")
}

pub fn root() -> PathBuf {
    if let Some(dir) = std::env::var_os("LUPA_EVAL_DIR") {
        return PathBuf::from(dir);
    }
    data_dir().join("eval")
}

pub fn dir_size(path: &Path) -> u64 {
    let Ok(entry) = fs::metadata(path) else {
        return 0;
    };
    if entry.is_file() {
        return entry.len();
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| dir_size(&entry.path()))
        .sum()
}

pub(crate) fn http_get(url: &str) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(120))
        .build();
    let response = agent
        .get(url)
        .set("User-Agent", "lupa-eval/0.1")
        .call()
        .map_err(|e| format!("get {url}: {e}"))?;
    let mut reader = response.into_reader();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut reader, &mut bytes).map_err(|e| format!("read {url}: {e}"))?;
    Ok(bytes)
}

pub fn ensure_noise() -> Result<Vec<PathBuf>, String> {
    let dir = root().join("noise");
    let manifest = dir.join("manifest.json");
    if let Ok(text) = fs::read_to_string(&manifest)
        && let Ok(files) = serde_json::from_str::<Vec<String>>(&text)
        && !files.is_empty()
    {
        let paths: Vec<PathBuf> = files.iter().map(|file| dir.join(file)).collect();
        if paths.iter().all(|path| path.is_file()) {
            return Ok(paths);
        }
    }
    let csv = http_get("https://raw.githubusercontent.com/karolpiczak/ESC-50/master/meta/esc50.csv")?;
    let csv = String::from_utf8(csv).map_err(|e| format!("esc50 csv: {e}"))?;
    let wanted = ["rain", "wind", "keyboard_typing", "engine", "vacuum_cleaner"];
    let mut chosen: Vec<(String, String)> = Vec::new();
    for category in wanted {
        let found = csv.lines().skip(1).find_map(|line| {
            let mut fields = line.split(',');
            let filename = fields.next()?.to_string();
            let _fold = fields.next()?;
            let _target = fields.next()?;
            let cat = fields.next()?;
            (cat == category).then_some((filename, category.to_string()))
        });
        let Some(pair) = found else {
            return Err(format!("esc50 category missing: {category}"));
        };
        chosen.push(pair);
    }
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut names = Vec::new();
    for (filename, _) in &chosen {
        let bytes = http_get(&format!(
            "https://raw.githubusercontent.com/karolpiczak/ESC-50/master/audio/{filename}"
        ))?;
        let path = dir.join(filename);
        fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        names.push(filename.clone());
    }
    fs::write(
        &manifest,
        serde_json::to_string_pretty(&names).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("{}: {e}", manifest.display()))?;
    Ok(names.iter().map(|name| dir.join(name)).collect())
}

pub fn noise_clips() -> Result<Vec<Vec<f32>>, String> {
    ensure_noise()?
        .iter()
        .map(|path| crate::audio::decode_file(path))
        .collect()
}
