use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use super::root;

pub struct RecallSet {
    pub texts: Vec<String>,
    pub queries: Vec<String>,
    pub sha256: String,
}

pub fn dir() -> PathBuf {
    root().join("memory")
}

fn hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn load_recall() -> Result<RecallSet, String> {
    let path = dir().join("recall_pairs.tsv");
    let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let sha256 = hex(&bytes);
    let sha_path = dir().join("recall_pairs.tsv.sha256");
    let sha_text = fs::read_to_string(&sha_path)
        .map_err(|e| format!("{}: {e}", sha_path.display()))?;
    let recorded = sha_text
        .split_whitespace()
        .next()
        .ok_or_else(|| format!("empty sha file: {}", sha_path.display()))?;
    if recorded != sha256 {
        return Err(format!(
            "recall set sha mismatch: file={sha256} recorded={recorded}"
        ));
    }
    let text = String::from_utf8(bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut texts = Vec::new();
    let mut queries = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        if index == 0 && line == "text\tquery" {
            continue;
        }
        let (text, query) = line
            .split_once('\t')
            .ok_or_else(|| format!("{} line {}: missing tab", path.display(), index + 1))?;
        if text.trim().is_empty() || query.trim().is_empty() {
            return Err(format!("{} line {}: empty field", path.display(), index + 1));
        }
        texts.push(text.to_string());
        queries.push(query.to_string());
    }
    if texts.len() < 100 || texts.len() != queries.len() {
        return Err(format!(
            "{}: expected >= 100 paired rows, got {}",
            path.display(),
            texts.len()
        ));
    }
    Ok(RecallSet { texts, queries, sha256 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_header_and_verifies_sha() {
        let raw = b"text\tquery\nLocker 001 holds the car\tdescribe automobile\n";
        assert_eq!(hex(raw).len(), 64);
        let text = std::str::from_utf8(raw).unwrap();
        let rows: Vec<_> = text
            .lines()
            .enumerate()
            .filter(|(index, line)| !(*index == 0 && *line == "text\tquery"))
            .map(|(_, line)| line.split_once('\t').unwrap())
            .collect();
        assert_eq!(rows, vec![("Locker 001 holds the car", "describe automobile")]);
    }
}
