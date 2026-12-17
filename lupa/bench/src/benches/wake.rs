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
use lupa_ears::models::ModelPaths;
use lupa_ears::predictive::PredictiveModel;
use lupa_ears::resample::to_16k;
use lupa_ears::{Ears, EarsConfig, Event};
use lupa_eyes::{Detection, ElementIndex, ElementKind, Rect};
use lupa_hands::{Batch, Button, Point, Preset};
use lupa_intents::{
    ArgSpec, Command, CommandId, LanguagePack, Matcher, Phrase, Registry, Revision, Source,
    VocabKind, Vocabulary,
};
use lupa_mind::{Backend, Error as MindError, Request, Token, Usage};

use crate::recorder::Recorder;
use crate::runner::Bench;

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

const UTTERANCES: usize = 24;
const MIN_UTTERANCES: usize = 20;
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

fn synth_utterance(speed: u32, index: usize) -> Result<Vec<f32>, String> {
    let path = std::env::temp_dir().join(format!(
        "lupa-bench-wake-{}-{index}.wav",
        std::process::id()
    ));
    let status = ProcessCommand::new("espeak-ng")
        .args(["-v", "en-us", "-s", &speed.to_string(), "-w"])
        .arg(&path)
        .arg("click search")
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
    let detections = [Detection {
        rect: Rect::new(10, 10, 20, 20),
        kind: ElementKind::Button,
        score: 1.0,
        text: Some("Search"),
        icon_label: None,
    }];
    index.update(TARGET_WINDOW, &[tile], &detections);
    observe(&index, TARGET_WINDOW, "Search")
}

struct WakeResults {
    motion: Vec<f64>,
    click: Vec<f64>,
}

static RESULTS: OnceLock<WakeResults> = OnceLock::new();

fn wake_results() -> &'static WakeResults {
    RESULTS.get_or_init(|| measure_wake().unwrap_or(WakeResults {
        motion: Vec::new(),
        click: Vec::new(),
    }))
}

fn measure_wake() -> Option<WakeResults> {
    let mut utterances = Vec::with_capacity(UTTERANCES);
    for index in 0..UTTERANCES {
        let speed = 120 + (index as u32 * 3) % 60;
        utterances.push(synth_utterance(speed, index).ok()?);
    }
    let config = EarsConfig {
        models: ModelPaths::default(),
        predictive_model: Some(PredictiveModel::Foreword),
        eot_model: None,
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
    orchestrator.register_fast_command(
        CommandId(1),
        "click",
        ArgSpec::Target,
        FastCommand::ClickTarget,
    );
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
    let mut click = Vec::with_capacity(UTTERANCES);
    for samples in &utterances {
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
                !ops.is_empty() && ops.iter().any(|(_, op)| op.kind == op::BUTTON_DOWN)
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
            let first = ops.first().map(|(at, _)| *at);
            let button = ops
                .iter()
                .find(|(_, op)| op.kind == op::BUTTON_DOWN)
                .map(|(at, _)| *at);
            first.zip(button)
        };
        let Some((first_at, button_at)) = timings else {
            continue;
        };
        let motion_ms = first_at.duration_since(stream_start).as_secs_f64() * 1e3 - word_end_ms;
        let click_ms = button_at.duration_since(stream_start).as_secs_f64() * 1e3 - word_end_ms;
        motion.push(motion_ms);
        click.push(click_ms);
    }
    if motion.len() < MIN_UTTERANCES {
        return None;
    }
    Some(WakeResults { motion, click })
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
}
