use std::fs;
use std::path::{Path, PathBuf};

use lupa_memory::{
    Candidate, Embedder, Kind, Memory, OrtEmbedder, Resolution, RetrieveOpts, WriteOutcome,
};

use super::{Skip, SuiteOutput, SuiteResult};
use crate::dataset::memory as dataset;

const RECALL_K: usize = 5;

fn seed(path: &Path, texts: &[String], embedder: &dyn Embedder) -> Result<Vec<u64>, String> {
    let mem = Memory::open(path, embedder.dim())
        .map_err(|e| format!("open memory {}: {e}", path.display()))?;
    let mut ids = Vec::with_capacity(texts.len());
    for text in texts {
        let candidate = Candidate::new(Kind::Fact, text);
        let outcome = mem
            .resolve(&candidate, 0, Resolution::Add, embedder)
            .map_err(|e| format!("seed memory: {e}"))?;
        match outcome {
            WriteOutcome::Added(record) => ids.push(record.id),
            other => return Err(format!("seed memory unexpected outcome: {other:?}")),
        }
    }
    mem.flush_access().map_err(|e| format!("flush memory: {e}"))?;
    Ok(ids)
}

fn recall_at_k(path: &Path, texts: &[String], queries: &[String], embedder: &dyn Embedder, k: usize) -> Result<f64, String> {
    let ids = seed(path, texts, embedder)?;
    let mem = Memory::open(path, embedder.dim())
        .map_err(|e| format!("reopen memory {}: {e}", path.display()))?;
    let opts = RetrieveOpts::default();
    let mut found = 0usize;
    for (index, query) in queries.iter().enumerate() {
        let hits = mem
            .retrieve(query, embedder, k, &opts)
            .map_err(|e| format!("retrieve: {e}"))?;
        if hits.iter().any(|hit| hit.id == ids[index]) {
            found += 1;
        }
    }
    Ok(found as f64 / queries.len() as f64)
}

pub fn run() -> SuiteResult {
    let set = dataset::load_recall().map_err(Skip::new)?;
    let model_dir = OrtEmbedder::model_dir();
    if !OrtEmbedder::files_present(&model_dir) {
        return Err(Skip::new(format!(
            "missing bge model at {}",
            model_dir.display()
        )));
    }
    let embedder = OrtEmbedder::load(&model_dir)
        .map_err(|e| Skip::new(format!("load bge embedder: {e}")))?;
    let tmp_dir: PathBuf = std::env::temp_dir().join(format!(
        "lupa-eval-memory-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).map_err(|e| Skip::new(format!("{}: {e}", tmp_dir.display())))?;
    let db_path = tmp_dir.join("memory.redb");
    let result = recall_at_k(
        &db_path,
        &set.texts,
        &set.queries,
        &embedder,
        RECALL_K,
    );
    let _ = fs::remove_dir_all(&tmp_dir);
    let recall = result.map_err(Skip::new)?;
    let mut out = SuiteOutput::new(set.queries.len());
    out.push(
        "memory.recall_at_5",
        recall,
        set.queries.len(),
        Some(format!(
            "method=bm25+bge model={} dim={} k={RECALL_K} sha256={}",
            embedder.id(),
            embedder.dim(),
            set.sha256
        )),
    );
    Ok(out)
}
