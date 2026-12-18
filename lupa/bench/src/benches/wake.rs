use std::fs;
use std::path::Path;
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use lupa_agent::{
    Config, FastCommand, InputOpSink, LupaState, Orchestrator, StateSink, observe,
};
use lupa_core::ids::AgentId;
use lupa_core::proto::{InputOp, op};
use lupa_core::ring::Ring;
use lupa_ears::capture::{CHUNK_NS, CHUNK_SAMPLES};
use lupa_ears::eot::{EotModel, EndOfTurn};
use lupa_ears::models::ModelPaths;
use lupa_ears::predictive::PredictiveStt;
use lupa_ears::resample::to_16k;
use lupa_ears::vad::Vad;
use lupa_ears::wake::WakeWord;
use lupa_ears::{Ears, EarsConfig, Ep, Event};
use lupa_eyes::{Detection, ElementIndex, ElementKind, Rect};
use lupa_hands::{Batch, Button, Point, Preset};
use lupa_intents::{
    ArgSpec, Command, CommandId, LanguagePack, Matcher, Phrase, Registry, Revision, Source,
    VocabKind, Vocabulary,
};
use lupa_mind::{Backend, Error as MindError, Request, Token, Usage};

use crate::gpu::GpuLock;
use crate::recorder::{Recorder, Stats};
use crate::runner::{Bench, DetailTable};

const SAMPLES: usize = 2_000;
const CAPACITY: usize = 16_384;
const PARTIAL: &str = "click search";

pub struct WakeFast;

impl Bench for WakeFast {
    fn id(&self) -> &'static str {
        "wake.fast_path"
    }

    fn run(&self, recorder: &mut Recorder) {
        let pack = LanguagePack::english();
        let mut registry = Registry::new();
        let mut command = Command::new("click", ArgSpec::Target, Source::Daemon);
        command.phrases.push(Phrase::new("en", "click"));
        registry.insert(CommandId(1), command);
        let mut vocab = Vocabulary::new();
        let _send = vocab.insert("Send", VocabKind::Icon, &pack);
        let _search = vocab.insert("Search", VocabKind::Icon, &pack);
        let mut matcher = Matcher::new();
        let Ok(ring) = Ring::<InputOp>::create(CAPACITY) else {
            return;
        };
        let mut producer = ring.into_producer();
        let mut ops: Vec<InputOp> = Vec::with_capacity(16);
        let agent = AgentId(7);
        for _ in 0..SAMPLES {
            let started = Instant::now();
            matcher.reset();
            let Revision::Correct(found) = matcher.revise(PARTIAL, &pack, &vocab, &registry)
            else {
                return;
            };
            if found.target.is_none() {
                return;
            }
            let batch = Batch::new()
                .move_to(Point::new(420.0, 260.0), Preset::Instant)
                .click(Button::Left);
            ops.clear();
            batch.encode(agent, 1, &mut ops);
            for operation in &ops {
                if !producer.push(*operation) {
                    return;
                }
            }
            producer.notify();
            recorder.record(started.elapsed().as_secs_f64() * 1e3);
        }
    }
}

const UTTERANCES: usize = 240;
const WAKE_PHRASES: [&str; 6] = [
    "click search",
    "click file",
    "click settings",
    "click save",
    "click open",
    "press one",
];
const TARGET_LABELS: [&str; 5] = ["Search", "File", "Settings", "Save", "Open"];
const TRAILING_SILENCE_CHUNKS: usize = 25;
const SPEECH_THRESHOLD: f32 = 0.01;
const MODEL_FILES: [&str; 4] = ["encoder_step.onnx", "cross_kv.onnx", "decoder_step.onnx", "tokenizer.json"];
const TARGET_WINDOW: u64 = 10;

fn espeak_available() -> bool {
    ProcessCommand::new("espeak-ng")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn missing_model() -> Option<String> {
    let paths = ModelPaths::default();
    let dir = paths.foreword.clone();
    for name in MODEL_FILES {
        let path = dir.join(name);
        if !path.is_file() {
            return Some(format!("missing STT model: {}", path.display()));
        }
    }
    if !paths.wake.is_file() {
        return Some(format!("missing wake model: {}", paths.wake.display()));
    }
    if !paths.vad.is_file() {
        return Some(format!("missing VAD model: {}", paths.vad.display()));
    }
    if !paths.smart_turn.is_file() {
        return Some(format!("missing SmartTurn model: {}", paths.smart_turn.display()));
    }
    if !espeak_available() {
        return Some("missing espeak-ng for synthetic WAV".into());
    }
    None
}

fn read_wav_16k(path: &Path) -> Result<Vec<f32>, String> {
    let mut reader = hound::WavReader::open(path).map_err(|error| error.to_string())?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1i32 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|sample| sample.map(|value| value as f32 * scale))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?
        }
    };
    let mono: Vec<f32> = if channels > 1 {
        samples
            .chunks(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect()
    } else {
        samples
    };
    to_16k(&mono, spec.sample_rate).map_err(|error| error.to_string())
}

fn synth_utterance(speed: u32, index: usize, phrase: &str) -> Result<Vec<f32>, String> {
    let path = std::env::temp_dir().join(format!(
        "lupa-bench-wake-{}-{index}.wav",
        std::process::id()
    ));
    let status = ProcessCommand::new("espeak-ng")
        .args(["-v", "en-us", "-s", &speed.to_string(), "-w"])
        .arg(&path)
        .arg(phrase)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("espeak-ng: {error}"))?;
    let result = if status.success() {
        read_wav_16k(&path)
    } else {
        Err("espeak-ng failed".into())
    };
    let _ = fs::remove_file(&path);
    result
}

fn speech_end_ms(samples: &[f32]) -> f64 {
    let end = samples
        .iter()
        .rposition(|sample| sample.abs() > SPEECH_THRESHOLD)
        .map_or(0, |index| index + 1);
    end as f64 / 16_000.0 * 1e3
}

struct UnusedBackend;

impl Backend for UnusedBackend {
    fn complete(&self, _req: &Request, _sink: &mut dyn FnMut(Token)) -> Result<Usage, MindError> {
        Err(MindError::Backend("unused".into()))
    }
}

struct NullStates;

impl StateSink for NullStates {
    fn publish(&self, _state: &LupaState) {}
}

fn target_observation() -> lupa_agent::Observation {
    let mut index = ElementIndex::new();
    let tile = Rect::new(0, 0, 4000, 4000);
    let detections: Vec<Detection<'_>> = TARGET_LABELS
        .iter()
        .enumerate()
        .map(|(position, label)| Detection {
            rect: Rect::new(10 + position as i32 * 30, 10, 20, 20),
            kind: ElementKind::Button,
            score: 1.0,
            text: Some(*label),
            icon_label: None,
        })
        .collect();
    index.update(TARGET_WINDOW, &[tile], &detections);
    observe(&index, TARGET_WINDOW, &TARGET_LABELS.join(" "))
}

fn register_wake_commands(orchestrator: &Orchestrator) {
    orchestrator.register_fast_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
    orchestrator.register_fast_command(
        CommandId(2),
        "press",
        ArgSpec::Number,
        FastCommand::ClickNumber,
    );
}

struct WakeResults {
    motion: Vec<f64>,
    motion_fast: Vec<f64>,
    click: Vec<f64>,
    triggered: usize,
    utterances: usize,
}

impl WakeResults {
    fn trigger_coverage(&self) -> Option<f64> {
        (self.utterances > 0)
            .then(|| self.triggered as f64 / self.utterances as f64 * 100.0)
    }
}

static RESULTS: OnceLock<WakeResults> = OnceLock::new();

fn wake_results() -> &'static WakeResults {
    RESULTS.get_or_init(|| {
        measure_wake().unwrap_or(WakeResults {
            motion: Vec::new(),
            motion_fast: Vec::new(),
            click: Vec::new(),
            triggered: 0,
            utterances: 0,
        })
    })
}

fn measure_wake() -> Option<WakeResults> {
    GpuLock::hold().ok()?;
    let mut utterances = Vec::with_capacity(UTTERANCES);
    for index in 0..UTTERANCES {
        let speed = 120 + (index as u32 * 3) % 60;
        let phrase = WAKE_PHRASES[index % WAKE_PHRASES.len()];
        utterances.push((phrase.to_owned(), synth_utterance(speed, index, phrase).ok()?));
    }
    let config = EarsConfig {
        models: ModelPaths::default(),
        ..EarsConfig::default()
    };
    let capture: Arc<Mutex<Vec<(Instant, InputOp)>>> = Arc::new(Mutex::new(Vec::new()));
    let sink_capture = capture.clone();
    let sink: Arc<dyn InputOpSink> = Arc::new(move |operation: InputOp| {
        sink_capture.lock().unwrap().push((Instant::now(), operation));
    });
    let orchestrator = Arc::new(Orchestrator::new(
        Arc::new(UnusedBackend),
        sink,
        Arc::new(NullStates),
        Config {
            motion: Preset::Instant,
            ..Config::default()
        },
    ));
    orchestrator.set_locked(false);
    register_wake_commands(&orchestrator);
    orchestrator.observe(target_observation());
    let callback_orchestrator = orchestrator.clone();
    let emit = move |event: Event| match event {
        Event::Partial { text, .. } => {
            callback_orchestrator.fast_path_in(&text, TARGET_WINDOW);
        }
        Event::Final { text, .. } => {
            callback_orchestrator.fast_path_final(&text, TARGET_WINDOW);
        }
        _ => {}
    };
    let Ok(mut ears) = Ears::new(config, emit) else {
        return None;
    };
    if ears.load_full().is_err() {
        return None;
    }
    let mut motion = Vec::with_capacity(UTTERANCES);
    let mut motion_fast = Vec::with_capacity(UTTERANCES);
    let mut click = Vec::with_capacity(UTTERANCES);
    let mut triggered = 0usize;
    for (utterance_index, (_, samples)) in utterances.iter().enumerate() {
        let speed = 120 + (utterance_index as u32 * 3) % 60;
        orchestrator.reset_fast_path();
        capture.lock().unwrap().clear();
        if ears.push_to_talk(true).is_err() {
            return None;
        }
        let word_end_ms = speech_end_ms(samples);
        let mut padded = samples.clone();
        let aligned = padded.len().div_ceil(CHUNK_SAMPLES) * CHUNK_SAMPLES;
        padded.resize(aligned + TRAILING_SILENCE_CHUNKS * CHUNK_SAMPLES, 0.0);
        let stream_start = Instant::now();
        for (index, chunk) in padded.chunks(CHUNK_SAMPLES).enumerate() {
            let deadline = stream_start + Duration::from_nanos((index as u64 + 1) * CHUNK_NS);
            let now = Instant::now();
            if deadline > now {
                thread::sleep(deadline - now);
            }
            if ears.feed(chunk, index as u64 * CHUNK_NS).is_err() {
                return None;
            }
            let ready = {
                let ops = capture.lock().unwrap();
                ops.iter().any(|(_, op)| op.kind == op::BUTTON_DOWN)
            };
            if ready {
                break;
            }
        }
        if ears.push_to_talk(false).is_err() {
            return None;
        }
        let timings = {
            let ops = capture.lock().unwrap();
            let first = ops
                .iter()
                .find(|(_, op)| op.kind == op::MOVE)
                .map(|(at, _)| *at);
            let button = ops
                .iter()
                .find(|(_, op)| op.kind == op::BUTTON_DOWN)
                .map(|(at, _)| *at);
            if first.is_some() {
                triggered += 1;
            }
            first.zip(button)
        };
        let Some((first_at, button_at)) = timings else {
            continue;
        };
        let motion_ms = first_at.duration_since(stream_start).as_secs_f64() * 1e3 - word_end_ms;
        let click_ms = button_at.duration_since(stream_start).as_secs_f64() * 1e3 - word_end_ms;
        if speed <= 150 {
            motion.push(motion_ms);
        } else {
            motion_fast.push(motion_ms);
        }
        click.push(click_ms);
    }
    Some(WakeResults {
        motion,
        motion_fast,
        click,
        triggered,
        utterances: UTTERANCES,
    })
}

pub struct WakeFirstMotion;

impl Bench for WakeFirstMotion {
    fn id(&self) -> &'static str {
        "wake.first_motion"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_model()
    }

    fn run(&self, recorder: &mut Recorder) {
        for &sample in &wake_results().motion {
            recorder.record(sample);
        }
    }
}

pub struct WakeFirstMotionFast;

impl Bench for WakeFirstMotionFast {
    fn id(&self) -> &'static str {
        "wake.first_motion_fast"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_model()
    }

    fn run(&self, recorder: &mut Recorder) {
        for &sample in &wake_results().motion_fast {
            recorder.record(sample);
        }
    }
}

pub struct WakeTriggerCoverage;

impl Bench for WakeTriggerCoverage {
    fn id(&self) -> &'static str {
        "wake.trigger_coverage"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_model()
    }

    fn run(&self, recorder: &mut Recorder) {
        let results = wake_results();
        if let Some(coverage) = results.trigger_coverage() {
            recorder.record(coverage);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        let results = wake_results();
        let coverage = results.trigger_coverage().unwrap_or(0.0);
        Some(DetailTable {
            title: "Wake first-motion trigger coverage".into(),
            headers: vec![
                "utterances".into(),
                "triggered".into(),
                "coverage %".into(),
                "phrases".into(),
            ],
            rows: vec![vec![
                results.utterances.to_string(),
                results.triggered.to_string(),
                format!("{coverage:.2}"),
                WAKE_PHRASES.join(", "),
            ]],
            note: "Every utterance must emit a motion op; coverage gate is 99%. Phrases come from the app command vocabulary.".to_owned(),
        })
    }
}

pub struct WakeFirstClick;

impl Bench for WakeFirstClick {
    fn id(&self) -> &'static str {
        "wake.first_click"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_model()
    }

    fn run(&self, recorder: &mut Recorder) {
        for &sample in &wake_results().click {
            recorder.record(sample);
        }
    }
}

const MODEL_SAMPLES: usize = 20;

#[derive(Default)]
struct ModelResults {
    wakeword: Vec<f64>,
    vad: Vec<f64>,
    smart_turn: Vec<f64>,
    foreword: Vec<f64>,
    eps: String,
}

static MODEL_RESULTS: OnceLock<ModelResults> = OnceLock::new();

fn model_results() -> &'static ModelResults {
    MODEL_RESULTS.get_or_init(measure_models)
}

fn stats_of(samples: &[f64]) -> Stats {
    let mut recorder = Recorder::with_capacity(samples.len().max(1));
    for sample in samples {
        recorder.record(*sample);
    }
    recorder.stats()
}

fn model_detail(title: &str, samples: &[f64], eps: &str) -> DetailTable {
    let stats = stats_of(samples);
    DetailTable {
        title: title.to_owned(),
        headers: vec![
            "samples".into(),
            "p50 ms".into(),
            "p99 ms".into(),
            "max ms".into(),
            "ep".into(),
        ],
        rows: vec![vec![
            samples.len().to_string(),
            format!("{:.3}", stats.p50),
            format!("{:.3}", stats.p99),
            format!("{:.3}", stats.max),
            eps.to_owned(),
        ]],
        note: format!("{MODEL_SAMPLES} samples after warmup; ep = {eps}"),
    }
}

fn measure_models() -> ModelResults {
    let mut results = ModelResults::default();
    if GpuLock::hold().is_err() {
        return results;
    }
    let paths = ModelPaths::default();
    let Ok(audio) = synth_utterance(140, 0, "click search") else {
        return results;
    };
    if audio.len() < CHUNK_SAMPLES * MODEL_SAMPLES {
        return results;
    }
    if let Ok(mut wake) = WakeWord::new_with_ep(&paths.wake, 0.5, Ep::Cpu) {
        let frame = 2 * CHUNK_SAMPLES;
        let mut wake_audio = audio.clone();
        wake_audio.resize(frame * MODEL_SAMPLES, 0.0);
        for chunk in wake_audio.chunks_exact(frame).take(MODEL_SAMPLES) {
            let started = Instant::now();
            if wake.score(chunk).is_err() {
                break;
            }
            results
                .wakeword
                .push(started.elapsed().as_secs_f64() * 1e3);
        }
    }
    if let Ok(vad) = Vad::new_with_ep(&paths.vad, Ep::Cpu) {
        let _ = vad.accept(&audio[..512.min(audio.len())]);
        vad.reset();
        for chunk in audio.chunks(512).take(MODEL_SAMPLES) {
            let started = Instant::now();
            let _ = vad.accept(chunk);
            results.vad.push(started.elapsed().as_secs_f64() * 1e3);
        }
    }
    let mut clip = audio
        .iter()
        .copied()
        .take(3 * 16_000)
        .collect::<Vec<f32>>();
    clip.resize(3 * 16_000, 0.0);
    let mut eot_ep = Ep::Cpu;
    if let Ok(mut eot) = EndOfTurn::new_with_ep(EotModel::SmartTurn, &paths.smart_turn, Ep::Cuda) {
        eot_ep = eot.ep();
        let _ = eot.probability(&clip);
        for _ in 0..MODEL_SAMPLES {
            let started = Instant::now();
            if eot.probability(&clip).is_err() {
                break;
            }
            results
                .smart_turn
                .push(started.elapsed().as_secs_f64() * 1e3);
        }
    }
    let mut foreword_ep = Ep::Cpu;
    if let Ok(mut stt) = PredictiveStt::new_with_ep(&paths.foreword, Ep::Cuda) {
        foreword_ep = stt.ep();
        let silence = vec![0.0f32; CHUNK_SAMPLES * 8];
        let _ = stt.feed(&silence);
        stt.reset();
        let step_samples = 2 * CHUNK_SAMPLES;
        let mut foreword_audio = audio.clone();
        foreword_audio.resize(step_samples * MODEL_SAMPLES, 0.0);
        for chunk in foreword_audio.chunks_exact(step_samples).take(MODEL_SAMPLES) {
            let started = Instant::now();
            if stt.feed(chunk).is_err() {
                break;
            }
            results
                .foreword
                .push(started.elapsed().as_secs_f64() * 1e3);
        }
    }
    results.eps = format!(
        "wake=Cpu vad=Cpu smart_turn={eot_ep} foreword={foreword_ep}"
    );
    results
}

pub struct WakeWordStep;

impl Bench for WakeWordStep {
    fn id(&self) -> &'static str {
        "wake.wakeword"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_model()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &model_results().wakeword {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(model_detail(
            "wake word step latency",
            &model_results().wakeword,
            &model_results().eps,
        ))
    }
}

pub struct VadStep;

impl Bench for VadStep {
    fn id(&self) -> &'static str {
        "wake.vad"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_model()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &model_results().vad {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(model_detail(
            "VAD step latency",
            &model_results().vad,
            &model_results().eps,
        ))
    }
}

pub struct SmartTurnStep;

impl Bench for SmartTurnStep {
    fn id(&self) -> &'static str {
        "wake.smart_turn"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_model()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &model_results().smart_turn {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(model_detail(
            "SmartTurn step latency",
            &model_results().smart_turn,
            &model_results().eps,
        ))
    }
}

pub struct ForewordStep;

impl Bench for ForewordStep {
    fn id(&self) -> &'static str {
        "wake.foreword"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_model()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &model_results().foreword {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(model_detail(
            "Foreword step latency",
            &model_results().foreword,
            &model_results().eps,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speech_end_uses_last_loud_sample() {
        let mut samples = vec![0.0f32; 1600];
        samples[100] = 0.5;
        samples[799] = 0.2;
        let end = speech_end_ms(&samples);
        assert!((end - 50.0).abs() < 1e-9, "end={end}");
        assert_eq!(speech_end_ms(&[0.0; 160]), 0.0);
    }

    #[test]
    fn wake_uses_at_least_five_distinct_command_phrases() {
        let unique: std::collections::BTreeSet<&str> = WAKE_PHRASES.into_iter().collect();
        assert_eq!(unique.len(), WAKE_PHRASES.len());
        assert!(unique.len() >= 5);
        let pack = LanguagePack::english();
        for phrase in WAKE_PHRASES {
            let verb = phrase.split_whitespace().next().unwrap();
            assert!(
                pack.phrase(verb).is_some(),
                "phrase {phrase:?} verb {verb:?} not in command pack"
            );
        }
    }

    #[test]
    fn wake_phrases_emit_motion_through_fast_path() {
        let ops = Arc::new(Mutex::new(Vec::new()));
        let collector = ops.clone();
        let sink: Arc<dyn InputOpSink> = Arc::new(move |operation: InputOp| {
            collector.lock().unwrap().push(operation);
        });
        let orchestrator = Orchestrator::new(
            Arc::new(UnusedBackend),
            sink,
            Arc::new(NullStates),
            Config {
                motion: Preset::Instant,
                ..Config::default()
            },
        );
        orchestrator.set_locked(false);
        register_wake_commands(&orchestrator);
        orchestrator.observe(target_observation());
        for phrase in WAKE_PHRASES {
            orchestrator.reset_fast_path();
            ops.lock().unwrap().clear();
            let matched = orchestrator.fast_path_final(phrase, TARGET_WINDOW);
            assert!(matched, "phrase {phrase:?} did not match");
            let deadline = Instant::now() + Duration::from_millis(200);
            loop {
                let saw_motion = ops.lock().unwrap().iter().any(|op| op.kind == op::MOVE);
                if saw_motion {
                    break;
                }
                assert!(Instant::now() < deadline, "phrase {phrase:?} emitted no motion");
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}
