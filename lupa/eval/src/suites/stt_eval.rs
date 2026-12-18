use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use lupa_ears::predictive::PredictiveStt;
use lupa_intents::{
    ArgSpec, Command, CommandId, LanguagePack, Matcher, Phrase, Registry, Source, VocabKind,
    Vocabulary,
};
use serde::Deserialize;

use super::{Skip, SuiteOutput, SuiteResult};
use crate::audio;
use crate::dataset::stt_cache;
use crate::metrics;

const CORE_COMMANDS: &[(&str, ArgSpec, &[&str])] = &[
    ("click", ArgSpec::Target, &["click"]),
    ("open", ArgSpec::Target, &["open"]),
    ("close", ArgSpec::Target, &["close"]),
    ("type", ArgSpec::Target, &["type"]),
    ("search", ArgSpec::Target, &["search"]),
    ("select", ArgSpec::Target, &["select"]),
    ("scroll", ArgSpec::Target, &["scroll"]),
    ("delete", ArgSpec::Target, &["delete"]),
    ("press", ArgSpec::Number, &["press"]),
    ("undo", ArgSpec::None, &["undo"]),
    ("stop", ArgSpec::None, &["stop"]),
    ("cancel", ArgSpec::None, &["cancel"]),
    ("send", ArgSpec::None, &["send"]),
    ("confirm", ArgSpec::None, &["go"]),
    ("drag", ArgSpec::Target, &["drag"]),
];

const VOCAB_TEXT: &str = include_str!("../../data/core_vocab.txt");

const MODEL_FILES: &[&str] = &[
    "encoder_step.onnx",
    "cross_kv.onnx",
    "decoder_step.onnx",
    "tokenizer.json",
];

const STT_DECODE_CONFIG: &str = "predictive-greedy-chunk1280-min0.24-tok6.5";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModelId {
    ForewordLupa,
    ForewordStock,
}

impl ModelId {
    const ALL: [Self; 2] = [Self::ForewordLupa, Self::ForewordStock];

    const fn name(self) -> &'static str {
        match self {
            Self::ForewordLupa => "foreword-lupa",
            Self::ForewordStock => "foreword-stock",
        }
    }

    fn eval_model(self, root: &Path) -> EvalModel {
        match self {
            Self::ForewordLupa => EvalModel::Predictive {
                label: self.name(),
                dir: root.join("foreword-lupa"),
            },
            Self::ForewordStock => EvalModel::Predictive {
                label: self.name(),
                dir: root.join("foreword-stock"),
            },
        }
    }
}

#[derive(Clone)]
enum EvalModel {
    Predictive { label: &'static str, dir: PathBuf },
}

impl EvalModel {
    fn label(&self) -> &'static str {
        match self {
            Self::Predictive { label, .. } => label,
        }
    }

    fn dir(&self) -> &Path {
        match self {
            Self::Predictive { dir, .. } => dir,
        }
    }
}

#[derive(Clone)]
struct TranscriptCache {
    root: PathBuf,
    model_hash: String,
}

impl TranscriptCache {
    fn path_for(&self, utterance_id: &str) -> PathBuf {
        stt_cache::path_for(
            &self.root,
            &self.model_hash,
            utterance_id,
            STT_DECODE_CONFIG,
        )
    }
}

enum ModelEngine {
    Predictive(Box<PredictiveStt>),
}

impl ModelEngine {
    fn load(model: &EvalModel) -> Result<Self, String> {
        match model {
            EvalModel::Predictive { label, dir } => {
                let stt = PredictiveStt::new(dir)
                    .map_err(|e| format!("load {label} model at {}: {e}", dir.display()))?;
                Ok(Self::Predictive(Box::new(stt)))
            }
        }
    }

    fn transcribe(&mut self, samples: &[f32]) -> Result<String, String> {
        match self {
            Self::Predictive(stt) => transcribe_predictive(stt, samples),
        }
    }
}

#[derive(Clone, Deserialize)]
struct Row {
    id: String,
    audio: String,
    text: String,
}

#[derive(Clone, Default)]
struct CommandCounts {
    eligible: [usize; 2],
    correct: [usize; 2],
}

#[derive(Clone, PartialEq, Eq)]
struct ScoredMatch {
    command: String,
    target: Option<String>,
    number: Option<u32>,
    unambiguous: bool,
}

fn data_root() -> PathBuf {
    lupa_core::paths::train().join("earlybird/data")
}

fn models_root() -> PathBuf {
    lupa_core::paths::models().join("stt")
}

fn model_problem(model: &EvalModel) -> Option<String> {
    match model {
        EvalModel::Predictive { label, dir } => {
            for file in MODEL_FILES {
                let path = dir.join(file);
                if !path.is_file() {
                    return Some(format!("missing {label} model file: {}", path.display()));
                }
            }
            None
        }
    }
}

fn require_set(dir: &Path) -> Result<(), Skip> {
    let manifest = dir.join("manifest.jsonl");
    if !manifest.is_file() {
        return Err(Skip::new(format!(
            "missing earlybird held-out manifest: {}",
            manifest.display()
        )));
    }
    let audio_dir = dir.join("audio");
    if !audio_dir.is_dir() {
        return Err(Skip::new(format!(
            "missing earlybird held-out audio directory: {}",
            audio_dir.display()
        )));
    }
    Ok(())
}

fn load_rows(dir: &Path) -> Result<Vec<Row>, Skip> {
    let path = dir.join("manifest.jsonl");
    let text = fs::read_to_string(&path).map_err(|e| {
        Skip::new(format!(
            "missing earlybird held-out manifest: {}: {e}",
            path.display()
        ))
    })?;
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row: Row = serde_json::from_str(line).map_err(|e| {
            Skip::new(format!(
                "bad earlybird manifest {} line {}: {e}",
                path.display(),
                index + 1
            ))
        })?;
        rows.push(row);
    }
    if rows.is_empty() {
        return Err(Skip::new(format!(
            "empty earlybird held-out manifest: {}",
            path.display()
        )));
    }
    Ok(rows)
}

fn norm_text(input: &str) -> String {
    let lowered = input
        .to_lowercase()
        .replace('\u{2019}', "'")
        .replace('-', " ");
    let mut folded = String::with_capacity(lowered.len());
    let mut in_other = false;
    for c in lowered.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '\'' || c == ' ' {
            folded.push(c);
            in_other = false;
        } else if !in_other {
            folded.push(' ');
            in_other = true;
        }
    }
    let chars: Vec<char> = folded.chars().collect();
    let mut apostrophes = String::with_capacity(folded.len());
    for (index, &c) in chars.iter().enumerate() {
        if c == '\'' {
            let prev = index > 0 && chars[index - 1].is_ascii_alphanumeric();
            let next = index + 1 < chars.len() && chars[index + 1].is_ascii_alphanumeric();
            if prev && next {
                apostrophes.push('\'');
            } else {
                apostrophes.push(' ');
            }
        } else {
            apostrophes.push(c);
        }
    }
    apostrophes.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn build_matcher_spec() -> (LanguagePack, Registry, Vocabulary) {
    let pack = LanguagePack::english();
    let mut registry = Registry::new();
    for (index, &(key, arg, phrases)) in CORE_COMMANDS.iter().enumerate() {
        let mut command = Command::new(key, arg, Source::Core);
        for phrase in phrases {
            command.phrases.push(Phrase::new("en", phrase));
        }
        registry.insert(CommandId((index + 1) as u32), command);
    }
    let mut vocab = Vocabulary::new();
    for line in VOCAB_TEXT.lines() {
        let text = line.trim();
        if !text.is_empty() {
            vocab.insert(text, VocabKind::Ocr, &pack);
        }
    }
    (pack, registry, vocab)
}

fn score_text(
    text: &str,
    pack: &LanguagePack,
    registry: &Registry,
    vocab: &Vocabulary,
) -> Option<ScoredMatch> {
    let normalized = norm_text(text);
    let mut matcher = Matcher::new();
    let _ = matcher.revise(&normalized, pack, vocab, registry);
    let found = matcher.last()?;
    Some(ScoredMatch {
        command: registry
            .get(found.command)
            .map(|command| command.key.clone())
            .unwrap_or_default(),
        target: found
            .target
            .and_then(|reference| vocab.get(reference))
            .map(|entry| entry.text().to_string()),
        number: found.number,
        unambiguous: found.unambiguous,
    })
}

fn canonical_target(target: Option<&str>) -> Option<&str> {
    match target {
        Some("okay") => Some("ok"),
        other => other,
    }
}

fn same_match(a: &ScoredMatch, b: &ScoredMatch) -> bool {
    a.unambiguous
        && b.unambiguous
        && a.command == b.command
        && canonical_target(a.target.as_deref()) == canonical_target(b.target.as_deref())
        && a.number == b.number
}

fn worker_count(rows: usize) -> usize {
    let configured = std::env::var("LUPA_EVAL_WORKERS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value >= 1)
        .unwrap_or(4);
    configured.min(rows.max(1)).min(8)
}

fn read_audio(path: &Path) -> Result<Vec<f32>, Skip> {
    if !path.is_file() {
        return Err(Skip::new(format!(
            "missing held-out audio: {}",
            path.display()
        )));
    }
    audio::read_wav(path)
        .map_err(|e| Skip::new(format!("decode held-out audio {}: {e}", path.display())))
}

fn transcribe_predictive(stt: &mut PredictiveStt, samples: &[f32]) -> Result<String, String> {
    stt.reset();
    let mut latest = String::new();
    for update in stt.feed(samples).map_err(|e| e.to_string())? {
        if !update.text.is_empty() {
            latest = update.text;
        }
    }
    let final_update = stt.finish().map_err(|e| e.to_string())?;
    Ok(if !final_update.text.is_empty() {
        final_update.text
    } else {
        latest
    })
}

fn command_worker(
    chunk: Vec<(usize, Row)>,
    dirs: [PathBuf; 2],
    model: EvalModel,
    cache: TranscriptCache,
    pack: &LanguagePack,
    registry: &Registry,
    vocab: &Vocabulary,
) -> Result<CommandCounts, Skip> {
    let mut engine: Option<ModelEngine> = None;
    let mut counts = CommandCounts::default();
    for (set, row) in chunk {
        let cache_path = cache.path_for(&row.id);
        let hypothesis = if let Some(cached) = stt_cache::read(&cache_path) {
            cached
        } else {
            let path = dirs[set].join(&row.audio);
            let samples = read_audio(&path)?;
            if engine.is_none() {
                engine = Some(ModelEngine::load(&model).map_err(Skip::new)?);
            }
            let hypothesis = engine
                .as_mut()
                .expect("engine loaded")
                .transcribe(&samples)
                .map_err(|e| Skip::new(format!("transcribe {} ({}): {e}", row.id, model.label())))?;
            stt_cache::write(&cache_path, &hypothesis).map_err(Skip::new)?;
            hypothesis
        };
        let Some(reference) = score_text(&row.text, pack, registry, vocab) else {
            continue;
        };
        if !reference.unambiguous {
            continue;
        }
        counts.eligible[set] += 1;
        if score_text(&hypothesis, pack, registry, vocab)
            .is_some_and(|actual| same_match(&actual, &reference))
        {
            counts.correct[set] += 1;
        }
    }
    Ok(counts)
}

fn score_commands(
    dirs: [PathBuf; 2],
    rows: [Vec<Row>; 2],
    model: &EvalModel,
    cache: &TranscriptCache,
    pack: &LanguagePack,
    registry: &Registry,
    vocab: &Vocabulary,
) -> Result<([usize; 2], [usize; 2]), Skip> {
    let mut jobs = Vec::with_capacity(rows[0].len() + rows[1].len());
    for (set, set_rows) in rows.into_iter().enumerate() {
        for row in set_rows {
            jobs.push((set, row));
        }
    }
    let workers = worker_count(jobs.len());
    let mut buckets: Vec<Vec<(usize, Row)>> = (0..workers).map(|_| Vec::new()).collect();
    for (index, job) in jobs.into_iter().enumerate() {
        buckets[index % workers].push(job);
    }
    let results = thread::scope(|scope| -> Result<Vec<CommandCounts>, Skip> {
        let handles: Vec<_> = buckets
            .into_iter()
            .map(|chunk| {
                let dirs = dirs.clone();
                let model = model.clone();
                let cache = cache.clone();
                scope.spawn(move || {
                    command_worker(chunk, dirs, model, cache, pack, registry, vocab)
                })
            })
            .collect();
        let mut out = Vec::with_capacity(handles.len());
        for handle in handles {
            out.push(match handle.join() {
                Ok(result) => result?,
                Err(_) => return Err(Skip::new("STT command worker panicked")),
            });
        }
        Ok(out)
    })?;
    let mut eligible = [0usize; 2];
    let mut correct = [0usize; 2];
    for counts in results {
        for set in 0..2 {
            eligible[set] += counts.eligible[set];
            correct[set] += counts.correct[set];
        }
    }
    Ok((eligible, correct))
}

fn libri_worker(
    rows: Vec<Row>,
    dir: PathBuf,
    model: EvalModel,
    cache: TranscriptCache,
) -> Result<Vec<(String, String)>, Skip> {
    let mut engine: Option<ModelEngine> = None;
    let mut pairs = Vec::with_capacity(rows.len());
    for row in rows {
        let cache_path = cache.path_for(&row.id);
        let hypothesis = if let Some(cached) = stt_cache::read(&cache_path) {
            cached
        } else {
            let path = dir.join(&row.audio);
            let samples = read_audio(&path)?;
            if engine.is_none() {
                engine = Some(ModelEngine::load(&model).map_err(Skip::new)?);
            }
            let hypothesis = engine
                .as_mut()
                .expect("engine loaded")
                .transcribe(&samples)
                .map_err(|e| Skip::new(format!("transcribe {} ({}): {e}", row.id, model.label())))?;
            stt_cache::write(&cache_path, &hypothesis).map_err(Skip::new)?;
            hypothesis
        };
        pairs.push((row.text, hypothesis));
    }
    Ok(pairs)
}

fn evaluate_libri(
    rows: &[Row],
    dir: &Path,
    model: &EvalModel,
    cache: &TranscriptCache,
) -> Result<f64, Skip> {
    let workers = worker_count(rows.len());
    let mut buckets: Vec<Vec<Row>> = (0..workers).map(|_| Vec::new()).collect();
    for (index, row) in rows.iter().enumerate() {
        buckets[index % workers].push(row.clone());
    }
    let results = thread::scope(|scope| -> Result<Vec<Vec<(String, String)>>, Skip> {
        let handles: Vec<_> = buckets
            .into_iter()
            .map(|chunk| {
                let dir = dir.to_path_buf();
                let model = model.clone();
                let cache = cache.clone();
                scope.spawn(move || libri_worker(chunk, dir, model, cache))
            })
            .collect();
        let mut out = Vec::with_capacity(handles.len());
        for handle in handles {
            out.push(match handle.join() {
                Ok(result) => result?,
                Err(_) => return Err(Skip::new("STT librispeech worker panicked")),
            });
        }
        Ok(out)
    })?;
    let mut pairs = Vec::with_capacity(rows.len());
    for mut chunk in results {
        pairs.append(&mut chunk);
    }
    let refs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(reference, hypothesis)| (reference.as_str(), hypothesis.as_str()))
        .collect();
    Ok(metrics::corpus_wer(&refs) * 100.0)
}

pub fn run() -> SuiteResult {
    let data = data_root();
    let clean_dir = data.join("lupa_cmd_test");
    let noisy_dir = data.join("lupa_cmd_test_noisy");
    let libri_clean_dir = data.join("libri_test_clean");
    let libri_other_dir = data.join("libri_test_other");
    require_set(&clean_dir)?;
    require_set(&noisy_dir)?;
    require_set(&libri_clean_dir)?;
    require_set(&libri_other_dir)?;

    let models = models_root();
    let finetuned = ModelId::ForewordLupa.eval_model(&models);
    if let Some(reason) = model_problem(&finetuned) {
        return Err(Skip::new(reason));
    }
    let cache_root = lupa_core::paths::eval().join("stt-cache");
    let mut model_hashes: Vec<Option<String>> = Vec::with_capacity(ModelId::ALL.len());
    for id in ModelId::ALL {
        let model = id.eval_model(&models);
        let hash = if model_problem(&model).is_none() {
            Some(stt_cache::model_hash(model.dir(), MODEL_FILES).map_err(Skip::new)?)
        } else {
            None
        };
        model_hashes.push(hash);
    }

    let clean_rows = load_rows(&clean_dir)?;
    let noisy_rows = load_rows(&noisy_dir)?;
    let libri_clean_rows = load_rows(&libri_clean_dir)?;
    let libri_other_rows = load_rows(&libri_other_dir)?;
    let clean_total = clean_rows.len();
    let noisy_total = noisy_rows.len();
    let libri_clean_total = libri_clean_rows.len();
    let libri_other_total = libri_other_rows.len();

    let (pack, registry, vocab) = build_matcher_spec();
    let finetuned_hash = model_hashes[0]
        .as_deref()
        .ok_or_else(|| Skip::new("missing foreword-lupa model hash"))?;
    let command_cache = TranscriptCache {
        root: cache_root.clone(),
        model_hash: finetuned_hash.to_string(),
    };
    let (eligible, correct) = score_commands(
        [clean_dir.clone(), noisy_dir.clone()],
        [clean_rows, noisy_rows],
        &finetuned,
        &command_cache,
        &pack,
        &registry,
        &vocab,
    )?;
    let clean_accuracy = if eligible[0] == 0 {
        0.0
    } else {
        correct[0] as f64 / eligible[0] as f64
    };
    let noisy_accuracy = if eligible[1] == 0 {
        0.0
    } else {
        correct[1] as f64 / eligible[1] as f64
    };

    let mut out = SuiteOutput::new(
        clean_total + noisy_total + libri_clean_total + libri_other_total,
    );
    out.push(
        "stt.commands_clean",
        clean_accuracy,
        clean_total,
        Some(format!(
            "eligible={} correct={} total={} model=foreword-lupa",
            eligible[0], correct[0], clean_total
        )),
    );
    out.push(
        "stt.commands_noisy",
        noisy_accuracy,
        noisy_total,
        Some(format!(
            "eligible={} correct={} total={} model=foreword-lupa",
            eligible[1], correct[1], noisy_total
        )),
    );

    let libri_sets: [(&str, &Path, &[Row]); 2] = [
        (
            "test_clean",
            libri_clean_dir.as_path(),
            libri_clean_rows.as_slice(),
        ),
        (
            "test_other",
            libri_other_dir.as_path(),
            libri_other_rows.as_slice(),
        ),
    ];
    let mut wer_values = [[None; 2]; 4];
    for (model_index, id) in ModelId::ALL.iter().enumerate() {
        let model = id.eval_model(&models);
        let problem = model_problem(&model);
        for (split_index, (split_name, dir, rows)) in libri_sets.iter().enumerate() {
            let metric_id = format!("stt.wer.{split_name}.{}", id.name());
            if let Some(reason) = &problem {
                out.skip_metric(metric_id, reason.clone(), rows.len());
            } else {
                let model_hash = model_hashes[model_index]
                    .as_deref()
                    .ok_or_else(|| Skip::new(format!("missing {} model hash", id.name())))?;
                let cache = TranscriptCache {
                    root: cache_root.clone(),
                    model_hash: model_hash.to_string(),
                };
                let wer = evaluate_libri(rows, dir, &model, &cache)?;
                wer_values[model_index][split_index] = Some(wer);
                out.push(
                    metric_id,
                    wer,
                    rows.len(),
                    Some(format!("model={} split={split_name}", id.name())),
                );
            }
        }
    }

    for (split_index, (split_name, _, rows)) in libri_sets.iter().enumerate() {
        let metric_id = format!("stt.librispeech_wer.{split_name}");
        let total = rows.len();
        match (wer_values[0][split_index], wer_values[1][split_index]) {
            (Some(libri_wer), Some(stock_wer)) => {
                let libri_bound = stock_wer + 0.5;
                out.push_bounded(
                    metric_id,
                    libri_wer,
                    total,
                    Some(format!(
                        "stock_wer={stock_wer:.2}% delta={:+.2}pt utts={total} model=foreword-lupa stock=foreword-stock",
                        libri_wer - stock_wer
                    )),
                    libri_bound,
                );
            }
            _ => {
                let reason = model_problem(&ModelId::ForewordStock.eval_model(&models))
                    .or_else(|| model_problem(&finetuned))
                    .unwrap_or_else(|| {
                        "missing foreword-lupa or foreword-stock LibriSpeech WER".to_string()
                    });
                out.skip_metric(metric_id, reason, total);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_text_matches_finetune_rules() {
        assert_eq!(norm_text("  Hello, WORLD!  "), "hello world");
        assert_eq!(norm_text("Don\u{2019}t stop-now"), "don't stop now");
        assert_eq!(norm_text("'quoted' text"), "quoted text");
        assert_eq!(norm_text("save_the_file.rs"), "save the file rs");
    }

    #[test]
    fn core_spec_vocab_and_registry_load() {
        let (pack, registry, vocab) = build_matcher_spec();
        assert_eq!(registry.len(), 15);
        assert_eq!(vocab.len(), 269);
        let found = score_text("click save", &pack, &registry, &vocab).unwrap();
        assert_eq!(found.command, "click");
        assert_eq!(found.target.as_deref(), Some("save"));
        assert!(found.unambiguous);
    }

    #[test]
    fn ok_and_okay_match_same_target() {
        let (pack, registry, vocab) = build_matcher_spec();
        let ok = score_text("search ok", &pack, &registry, &vocab).unwrap();
        let okay = score_text("search okay", &pack, &registry, &vocab).unwrap();
        assert!(same_match(&ok, &okay));
    }

    #[test]
    fn every_model_has_clean_and_other_metrics() {
        for id in ModelId::ALL {
            for split in ["test_clean", "test_other"] {
                let metric = format!("stt.wer.{split}.{}", id.name());
                assert!(crate::gates::gate(&metric).is_some(), "{metric}");
            }
        }
    }
}
