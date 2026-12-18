use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use super::{ensure_noise, librispeech, noise_clips, root};
use crate::audio::{self, Rng};

const WAKE_DATASET_VERSION: u32 = 4;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WakeItem {
    pub kind: String,
    pub text: String,
    pub file: String,
    pub seconds: f64,
    #[serde(default)]
    pub onset: Option<f64>,
    #[serde(default)]
    pub offset: Option<f64>,
    #[serde(default)]
    pub voice: String,
    #[serde(default)]
    pub condition: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub category: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WakeManifest {
    #[serde(default)]
    pub version: u32,
    pub phrase: String,
    pub items: Vec<WakeItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VadItem {
    pub file: String,
    pub seconds: f64,
    pub speech: Vec<[f64; 2]>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VadManifest {
    pub items: Vec<VadItem>,
}

const EOT_DATASET_VERSION: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EotItem {
    pub id: String,
    pub split: String,
    pub label: String,
    pub file: String,
    pub seconds: f64,
    pub source: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EotManifest {
    pub version: u32,
    pub items: Vec<EotItem>,
}

const VOICES: &[&str] = &[
    "en-us",
    "en-gb",
    "en-gb-x-rp",
    "en-gb-scotland",
    "en-us+f2",
    "en-gb+f3",
];

const SPEEDS: &[u32] = &[130, 150, 175, 195];
const PITCHES: &[u32] = &[35, 50, 65];

const VAD_TEXTS: &[&str] = &[
    "The quick brown fox jumps over the lazy dog while the morning sun rises above the quiet hills.",
    "Please open the file manager and locate the latest project folder in the documents directory.",
    "Today we are testing voice activity detection across several sentences spoken at different speeds.",
    "Computer use agents combine perception with careful action and verify every important step.",
    "A steady stream of words keeps the speech detector active until the speaker pauses for silence.",
    "Local models run on consumer hardware and should respond quickly enough to feel immediate.",
    "The calendar shows three meetings in the afternoon and a reminder to call the office tomorrow.",
    "Save your work often and check that the output matches what the user asked for at the end.",
];

fn voiced_params(index: usize) -> (&'static str, u32, u32) {
    (
        VOICES[index % VOICES.len()],
        SPEEDS[(index / VOICES.len()) % SPEEDS.len()],
        PITCHES[index % PITCHES.len()],
    )
}

fn padded(clip: &[f32], lead: f64, trail: f64) -> Vec<f32> {
    audio::concat(&[&audio::silence(lead), clip, &audio::silence(trail)])
}

fn mix_in(rng: &mut Rng, noise: &[Vec<f32>], speech: &[f32]) -> Vec<f32> {
    let snrs = [10.0, 15.0, 20.0];
    let clip = if noise.is_empty() {
        return speech.to_vec();
    } else {
        noise[(rng.next_u64() as usize) % noise.len()].as_slice()
    };
    let snr = rng.pick(&snrs);
    audio::mix_noise(speech, clip, snr)
}

fn wake_python() -> PathBuf {
    if let Some(path) = std::env::var_os("LUPA_EVAL_PYTHON") {
        return PathBuf::from(path);
    }
    let venv = lupa_core::paths::train().join("earlybird/venv/bin/python");
    if venv.is_file() {
        venv
    } else {
        PathBuf::from("python3")
    }
}

pub fn ensure_wake(phrase: &str) -> Result<WakeManifest, String> {
    let dir = root().join("wake");
    let manifest_path = dir.join("manifest.json");
    if let Ok(text) = fs::read_to_string(&manifest_path)
        && let Ok(manifest) = serde_json::from_str::<WakeManifest>(&text)
        && manifest.version == WAKE_DATASET_VERSION
        && manifest.phrase == phrase
        && !manifest.items.is_empty()
        && manifest.items.iter().all(|item| dir.join(&item.file).is_file())
    {
        return Ok(manifest);
    }
    let existing = fs::read_to_string(&manifest_path)
        .ok()
        .and_then(|text| serde_json::from_str::<WakeManifest>(&text).ok());
    let reuse = existing.as_ref().is_some_and(|manifest| {
        manifest.phrase == phrase
            && manifest.items.iter().any(|item| item.kind == "pos")
            && manifest
                .items
                .iter()
                .filter(|item| matches!(item.kind.as_str(), "pos" | "adversarial"))
                .all(|item| dir.join(&item.file).is_file())
    });
    ensure_noise()?;
    for split in ["test-clean", "test-other"] {
        librispeech::ensure(split)
            .map_err(|e| format!("wake speech negatives ({split}): {e}"))?;
    }
    if !reuse {
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/make_wake_dataset.py");
    let python = wake_python();
    let mut command = Command::new(&python);
    command.arg(&script).arg(&dir).arg("--phrase").arg(phrase);
    let output = command
        .output()
        .map_err(|e| format!("run {}: {e}", python.display()))?;
    if !output.status.success() {
        return Err(format!(
            "wake dataset prep failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let text = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", manifest_path.display()))
}

pub fn ensure_vad() -> Result<VadManifest, String> {
    let dir = root().join("vad");
    let manifest_path = dir.join("manifest.json");
    if let Ok(text) = fs::read_to_string(&manifest_path)
        && let Ok(manifest) = serde_json::from_str::<VadManifest>(&text)
        && !manifest.items.is_empty()
        && manifest.items.iter().all(|item| dir.join(&item.file).is_file())
    {
        return Ok(manifest);
    }
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let noise = noise_clips()?;
    let mut rng = Rng::new(0x5eed_0003);
    let mut items = Vec::new();
    let mut counter = 0usize;
    for (index, text) in VAD_TEXTS.iter().enumerate() {
        let (voice, speed, pitch) = voiced_params(index);
        let speech = audio::espeak(text, voice, speed, pitch)?;
        let lead = 0.8;
        let speech_end = lead + speech.len() as f64 / audio::RATE as f64;
        let mut samples = padded(&speech, lead, 0.8);
        if index % 2 == 1 {
            samples = mix_in(&mut rng, &noise, &samples);
        }
        let file = format!("speech_{counter:03}.wav");
        counter += 1;
        let seconds = samples.len() as f64 / audio::RATE as f64;
        audio::write_wav(&dir.join(&file), &samples)?;
        items.push(VadItem {
            file,
            seconds,
            speech: vec![[lead, speech_end]],
        });
    }
    for _ in 0..2 {
        let samples = audio::silence(4.0);
        let file = format!("quiet_{counter:03}.wav");
        counter += 1;
        let seconds = samples.len() as f64 / audio::RATE as f64;
        audio::write_wav(&dir.join(&file), &samples)?;
        items.push(VadItem {
            file,
            seconds,
            speech: Vec::new(),
        });
    }
    for index in 0..2 {
        let clip = &noise[index % noise.len()];
        let offset = (index * 1709) % clip.len().max(1);
        let mut samples = Vec::with_capacity(audio::RATE as usize * 4);
        for step in 0..audio::RATE as usize * 4 {
            samples.push(clip[(offset + step) % clip.len()]);
        }
        let file = format!("noise_{counter:03}.wav");
        counter += 1;
        let seconds = samples.len() as f64 / audio::RATE as f64;
        audio::write_wav(&dir.join(&file), &samples)?;
        items.push(VadItem {
            file,
            seconds,
            speech: Vec::new(),
        });
    }
    let manifest = VadManifest { items };
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    Ok(manifest)
}

pub fn ensure_eot() -> Result<EotManifest, String> {
    let dir = root().join("smartturn");
    let manifest_path = dir.join("manifest.json");
    let text = fs::read_to_string(&manifest_path).map_err(|e| {
        format!(
            "{}: {e}; run eval/scripts/fetch_smartturn.py",
            manifest_path.display()
        )
    })?;
    let manifest: EotManifest = serde_json::from_str(&text)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    if manifest.version != EOT_DATASET_VERSION {
        return Err(format!(
            "smartturn manifest version {} != {EOT_DATASET_VERSION}; run eval/scripts/fetch_smartturn.py",
            manifest.version
        ));
    }
    if manifest.items.is_empty() {
        return Err("smartturn manifest has no items; run eval/scripts/fetch_smartturn.py".to_string());
    }
    if let Some(missing) = manifest
        .items
        .iter()
        .find(|item| !dir.join(&item.file).is_file())
    {
        return Err(format!(
            "missing smartturn audio {}; run eval/scripts/fetch_smartturn.py",
            dir.join(&missing.file).display()
        ));
    }
    Ok(manifest)
}

pub fn path_of(dir_name: &str, file: &str) -> PathBuf {
    root().join(dir_name).join(file)
}
