use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use lupa_ears::eot::{EndOfTurn, EotModel};
use lupa_ears::models::ModelPaths;
use lupa_ears::vad::Vad;
use lupa_ears::wake::WakeWord;
use lupa_ears::EarsConfig;
use serde_json::Value;

use super::{Skip, SuiteOutput, SuiteResult};
use crate::audio::{self, CHUNK};
use crate::dataset::{audiogen, onnx, wake_cache};
use crate::gates::AccuracyUnit;
use crate::metrics;

fn missing(paths: &[&PathBuf]) -> Vec<String> {
    paths
        .iter()
        .filter(|path| !path.is_file())
        .map(|path| path.display().to_string())
        .collect()
}

const WAKE_FRAME_SAMPLES: usize = 1280;
const WAKE_DEBOUNCE_S: f64 = 2.0;
const WAKE_TARGET_FPPH: f64 = 0.5;
const WAKE_MAX_LATENCY_S: f64 = 1.0;

fn wake_audio(path: &Path) -> Result<Vec<f32>, Skip> {
    if !path.is_file() {
        return Err(Skip::new(format!(
            "missing wake audio: {}",
            path.display()
        )));
    }
    let is_flac = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("flac"));
    if is_flac {
        audio::decode_file(path)
            .map_err(|e| Skip::new(format!("decode wake audio {}: {e}", path.display())))
    } else {
        audio::read_wav(path)
            .map_err(|e| Skip::new(format!("decode wake audio {}: {e}", path.display())))
    }
}

struct WakeTrace {
    kind: String,
    category: String,
    condition: String,
    engine: String,
    voice: String,
    seconds: f64,
    onset: Option<f64>,
    offset: Option<f64>,
    scores: Vec<(f64, f32)>,
}

fn parse_threshold_number(value: &Value) -> Option<f64> {
    let number = value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))?;
    (number.is_finite() && number > 0.0 && number <= 1.0).then_some(number)
}

fn threshold_from_json(value: &Value) -> Option<f64> {
    if let Value::Object(map) = value {
        for key in [
            "recommended_threshold",
            "operating_threshold",
            "score_threshold",
            "threshold",
        ] {
            if let Some(number) = map.get(key).and_then(parse_threshold_number) {
                return Some(number);
            }
        }
        for child in map.values() {
            if let Some(number) = threshold_from_json(child) {
                return Some(number);
            }
        }
    }
    None
}

fn sidecar_threshold(model: &Path) -> Option<(f64, String)> {
    let dir = model.parent()?;
    let stem = model.file_stem()?.to_str()?;
    let candidates = [
        format!("{stem}.json"),
        format!("{stem}.threshold.json"),
        format!("{stem}.threshold"),
        format!("{stem}.threshold.txt"),
        "wake.json".to_string(),
        "thresholds.json".to_string(),
    ];
    for name in candidates {
        let path = dir.join(&name);
        if !path.is_file() {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let number = if name.ends_with(".json") {
            serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|value| threshold_from_json(&value))
        } else {
            text.trim().parse::<f64>().ok().filter(|value| {
                value.is_finite() && *value > 0.0 && *value <= 1.0
            })
        };
        if let Some(number) = number {
            return Some((number, format!("sidecar:{}", path.display())));
        }
    }
    None
}

fn trainer_eval_threshold(model: &Path) -> Option<(f64, String)> {
    let path = lupa_core::paths::train().join("wakeword/eval.json");
    let text = fs::read_to_string(&path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    if let Some(model_field) = value.get("model").and_then(Value::as_str)
        && Path::new(model_field).file_name() != model.file_name()
    {
        return None;
    }
    let targets = value.pointer("/eval/at_target_fpph")?.as_object()?;
    for key in ["fpph<=0.5", "fpph<=0.1", "fpph<=1.0"] {
        if let Some(threshold) = targets
            .get(key)
            .and_then(|target| target.get("threshold"))
            .and_then(parse_threshold_number)
        {
            return Some((threshold, format!("trainer_eval:{key}")));
        }
    }
    None
}

fn resolve_wake_threshold(model: &Path) -> (f64, String) {
    if let Some(found) = sidecar_threshold(model) {
        return found;
    }
    let mut recommended = None;
    let mut metadata_threshold = None;
    if let Ok(entries) = onnx::metadata(model) {
        for (key, value) in entries {
            let lowered = key.to_ascii_lowercase();
            let Some(parsed) = parse_threshold_number(&Value::String(value)) else {
                continue;
            };
            if lowered.contains("recommended") || lowered.contains("operating") {
                recommended = Some((parsed, format!("onnx_metadata:{key}")));
            } else if lowered == "threshold" || lowered == "score_threshold" {
                metadata_threshold = Some((parsed, format!("onnx_metadata:{key}")));
            }
        }
    }
    if let Some(found) = recommended {
        return found;
    }
    if let Some(found) = trainer_eval_threshold(model) {
        return found;
    }
    if let Some(found) = metadata_threshold {
        return found;
    }
    (
        EarsConfig::default().wake_threshold as f64,
        "ears_default".to_string(),
    )
}

fn wake_positive_detected(trace: &WakeTrace, threshold: f64) -> bool {
    let threshold = threshold.max(1e-9);
    let onset = trace.onset.unwrap_or(0.0);
    let offset = trace.offset.unwrap_or(trace.seconds) + WAKE_MAX_LATENCY_S;
    trace
        .scores
        .iter()
        .any(|&(time, score)| time >= onset && time <= offset && score as f64 >= threshold)
}

fn wake_debounced_events(trace: &WakeTrace, threshold: f64) -> u64 {
    let threshold = threshold.max(1e-9);
    let mut events = 0u64;
    let mut last = -1e9f64;
    for &(time, score) in &trace.scores {
        if score as f64 >= threshold && time - last >= WAKE_DEBOUNCE_S {
            events += 1;
            last = time;
        }
    }
    events
}

type WakeWorkerOutput = Vec<(usize, Vec<f32>)>;

fn wake_score_worker(
    indices: Vec<usize>,
    items: &[audiogen::WakeItem],
    wake_path: &Path,
    base_dir: &Path,
    cache_root: &Path,
    threshold: f32,
) -> Result<WakeWorkerOutput, Skip> {
    let mut out = Vec::with_capacity(indices.len());
    let mut wake: Option<WakeWord> = None;
    for index in indices {
        let item = &items[index];
        let path = base_dir.join(&item.file);
        let cache_path = wake_cache::path_for(cache_root, wake_path, &path).map_err(Skip::new)?;
        if let Some(scores) = wake_cache::read(&cache_path) {
            out.push((index, scores));
            continue;
        }
        let samples = wake_audio(&path)?;
        if wake.is_none() {
            wake = Some(
                WakeWord::new(wake_path, threshold)
                    .map_err(|e| Skip::new(format!("load wake model: {e}")))?,
            );
        }
        let word = wake.as_mut().expect("wake model");
        word.reset()
            .map_err(|e| Skip::new(format!("wake reset: {e}")))?;
        let (frames, _) = samples.as_chunks::<WAKE_FRAME_SAMPLES>();
        let mut scores = Vec::with_capacity(frames.len());
        for frame in frames {
            scores.push(
                word.score(frame)
                    .map_err(|e| Skip::new(format!("wake predict {}: {e}", item.file)))?,
            );
        }
        wake_cache::write(&cache_path, &scores).map_err(Skip::new)?;
        out.push((index, scores));
    }
    Ok(out)
}

pub fn run_wake() -> SuiteResult {
    let models = ModelPaths::default();
    let lupa_model = models.root.join("wake").join("hey_lupa.onnx");
    let wake_path = if lupa_model.is_file() {
        lupa_model
    } else {
        models.wake.clone()
    };
    let missing = missing(&[&wake_path]);
    if !missing.is_empty() {
        return Err(Skip::new(format!("missing wake model: {}", missing.join(", "))));
    }
    let phrase = std::env::var("LUPA_WAKE_PHRASE").unwrap_or_else(|_| "hey lupa".to_string());
    let manifest = audiogen::ensure_wake(&phrase).map_err(|e| Skip::new(format!("wake dataset: {e}")))?;
    let (threshold, threshold_source) = resolve_wake_threshold(&wake_path);
    let cache_root = crate::dataset::root().join("wake-score-cache");
    let items_ref = manifest.items.as_slice();
    let default_workers = std::thread::available_parallelism()
        .map_or(4, |parallelism| parallelism.get())
        .min(8);
    let configured_workers = std::env::var("LUPA_EVAL_WORKERS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value >= 1)
        .unwrap_or(default_workers);
    let workers = configured_workers.min(items_ref.len().max(1)).min(8);
    let mut order: Vec<usize> = (0..items_ref.len()).collect();
    order.sort_by(|&a, &b| items_ref[b].seconds.total_cmp(&items_ref[a].seconds));
    let mut buckets: Vec<Vec<usize>> = (0..workers).map(|_| Vec::new()).collect();
    for (position, index) in order.into_iter().enumerate() {
        buckets[position % workers].push(index);
    }
    let base_dir = crate::dataset::root().join("wake");
    let results = thread::scope(|scope| -> Result<Vec<WakeWorkerOutput>, Skip> {
        let handles: Vec<_> = buckets
            .into_iter()
            .map(|bucket| {
                let wake_path = wake_path.clone();
                let base_dir = base_dir.clone();
                let cache_root = cache_root.clone();
                scope.spawn(move || {
                    wake_score_worker(
                        bucket,
                        items_ref,
                        &wake_path,
                        &base_dir,
                        &cache_root,
                        threshold as f32,
                    )
                })
            })
            .collect();
        let mut out = Vec::with_capacity(handles.len());
        for handle in handles {
            out.push(match handle.join() {
                Ok(result) => result?,
                Err(_) => return Err(Skip::new("wake worker panicked")),
            });
        }
        Ok(out)
    })?;
    let mut raw_scores: Vec<Option<Vec<f32>>> = vec![None; items_ref.len()];
    for chunk in results {
        for (index, scores) in chunk {
            raw_scores[index] = Some(scores);
        }
    }
    let mut traces = Vec::with_capacity(items_ref.len());
    for (item, raw) in items_ref.iter().zip(raw_scores) {
        let raw = raw.ok_or_else(|| Skip::new(format!("missing wake scores for {}", item.file)))?;
        let scores = raw
            .into_iter()
            .enumerate()
            .map(|(index, score)| {
                let time = (index + 1) as f64 * WAKE_FRAME_SAMPLES as f64 / audio::RATE as f64;
                (time, score)
            })
            .collect();
        let category = if !item.category.is_empty() {
            item.category.clone()
        } else if item.kind == "speech" || item.kind == "neg" {
            "librispeech".to_string()
        } else if item.kind == "noise" {
            "noise".to_string()
        } else {
            item.kind.clone()
        };
        traces.push(WakeTrace {
            kind: item.kind.clone(),
            category,
            condition: item.condition.clone(),
            engine: item.engine.clone(),
            voice: item.voice.clone(),
            seconds: item.seconds,
            onset: item.onset,
            offset: item.offset,
            scores,
        });
    }
    let positives: Vec<&WakeTrace> = traces.iter().filter(|t| t.kind == "pos").collect();
    let fpph_negatives: Vec<&WakeTrace> = traces
        .iter()
        .filter(|t| matches!(t.kind.as_str(), "speech" | "noise" | "real_speech" | "neg"))
        .collect();
    let adversarial: Vec<&WakeTrace> = traces
        .iter()
        .filter(|t| matches!(t.kind.as_str(), "adversarial" | "adv"))
        .collect();
    if positives.is_empty() {
        return Err(Skip::new("wake dataset has no positive clips"));
    }
    if fpph_negatives.is_empty() {
        return Err(Skip::new("wake dataset has no speech/noise negative clips"));
    }
    let hours: f64 = fpph_negatives.iter().map(|t| t.seconds).sum::<f64>() / 3600.0;
    if hours <= 0.0 {
        return Err(Skip::new("wake dataset negative duration is zero"));
    }
    let detected = positives
        .iter()
        .filter(|trace| wake_positive_detected(trace, threshold))
        .count();
    let recall = detected as f64 / positives.len() as f64;
    let events: u64 = fpph_negatives
        .iter()
        .map(|trace| wake_debounced_events(trace, threshold))
        .sum();
    let fpph = events as f64 / hours;
    let adversarial_hits = adversarial
        .iter()
        .filter(|trace| wake_debounced_events(trace, threshold) > 0)
        .count();
    let adversarial_far = if adversarial.is_empty() {
        0.0
    } else {
        adversarial_hits as f64 / adversarial.len() as f64
    };
    let mut sweep = None;
    for step in 0..=100 {
        let candidate = step as f64 / 100.0;
        let sweep_events: u64 = fpph_negatives
            .iter()
            .map(|trace| wake_debounced_events(trace, candidate))
            .sum();
        let sweep_fpph = sweep_events as f64 / hours;
        if sweep_fpph <= WAKE_TARGET_FPPH {
            let sweep_detected = positives
                .iter()
                .filter(|trace| wake_positive_detected(trace, candidate))
                .count();
            sweep = Some((candidate, sweep_events, sweep_fpph, sweep_detected));
            break;
        }
    }
    let (sweep_threshold, sweep_events, sweep_fpph, sweep_detected) = match sweep {
        Some(values) => values,
        None => {
            let sweep_events: u64 = fpph_negatives
                .iter()
                .map(|trace| wake_debounced_events(trace, 1.0))
                .sum();
            let sweep_detected = positives
                .iter()
                .filter(|trace| wake_positive_detected(trace, 1.0))
                .count();
            (1.0, sweep_events, sweep_events as f64 / hours, sweep_detected)
        }
    };
    let sweep_recall = sweep_detected as f64 / positives.len() as f64;
    let model_name = wake_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let model_phrase = if model_name.contains("hey_lupa") {
        Some("hey lupa")
    } else if model_name.contains("hey_jarvis") {
        Some("hey jarvis")
    } else {
        None
    };
    let mismatch = model_phrase.is_some_and(|expected| expected != phrase);
    let mismatch_note = if mismatch {
        format!(
            " phrase_mismatch=true model_phrase={:?}",
            model_phrase.unwrap_or_default()
        )
    } else {
        String::new()
    };
    let mut out = SuiteOutput::new(traces.len());
    out.push(
        "wake.recall",
        recall,
        positives.len(),
        Some(format!(
            "phrase={phrase:?} model={model_name}{mismatch_note} threshold={threshold:.2} source={threshold_source} detected={detected}/{}",
            positives.len()
        )),
    );
    out.push(
        "wake.fa_per_hour",
        fpph,
        fpph_negatives.len(),
        Some(format!(
            "phrase={phrase:?} model={model_name}{mismatch_note} threshold={threshold:.2} source={threshold_source} hits={events} hours={hours:.4} upper95={:.3} negatives={} adversarial_far={adversarial_far:.3} adversarial={}",
            metrics::poisson_upper95(events, hours),
            fpph_negatives.len(),
            adversarial.len()
        )),
    );
    let mut by_condition: BTreeMap<&str, Vec<&WakeTrace>> = BTreeMap::new();
    let mut by_engine: BTreeMap<&str, Vec<&WakeTrace>> = BTreeMap::new();
    for trace in &positives {
        by_condition
            .entry(trace.condition.as_str())
            .or_default()
            .push(*trace);
        by_engine
            .entry(trace.engine.as_str())
            .or_default()
            .push(*trace);
    }
    for (condition, group) in &by_condition {
        let hits = group
            .iter()
            .filter(|trace| wake_positive_detected(trace, threshold))
            .count();
        let group_recall = hits as f64 / group.len() as f64;
        out.push_info(
            format!("wake.recall.condition.{condition}"),
            group_recall,
            group.len(),
            Some(format!(
                "condition={condition} threshold={threshold:.2} detected={hits}/{}",
                group.len()
            )),
            AccuracyUnit::Ratio,
        );
    }
    for (engine, group) in &by_engine {
        let hits = group
            .iter()
            .filter(|trace| wake_positive_detected(trace, threshold))
            .count();
        let group_recall = hits as f64 / group.len() as f64;
        let voices: BTreeSet<&str> = group.iter().map(|trace| trace.voice.as_str()).collect();
        out.push_info(
            format!("wake.recall.engine.{engine}"),
            group_recall,
            group.len(),
            Some(format!(
                "engine={engine} voices={} threshold={threshold:.2} detected={hits}/{}",
                voices.len(),
                group.len()
            )),
            AccuracyUnit::Ratio,
        );
    }
    let upper_overall = metrics::poisson_upper95(events, hours);
    out.push_info(
        "wake.fa_per_hour.upper95",
        upper_overall,
        fpph_negatives.len(),
        Some(format!(
            "hits={events} hours={hours:.4} confidence=0.95 poisson"
        )),
        AccuracyUnit::PerHour,
    );
    let mut by_category: BTreeMap<&str, Vec<&WakeTrace>> = BTreeMap::new();
    for trace in &fpph_negatives {
        by_category
            .entry(trace.category.as_str())
            .or_default()
            .push(*trace);
    }
    for (category, group) in &by_category {
        let cat_seconds: f64 = group.iter().map(|trace| trace.seconds).sum();
        let cat_hours = cat_seconds / 3600.0;
        let cat_events: u64 = group
            .iter()
            .map(|trace| wake_debounced_events(trace, threshold))
            .sum();
        let cat_fpph = if cat_hours > 0.0 {
            cat_events as f64 / cat_hours
        } else {
            f64::INFINITY
        };
        let cat_upper = metrics::poisson_upper95(cat_events, cat_hours);
        out.push_info(
            format!("wake.fa_hits.category.{category}"),
            cat_events as f64,
            group.len(),
            Some(format!(
                "category={category} hits={cat_events} hours={cat_hours:.3} clips={}",
                group.len()
            )),
            AccuracyUnit::Count,
        );
        out.push_info(
            format!("wake.fa_per_hour.category.{category}"),
            cat_fpph,
            group.len(),
            Some(format!(
                "category={category} hits={cat_events} hours={cat_hours:.3} upper95_poisson={cat_upper:.3}"
            )),
            AccuracyUnit::PerHour,
        );
        out.push_info(
            format!("wake.fa_per_hour.upper95.category.{category}"),
            cat_upper,
            group.len(),
            Some(format!(
                "category={category} hits={cat_events} hours={cat_hours:.3} confidence=0.95 poisson"
            )),
            AccuracyUnit::PerHour,
        );
    }
    out.push_info(
        "wake.sweep.recall",
        sweep_recall,
        positives.len(),
        Some(format!(
            "threshold={sweep_threshold:.2} target_fpph={WAKE_TARGET_FPPH:.1} detected={sweep_detected}/{}",
            positives.len()
        )),
        AccuracyUnit::Ratio,
    );
    out.push_info(
        "wake.sweep.fa_per_hour",
        sweep_fpph,
        fpph_negatives.len(),
        Some(format!(
            "threshold={sweep_threshold:.2} hits={sweep_events} hours={hours:.4}"
        )),
        AccuracyUnit::PerHour,
    );
    Ok(out)
}

pub fn run_vad() -> SuiteResult {
    if !super::models_enabled() {
        return Err(super::model_skip());
    }
    let models = ModelPaths::default();
    let missing = missing(&[&models.vad]);
    if !missing.is_empty() {
        return Err(Skip::new(format!("missing VAD model: {}", missing.join(", "))));
    }
    let manifest = audiogen::ensure_vad().map_err(|e| Skip::new(format!("vad dataset: {e}")))?;
    let vad = Vad::new(&models.vad).map_err(|e| Skip::new(format!("load VAD model: {e}")))?;
    let mut tp = 0u64;
    let mut fp = 0u64;
    let mut false_negatives = 0u64;
    let mut true_negatives = 0u64;
    for item in &manifest.items {
        let path = audiogen::path_of("vad", &item.file);
        let samples = audio::read_wav(&path)?;
        vad.reset();
        let mut start = 0usize;
        while start < samples.len() {
            let mut buf = [0.0f32; CHUNK];
            let take = (samples.len() - start).min(CHUNK);
            buf[..take].copy_from_slice(&samples[start..start + take]);
            let detected = vad.accept(&buf);
            let center = (start + take / 2) as f64 / audio::RATE as f64;
            let labeled_speech = item
                .speech
                .iter()
                .any(|segment| center >= segment[0] && center <= segment[1]);
            match (detected, labeled_speech) {
                (true, true) => tp += 1,
                (true, false) => fp += 1,
                (false, true) => false_negatives += 1,
                (false, false) => true_negatives += 1,
            }
            start += CHUNK;
        }
    }
    let f1 = metrics::f1(tp, fp, false_negatives);
    let mut out = SuiteOutput::new(manifest.items.len());
    out.push(
        "vad.frame_f1",
        f1,
        manifest.items.len(),
        Some(format!(
            "tp={tp} fp={fp} fn={false_negatives} tn={true_negatives}"
        )),
    );
    Ok(out)
}

const SMARTTURN_THRESHOLD: f32 = 0.5;

fn smartturn_scores(tp: u64, fp: u64, false_negatives: u64, true_negatives: u64) -> (f64, f64, f64) {
    let total = tp + fp + false_negatives + true_negatives;
    let accuracy = if total == 0 {
        0.0
    } else {
        (tp + true_negatives) as f64 / total as f64
    };
    let f1 = metrics::f1(tp, fp, false_negatives);
    let negatives = fp + true_negatives;
    let false_cut_rate = if negatives == 0 {
        0.0
    } else {
        fp as f64 / negatives as f64
    };
    (accuracy, f1, false_cut_rate)
}

pub fn run_smartturn() -> SuiteResult {
    if !super::models_enabled() {
        return Err(super::model_skip());
    }
    let models = ModelPaths::default();
    let missing = missing(&[&models.smart_turn]);
    if !missing.is_empty() {
        return Err(Skip::new(format!("missing SmartTurn model: {}", missing.join(", "))));
    }
    let manifest = audiogen::ensure_eot()
        .map_err(|e| Skip::new(format!("smartturn dataset: {e}")))?;
    let mut eot = EndOfTurn::new(EotModel::SmartTurn, &models.smart_turn)
        .map_err(|e| Skip::new(format!("load SmartTurn model: {e}")))?;
    let items: Vec<_> = manifest.items.iter().filter(|item| item.split == "test").collect();
    if items.is_empty() {
        return Err(Skip::new("smartturn manifest has no test items"));
    }
    let mut tp = 0u64;
    let mut fp = 0u64;
    let mut false_negatives = 0u64;
    let mut true_negatives = 0u64;
    for item in &items {
        let path = audiogen::path_of("smartturn", &item.file);
        let samples = audio::read_wav(&path)?;
        let probability = eot
            .probability(&samples)
            .map_err(|e| Skip::new(format!("smartturn {}: {e}", item.id)))?;
        let predicted_complete = probability >= SMARTTURN_THRESHOLD;
        let expected_complete = item.label == "complete";
        match (predicted_complete, expected_complete) {
            (true, true) => tp += 1,
            (true, false) => fp += 1,
            (false, true) => false_negatives += 1,
            (false, false) => true_negatives += 1,
        }
    }
    let (accuracy, f1, false_cut_rate) = smartturn_scores(tp, fp, false_negatives, true_negatives);
    let model_name = models
        .smart_turn
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown");
    let mut out = SuiteOutput::new(items.len());
    out.push(
        "smartturn.eot_accuracy",
        accuracy,
        items.len(),
        Some(format!(
            "model={model_name} threshold={SMARTTURN_THRESHOLD:.2} tp={tp} fp={fp} fn={false_negatives} tn={true_negatives} split=test"
        )),
    );
    out.push(
        "smartturn.eot_f1",
        f1,
        items.len(),
        Some(format!(
            "model={model_name} threshold={SMARTTURN_THRESHOLD:.2} tp={tp} fp={fp} fn={false_negatives}"
        )),
    );
    out.push(
        "smartturn.false_cut_rate",
        false_cut_rate,
        (fp + true_negatives) as usize,
        Some(format!(
            "model={model_name} threshold={SMARTTURN_THRESHOLD:.2} false_cuts={fp} incomplete={} split=test",
            fp + true_negatives
        )),
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smartturn_scores_compute_accuracy_f1_and_false_cut() {
        let (accuracy, f1, false_cut) = smartturn_scores(8, 1, 2, 9);
        assert!((accuracy - 17.0 / 20.0).abs() < 1e-9);
        assert!((false_cut - 0.1).abs() < 1e-9);
        assert!((f1 - 2.0 * (8.0 / 9.0) * (8.0 / 10.0) / ((8.0 / 9.0) + (8.0 / 10.0))).abs() < 1e-9);
        assert_eq!(smartturn_scores(0, 0, 0, 0), (0.0, 0.0, 0.0));
    }

    #[test]
    fn wake_events_debounce_two_seconds() {
        let trace = WakeTrace {
            kind: "speech".to_string(),
            category: "librispeech".to_string(),
            condition: "clean".to_string(),
            engine: "test".to_string(),
            voice: "test".to_string(),
            seconds: 3.0,
            onset: None,
            offset: None,
            scores: vec![(0.08, 0.9), (1.0, 0.9), (2.2, 0.9), (2.8, 0.2)],
        };
        assert_eq!(wake_debounced_events(&trace, 0.5), 2);
        assert_eq!(wake_debounced_events(&trace, 0.95), 0);
    }

    #[test]
    fn wake_positive_counts_only_phrase_region() {
        let trace = WakeTrace {
            kind: "pos".to_string(),
            category: "positive".to_string(),
            condition: "clean".to_string(),
            engine: "test".to_string(),
            voice: "test".to_string(),
            seconds: 2.0,
            onset: Some(0.5),
            offset: Some(1.2),
            scores: vec![(0.4, 0.9), (0.9, 0.8), (2.3, 0.9)],
        };
        assert!(wake_positive_detected(&trace, 0.5));
        let early_only = WakeTrace {
            scores: vec![(0.4, 0.9)],
            ..trace
        };
        assert!(!wake_positive_detected(&early_only, 0.5));
    }
}
