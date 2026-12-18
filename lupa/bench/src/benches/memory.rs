use std::sync::OnceLock;
use std::time::Instant;

use lupa_memory::{Embedder, OrtEmbedder};

use crate::gpu::GpuLock;
use crate::recorder::{Recorder, Stats};
use crate::runner::{Bench, DetailTable};

const SAMPLES: usize = 20;
const TEXT: &str = "the quick brown fox jumps over the lazy dog";

#[derive(Default)]
struct Results {
    samples: Vec<f64>,
    ep: String,
    dim: usize,
    error: Option<String>,
}

static RESULTS: OnceLock<Results> = OnceLock::new();

fn missing_model() -> Option<String> {
    let dir = OrtEmbedder::model_dir();
    if !OrtEmbedder::files_present(&dir) {
        return Some(format!("missing memory embedder: {}", dir.display()));
    }
    None
}

fn measure() -> Results {
    let mut result = Results::default();
    if let Err(error) = GpuLock::hold() {
        result.error = Some(format!("gpu lock: {error}"));
        return result;
    }
    let dir = OrtEmbedder::model_dir();
    let embedder = match OrtEmbedder::load_with_ep(&dir, lupa_memory::default_ep()) {
        Ok(embedder) => embedder,
        Err(error) => {
            result.error = Some(format!("load memory embedder: {error}"));
            return result;
        }
    };
    result.ep = embedder.ep().to_string();
    result.dim = embedder.dim();
    for _ in 0..2 {
        let _ = embedder.embed_doc(TEXT);
    }
    for _ in 0..SAMPLES {
        let started = Instant::now();
        let vector = embedder.embed_doc(TEXT);
        if vector.len() != embedder.dim() {
            result.error = Some(format!("embedding dim {} != {}", vector.len(), embedder.dim()));
            break;
        }
        result
            .samples
            .push(started.elapsed().as_secs_f64() * 1e3);
    }
    result
}

fn results() -> &'static Results {
    RESULTS.get_or_init(measure)
}

fn stats_of(samples: &[f64]) -> Stats {
    let mut recorder = Recorder::with_capacity(samples.len().max(1));
    for sample in samples {
        recorder.record(*sample);
    }
    recorder.stats()
}

pub struct MemoryEmbedder;

impl Bench for MemoryEmbedder {
    fn id(&self) -> &'static str {
        "memory.embedder"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_model()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &results().samples {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        let result = results();
        let stats = stats_of(&result.samples);
        Some(DetailTable {
            title: "memory bge-small embedder step latency".into(),
            headers: vec![
                "samples".into(),
                "p50 ms".into(),
                "p99 ms".into(),
                "max ms".into(),
                "ep".into(),
                "dim".into(),
                "error".into(),
            ],
            rows: vec![vec![
                result.samples.len().to_string(),
                format!("{:.3}", stats.p50),
                format!("{:.3}", stats.p99),
                format!("{:.3}", stats.max),
                result.ep.clone(),
                result.dim.to_string(),
                result.error.clone().unwrap_or_else(|| "ok".into()),
            ]],
            note: format!(
                "model {} on ep {}; {SAMPLES} samples after 2 warmups",
                lupa_memory::BGE_MODEL_ID,
                result.ep
            ),
        })
    }
}
