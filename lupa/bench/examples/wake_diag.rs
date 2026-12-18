use std::fs;
use std::path::Path;
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lupa_agent::{
    Config, FastCommand, InputOpSink, LupaState, Orchestrator, StateSink, observe,
};
use lupa_core::ids::AgentId;
use lupa_core::proto::{InputOp, op};
use lupa_ears::capture::{CHUNK_NS, CHUNK_SAMPLES};
use lupa_ears::models::ModelPaths;
use lupa_ears::resample::to_16k;
use lupa_ears::{Ears, EarsConfig, Event};
use lupa_eyes::{Detection, ElementIndex, ElementKind, Rect};
use lupa_hands::Preset;
use lupa_intents::{ArgSpec, CommandId};
use lupa_mind::{Backend, Error as MindError, Request, Token, Usage};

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
const TARGET_WINDOW: u64 = 10;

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
        "lupa-wake-diag-{}-{index}.wav",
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

fn main() {
    let mut utterances = Vec::with_capacity(UTTERANCES);
    for index in 0..UTTERANCES {
        let speed = 120 + (index as u32 * 3) % 60;
        let phrase = WAKE_PHRASES[index % WAKE_PHRASES.len()];
        utterances.push((phrase, speed, synth_utterance(speed, index, phrase).unwrap()));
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
    let events: Arc<Mutex<Vec<(String, String, bool)>>> = Arc::new(Mutex::new(Vec::new()));
    let event_capture = events.clone();
    let callback_orchestrator = orchestrator.clone();
    let emit = move |event: Event| match event {
        Event::Partial { text, .. } => {
            let hit = callback_orchestrator.fast_path_in(&text, TARGET_WINDOW);
            event_capture
                .lock()
                .unwrap()
                .push(("partial".into(), text, hit));
        }
        Event::Final { text, .. } => {
            let hit = callback_orchestrator.fast_path_final(&text, TARGET_WINDOW);
            event_capture
                .lock()
                .unwrap()
                .push(("final".into(), text, hit));
        }
        Event::Wake { .. } => {
            event_capture
                .lock()
                .unwrap()
                .push(("wake".into(), String::new(), false));
        }
        _ => {}
    };
    let mut ears = Ears::new(config, emit).unwrap();
    ears.load_full().unwrap();
    for (utterance_index, (phrase, speed, samples)) in utterances.iter().enumerate() {
        orchestrator.reset_fast_path();
        capture.lock().unwrap().clear();
        events.lock().unwrap().clear();
        ears.push_to_talk(true).unwrap();
        let mut padded = samples.clone();
        let aligned = padded.len().div_ceil(CHUNK_SAMPLES) * CHUNK_SAMPLES;
        padded.resize(aligned + TRAILING_SILENCE_CHUNKS * CHUNK_SAMPLES, 0.0);
        let stream_start = Instant::now();
        let mut first_motion_ms: Option<f64> = None;
        for (index, chunk) in padded.chunks(CHUNK_SAMPLES).enumerate() {
            ears.feed(chunk, index as u64 * CHUNK_NS).unwrap();
            let ops = capture.lock().unwrap();
            if let Some((at, _)) = ops.iter().find(|(_, op)| op.kind == op::MOVE) {
                first_motion_ms = Some(at.duration_since(stream_start).as_secs_f64() * 1e3);
            }
            if ops.iter().any(|(_, op)| op.kind == op::BUTTON_DOWN) {
                break;
            }
        }
        ears.push_to_talk(false).unwrap();
        let has_button = capture
            .lock()
            .unwrap()
            .iter()
            .any(|(_, op)| op.kind == op::BUTTON_DOWN);
        let events = events.lock().unwrap().clone();
        let value = serde_json::json!({
            "index": utterance_index,
            "phrase": phrase,
            "speed": speed,
            "triggered": first_motion_ms.is_some(),
            "first_motion_ms": first_motion_ms,
            "has_button": has_button,
            "events": events.iter().map(|(kind, text, hit)| serde_json::json!({
                "kind": kind,
                "text": text,
                "hit": hit,
            })).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string(&value).unwrap());
    }
    let _ = AgentId(0);
}
