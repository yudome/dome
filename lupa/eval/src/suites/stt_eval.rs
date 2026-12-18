use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use lupa_agent::{ElementInfo, FastPath, Observation, register_app_commands};
use lupa_core::ids::ElementId;
use lupa_ears::predictive::PredictiveStt;
use lupa_eyes::{ElementKind, Rect};
use lupa_mind::Action;
use serde::Deserialize;

use super::{Skip, SuiteOutput, SuiteResult};
use crate::audio;
use crate::dataset::stt_cache;
use crate::metrics;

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
    #[serde(default)]
    command: String,
}

#[derive(Clone, Default)]
struct CommandCounts {
    eligible: usize,
    correct: usize,
    total: usize,
    exact: usize,
    planner_correct: usize,
    planner_false_parse: usize,
    excluded: BTreeMap<String, usize>,
    unresolved: BTreeMap<String, usize>,
}

impl CommandCounts {
    fn merge(&mut self, other: &CommandCounts) {
        self.eligible += other.eligible;
        self.correct += other.correct;
        self.total += other.total;
        self.exact += other.exact;
        self.planner_correct += other.planner_correct;
        self.planner_false_parse += other.planner_false_parse;
        for (name, count) in &other.excluded {
            *self.excluded.entry(name.clone()).or_default() += count;
        }
        for (name, count) in &other.unresolved {
            *self.unresolved.entry(name.clone()).or_default() += count;
        }
    }

    fn exact_ratio(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.exact as f64 / self.total as f64
        }
    }

    fn intent_ratio(&self) -> f64 {
        if self.eligible == 0 {
            0.0
        } else {
            self.correct as f64 / self.eligible as f64
        }
    }

    fn intent_all_ratio(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.correct as f64 / self.total as f64
        }
    }

    fn eligibility_ratio(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.eligible as f64 / self.total as f64
        }
    }

    fn planner_total(&self) -> usize {
        self.total.saturating_sub(self.eligible)
    }

    fn planner_ratio(&self) -> f64 {
        let total = self.planner_total();
        if total == 0 {
            0.0
        } else {
            self.planner_correct as f64 / total as f64
        }
    }
}

fn format_count_map(map: &BTreeMap<String, usize>) -> String {
    map.iter()
        .map(|(name, count)| format!("{name}:{count}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn command_detail(counts: &CommandCounts) -> String {
    format!(
        "eligible={}/{} ({:.1}%) correct={} intent_eligible={:.4} intent_all={:.4} exact={}/{} ({:.4}) model=foreword-lupa excluded=[{}] unresolved=[{}]",
        counts.eligible,
        counts.total,
        counts.eligibility_ratio() * 100.0,
        counts.correct,
        counts.intent_ratio(),
        counts.intent_all_ratio(),
        counts.exact,
        counts.total,
        counts.exact_ratio(),
        format_count_map(&counts.excluded),
        format_count_map(&counts.unresolved),
    )
}

fn planner_detail(counts: &CommandCounts) -> String {
    format!(
        "planner={} correct={} accuracy={:.4} false_parse={} model=foreword-lupa",
        counts.planner_total(),
        counts.planner_correct,
        counts.planner_ratio(),
        counts.planner_false_parse,
    )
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

struct RuntimeParser {
    fast: FastPath,
}

impl RuntimeParser {
    fn new() -> Self {
        let mut fast = FastPath::new();
        register_app_commands(|id, key, arg, kind| fast.register_command(id, key, arg, kind));
        let mut elements = Vec::new();
        for (index, line) in VOCAB_TEXT.lines().enumerate() {
            let text = line.trim();
            if text.is_empty() {
                continue;
            }
            elements.push(ElementInfo {
                id: ElementId(1000 + index as u32),
                rect: Rect::new(0, 0, 1, 1),
                kind: ElementKind::Text,
                text: Some(text.to_string()),
                icon_label: None,
            });
        }
        for number in 0..=100u32 {
            elements.push(ElementInfo {
                id: ElementId(number),
                rect: Rect::new(0, 0, 1, 1),
                kind: ElementKind::Text,
                text: Some(format!("#{number}")),
                icon_label: None,
            });
        }
        let observation = Observation {
            window: 1,
            window_title: String::new(),
            window_app: String::new(),
            scene: lupa_mind::Scene::default(),
            elements,
            changed: Vec::new(),
            image: None,
            focused_composer: false,
            frame_revision: None,
        };
        fast.update_observation(&observation);
        Self { fast }
    }

    fn parse(&mut self, text: &str) -> Option<Action> {
        self.fast.reset();
        self.fast.feed(text).map(|hit| hit.action)
    }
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
) -> Result<[CommandCounts; 2], Skip> {
    let mut engine: Option<ModelEngine> = None;
    let mut parser = RuntimeParser::new();
    let mut counts = [CommandCounts::default(), CommandCounts::default()];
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
        let label = if row.command.is_empty() {
            row.text
                .split_whitespace()
                .next()
                .unwrap_or("unknown")
                .to_string()
        } else {
            row.command.clone()
        };
        record_transcript(&mut counts[set], &mut parser, &row.text, &label, &hypothesis);
    }
    Ok(counts)
}

fn record_transcript(
    counts: &mut CommandCounts,
    parser: &mut RuntimeParser,
    reference_text: &str,
    command_label: &str,
    hypothesis: &str,
) {
    counts.total += 1;
    let exact = norm_text(reference_text) == norm_text(hypothesis);
    if exact {
        counts.exact += 1;
    }
    let reference = parser.parse(reference_text);
    let actual = parser.parse(hypothesis);
    match reference {
        Some(reference) => {
            counts.eligible += 1;
            if actual.is_some_and(|actual| actual == reference) {
                counts.correct += 1;
            }
        }
        None => {
            *counts.unresolved.entry(command_label.to_string()).or_default() += 1;
            *counts.excluded.entry(command_label.to_string()).or_default() += 1;
            if actual.is_some() {
                counts.planner_false_parse += 1;
            } else if exact {
                counts.planner_correct += 1;
            }
        }
    }
}

fn score_commands(
    dirs: [PathBuf; 2],
    rows: [Vec<Row>; 2],
    model: &EvalModel,
    cache: &TranscriptCache,
) -> Result<[CommandCounts; 2], Skip> {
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
    let results = thread::scope(|scope| -> Result<Vec<[CommandCounts; 2]>, Skip> {
        let handles: Vec<_> = buckets
            .into_iter()
            .map(|chunk| {
                let dirs = dirs.clone();
                let model = model.clone();
                let cache = cache.clone();
                scope.spawn(move || command_worker(chunk, dirs, model, cache))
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
    let mut totals = [CommandCounts::default(), CommandCounts::default()];
    for counts in results {
        for (set, count) in counts.iter().enumerate() {
            totals[set].merge(count);
        }
    }
    Ok(totals)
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
    let fresh_clean_dir = data.join("lupa_cmd_fresh");
    let fresh_noisy_dir = data.join("lupa_cmd_fresh_noisy");
    let libri_clean_dir = data.join("libri_test_clean");
    let libri_other_dir = data.join("libri_test_other");
    require_set(&clean_dir)?;
    require_set(&noisy_dir)?;
    require_set(&fresh_clean_dir)?;
    require_set(&fresh_noisy_dir)?;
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
    let fresh_clean_rows = load_rows(&fresh_clean_dir)?;
    let fresh_noisy_rows = load_rows(&fresh_noisy_dir)?;
    let libri_clean_rows = load_rows(&libri_clean_dir)?;
    let libri_other_rows = load_rows(&libri_other_dir)?;
    let clean_total = clean_rows.len();
    let noisy_total = noisy_rows.len();
    let fresh_clean_total = fresh_clean_rows.len();
    let fresh_noisy_total = fresh_noisy_rows.len();
    let libri_clean_total = libri_clean_rows.len();
    let libri_other_total = libri_other_rows.len();

    let finetuned_hash = model_hashes[0]
        .as_deref()
        .ok_or_else(|| Skip::new("missing foreword-lupa model hash"))?;
    let command_cache = TranscriptCache {
        root: cache_root.clone(),
        model_hash: finetuned_hash.to_string(),
    };
    let clean_noisy = score_commands(
        [clean_dir.clone(), noisy_dir.clone()],
        [clean_rows, noisy_rows],
        &finetuned,
        &command_cache,
    )?;
    let clean_accuracy = if clean_noisy[0].eligible == 0 {
        0.0
    } else {
        clean_noisy[0].correct as f64 / clean_noisy[0].eligible as f64
    };
    let noisy_accuracy = if clean_noisy[1].eligible == 0 {
        0.0
    } else {
        clean_noisy[1].correct as f64 / clean_noisy[1].eligible as f64
    };

    let fresh = score_commands(
        [fresh_clean_dir, fresh_noisy_dir],
        [fresh_clean_rows, fresh_noisy_rows],
        &finetuned,
        &command_cache,
    )?;
    let fresh_clean_accuracy = if fresh[0].eligible == 0 {
        0.0
    } else {
        fresh[0].correct as f64 / fresh[0].eligible as f64
    };
    let fresh_noisy_accuracy = if fresh[1].eligible == 0 {
        0.0
    } else {
        fresh[1].correct as f64 / fresh[1].eligible as f64
    };

    let piper_dir = data.join("lupa_cmd_test_piper");
    let piper_rows = if piper_dir.join("manifest.jsonl").is_file() {
        load_rows(&piper_dir)?
    } else {
        Vec::new()
    };
    let piper_total = piper_rows.len();
    let piper_counts = if piper_rows.is_empty() {
        None
    } else {
        let counts = score_commands(
            [piper_dir.clone(), PathBuf::new()],
            [piper_rows, Vec::new()],
            &finetuned,
            &command_cache,
        )?;
        let mut it = counts.into_iter();
        it.next()
    };

    let mut out = SuiteOutput::new(
        clean_total
            + noisy_total
            + fresh_clean_total
            + fresh_noisy_total
            + libri_clean_total
            + libri_other_total
            + piper_total,
    );
    out.push(
        "stt.commands_clean",
        clean_accuracy,
        clean_total,
        Some(command_detail(&clean_noisy[0])),
    );
    out.push(
        "stt.commands_noisy",
        noisy_accuracy,
        noisy_total,
        Some(command_detail(&clean_noisy[1])),
    );
    out.push(
        "stt.commands_fresh_clean",
        fresh_clean_accuracy,
        fresh_clean_total,
        Some(command_detail(&fresh[0])),
    );
    out.push(
        "stt.commands_fresh_noisy",
        fresh_noisy_accuracy,
        fresh_noisy_total,
        Some(command_detail(&fresh[1])),
    );
    for (metric, counts) in [
        ("stt.planner_clean", &clean_noisy[0]),
        ("stt.planner_noisy", &clean_noisy[1]),
        ("stt.planner_fresh_clean", &fresh[0]),
        ("stt.planner_fresh_noisy", &fresh[1]),
    ] {
        out.push(
            metric,
            counts.planner_ratio(),
            counts.total,
            Some(planner_detail(counts)),
        );
    }
    for (base, counts) in [
        ("stt.commands_fresh_clean", &fresh[0]),
        ("stt.commands_fresh_noisy", &fresh[1]),
    ] {
        out.push(
            format!("{base}.exact_transcript"),
            counts.exact_ratio(),
            counts.total,
            Some(format!(
                "exact={} total={} model=foreword-lupa",
                counts.exact, counts.total
            )),
        );
        out.push(
            format!("{base}.intent_all"),
            counts.intent_all_ratio(),
            counts.total,
            Some(format!(
                "correct={} total={} model=foreword-lupa",
                counts.correct, counts.total
            )),
        );
        out.push(
            format!("{base}.eligibility"),
            counts.eligibility_ratio(),
            counts.total,
            Some(format!(
                "eligible={} total={} model=foreword-lupa",
                counts.eligible, counts.total
            )),
        );
    }
    match piper_counts {
        Some(counts) => {
            let accuracy = if counts.eligible == 0 {
                0.0
            } else {
                counts.correct as f64 / counts.eligible as f64
            };
            out.push(
                "stt.commands_piper",
                accuracy,
                piper_total,
                Some(command_detail(&counts)),
            );
            out.push(
                "stt.planner_piper",
                counts.planner_ratio(),
                piper_total,
                Some(planner_detail(&counts)),
            );
            out.push(
                "stt.commands_piper.exact_transcript",
                counts.exact_ratio(),
                counts.total,
                Some(format!(
                    "exact={} total={} model=foreword-lupa",
                    counts.exact, counts.total
                )),
            );
            out.push(
                "stt.commands_piper.intent_all",
                counts.intent_all_ratio(),
                counts.total,
                Some(format!(
                    "correct={} total={} model=foreword-lupa",
                    counts.correct, counts.total
                )),
            );
            out.push(
                "stt.commands_piper.eligibility",
                counts.eligibility_ratio(),
                counts.total,
                Some(format!(
                    "eligible={} total={} model=foreword-lupa",
                    counts.eligible, counts.total
                )),
            );
        }
        None => out.skip_metric("stt.commands_piper", "missing piper holdout manifest", piper_total),
    }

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
    fn runtime_parser_handles_fast_path_actions_and_reports_gaps() {
        let mut parser = RuntimeParser::new();
        assert_eq!(
            parser.parse("hey lupa click save"),
            parser.parse("click save")
        );
        assert!(matches!(
            parser.parse("click save"),
            Some(Action::Click { .. })
        ));
        assert_eq!(parser.parse("type hello"), parser.parse("write hello"));
        assert!(matches!(parser.parse("press five"), Some(Action::Click { .. })));
        assert_eq!(parser.parse("where is save"), parser.parse("point to save"));
        assert_eq!(parser.parse("open settings"), parser.parse("launch settings"));
        assert_eq!(
            parser.parse("open settings"),
            parser.parse("bring up settings")
        );
        assert!(parser.parse("scroll down").is_some());
        for phrase in [
            "delete file",
            "select about",
            "switch to firefox",
            "select number one",
            "click number ninety",
            "go to seventeen",
            "click deny and type hello",
            "close music",
            "search gpu",
            "drag new tab",
        ] {
            assert!(parser.parse(phrase).is_none(), "{phrase}");
        }
    }

    #[test]
    fn planner_rows_score_transcript_and_reject_false_fast_parses() {
        let mut counts = CommandCounts::default();
        let mut parser = RuntimeParser::new();
        record_transcript(&mut counts, &mut parser, "click save", "click", "click save");
        record_transcript(&mut counts, &mut parser, "click save", "click", "type hello");
        record_transcript(&mut counts, &mut parser, "delete file", "delete", "delete file");
        record_transcript(
            &mut counts,
            &mut parser,
            "delete file",
            "delete",
            "delete the file",
        );
        record_transcript(&mut counts, &mut parser, "delete file", "delete", "type hello");
        assert_eq!(counts.eligible, 2);
        assert_eq!(counts.correct, 1);
        assert_eq!(counts.planner_total(), 3);
        assert_eq!(counts.planner_correct, 1);
        assert_eq!(counts.planner_false_parse, 1);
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
