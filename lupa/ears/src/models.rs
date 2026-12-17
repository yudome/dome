use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::error::EarsError;

#[derive(Clone, Copy, Debug)]
pub struct ModelFile {
    pub rel: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

macro_rules! file {
    ($rel:expr, $url:expr, $size:literal, $sha:literal) => {
        ModelFile {
            rel: $rel,
            url: $url,
            size: $size,
            sha256: $sha,
        }
    };
}

pub const WAKE_FILES: &[ModelFile] = &[file!(
    "wake/hey_jarvis.onnx",
    "https://github.com/livekit/livekit-wakeword/releases/download/v2.2.0/hey_jarvis.onnx",
    7_406_177,
    "8b554c50809888ac14f67fa21acc3bd85e58f5678ee4f2be5d0041f9a2e62843"
)];

pub const VAD_FILES: &[ModelFile] = &[file!(
    "vad/silero_vad_16k_op15.onnx",
    "https://huggingface.co/istupakov/silero-vad-onnx/resolve/main/silero_vad_16k_op15.onnx",
    1_250_932,
    "59892301a48e373121ff29ef512598b4e5ff7ebba1a461e05d490fb3c21b354b"
)];

pub const EOT_FILES: &[ModelFile] = &[file!(
    "eot/smart-turn-v3.2-cpu.onnx",
    "https://huggingface.co/pipecat-ai/smart-turn-v3/resolve/main/smart-turn-v3.2-cpu.onnx",
    8_679_182,
    "2bb026316b14a660486a75b1733cd3fbab8c2fd0314dc9af7be49f8cca967e4f"
)];

#[derive(Clone, Debug)]
pub struct ModelPaths {
    pub root: PathBuf,
    pub wake: PathBuf,
    pub vad: PathBuf,
    pub smart_turn: PathBuf,
    pub earlybird: PathBuf,
    pub foreword: PathBuf,
}

fn foreword_rel(root: &Path, force_stock: bool) -> &'static str {
    if !force_stock && root.join("stt/foreword-lupa").is_dir() {
        "stt/foreword-lupa"
    } else {
        "stt/foreword-stock"
    }
}

impl ModelPaths {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let join = |rel: &str| root.join(rel);
        let wake_rel = if root.join("wake/hey_lupa.onnx").is_file() {
            "wake/hey_lupa.onnx"
        } else {
            WAKE_FILES[0].rel
        };
        let force_stock = std::env::var("LUPA_EARS_FOREWORD")
            .is_ok_and(|value| value.eq_ignore_ascii_case("stock"))
            || std::env::var_os("LUPA_EARS_FOREWORD_STOCK")
                .is_some_and(|value| !value.is_empty() && value != "0");
        let foreword_rel = foreword_rel(&root, force_stock);
        Self {
            wake: join(wake_rel),
            vad: join(VAD_FILES[0].rel),
            smart_turn: join(EOT_FILES[0].rel),
            earlybird: join("stt/earlybird-stock"),
            foreword: join(foreword_rel),
            root,
        }
    }

    pub fn use_stock_foreword(&mut self) {
        self.foreword = self.root.join("stt/foreword-stock");
    }

    pub fn default_root() -> PathBuf {
        if let Some(dir) = std::env::var_os("LUPA_MODELS_DIR") {
            return PathBuf::from(dir);
        }
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(|| PathBuf::from(".local/share"));
        base.join("lupa/models")
    }

    pub fn ensure(&self) -> Result<(), EarsError> {
        for files in [WAKE_FILES, VAD_FILES, EOT_FILES] {
            ensure_files(&self.root, files)?;
        }
        Ok(())
    }
}

impl Default for ModelPaths {
    fn default() -> Self {
        Self::new(Self::default_root())
    }
}

pub fn ensure_files(root: &Path, files: &[ModelFile]) -> Result<(), EarsError> {
    for file in files {
        let path = root.join(file.rel);
        if fs::metadata(&path).is_ok_and(|meta| meta.len() == file.size) {
            continue;
        }
        download_file(&path, file)?;
    }
    Ok(())
}

fn download_file(path: &Path, file: &ModelFile) -> Result<(), EarsError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("part");
    let result = (|| -> Result<(), EarsError> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(30))
            .build();
        let response = agent
            .get(file.url)
            .call()
            .map_err(|e| EarsError::Model(format!("get {}: {e}", file.url)))?;
        let mut reader = response.into_reader();
        let mut out = File::create(&tmp)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 256 * 1024];
        let mut total = 0u64;
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            total += n as u64;
        }
        out.flush()?;
        if total != file.size {
            return Err(EarsError::Model(format!(
                "{}: size {total}, expected {}",
                file.rel, file.size
            )));
        }
        let digest = hex(&hasher.finalize());
        if digest != file.sha256 {
            return Err(EarsError::Model(format!(
                "{}: sha256 {digest}, expected {}",
                file.rel, file.sha256
            )));
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_root_uses_env_or_home() {
        let root = ModelPaths::default_root();
        assert!(root.ends_with("lupa/models"));
        let paths = ModelPaths::new("/tmp/models");
        assert_eq!(paths.wake, Path::new("/tmp/models").join(WAKE_FILES[0].rel));
        assert_eq!(
            paths.foreword,
            Path::new("/tmp/models").join("stt/foreword-stock")
        );
    }

    #[test]
    fn foreword_resolves_lupa_then_stock() {
        let base = std::env::temp_dir().join(format!("lupa-ears-foreword-{}", std::process::id()));
        let lupa = base.join("stt/foreword-lupa");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&lupa).unwrap();
        let paths = ModelPaths::new(&base);
        assert!(paths.foreword.ends_with("stt/foreword-lupa"));
        assert_eq!(foreword_rel(&base, true), "stt/foreword-stock");
        fs::remove_dir_all(&lupa).unwrap();
        let mut paths = ModelPaths::new(&base);
        assert!(paths.foreword.ends_with("stt/foreword-stock"));
        paths.foreword = base.join("stt/foreword-lupa");
        paths.use_stock_foreword();
        assert!(paths.foreword.ends_with("stt/foreword-stock"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn file_tables_are_consistent() {
        let all = [WAKE_FILES, VAD_FILES, EOT_FILES];
        let mut rels = std::collections::HashSet::new();
        for files in all {
            for file in files {
                assert!(file.size > 0);
                assert_eq!(file.sha256.len(), 64);
                assert!(file.url.starts_with("https://"));
                assert!(rels.insert(file.rel), "duplicate {}", file.rel);
            }
        }
    }

    #[test]
    fn hex_encodes() {
        assert_eq!(hex(&[0, 15, 16, 255]), "000f10ff");
    }
}
