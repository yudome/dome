use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::time::Instant;

use lupa_ortenv::Ep;
use sha2::{Digest, Sha256};

use super::*;

const RETRIEVAL_P99_GATE_MS: f64 = 10.0;

fn xorshift(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn trim_allocator() {
    #[cfg(target_env = "gnu")]
    unsafe {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        malloc_trim(0);
    }
}

fn rss_kb() -> (u64, u64) {
    let mut rss = 0_u64;
    let mut hwm = 0_u64;
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(v) = line.strip_prefix("VmRSS:") {
                rss = v
                    .split_whitespace()
                    .next()
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(0);
            } else if let Some(v) = line.strip_prefix("VmHWM:") {
                hwm = v
                    .split_whitespace()
                    .next()
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(0);
            }
        }
    }
    (rss, hwm)
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn synthetic_record(id: u64, dim: usize, state: &mut u64, now: i64) -> MemoryRecord {
    let vocab = 50_000_u64;
    let mut words = String::new();
    for i in 0..6 {
        if i > 0 {
            words.push(' ');
        }
        let w = xorshift(state) % vocab;
        words.push_str(&format!("w{w}"));
    }
    let text = format!("{words} notes");
    let kind = match id % 4 {
        0 => Kind::Fact,
        1 => Kind::Preference,
        2 => Kind::Procedure,
        _ => Kind::Episode,
    };
    let mut embedding = Vec::with_capacity(dim);
    for _ in 0..dim {
        let v = (xorshift(state) as f64 / u64::MAX as f64) * 2.0 - 1.0;
        embedding.push(v as f32);
    }
    let hash = format!(
        "{:016x}{:016x}{:016x}{:016x}",
        id.wrapping_mul(0x9E37_79B9_7F4A_7C15),
        id ^ 0xA5A5_A5A5_A5A5_A5A5,
        id.rotate_left(17),
        id.wrapping_mul(3)
    );
    MemoryRecord {
        id,
        kind,
        text,
        user: None,
        subject: None,
        predicate: None,
        object: None,
        status: Status::Active,
        importance: 0.3 + ((id % 7) as f32) * 0.1,
        confidence: 0.7,
        source: Source::Manual,
        source_session: None,
        source_turn: None,
        valid_from: Some(now),
        valid_to: None,
        recorded_at: now - (id as i64 % 1_000_000),
        updated_at: now,
        superseded_by: None,
        content_hash: hash,
        pinned: false,
        last_accessed_at: None,
        access_count: 0,
        embedding,
    }
}

fn seed_db(path: &Path, n: usize, dim: usize) {
    ensure_path(path).unwrap();
    let db = db_builder().create(path).unwrap();
    set_perm(path, 0o600).unwrap();
    init_db(&db, dim).unwrap();
    let mut state = 0x1234_5678_9ABC_DEF0_u64;
    let now = now_secs();
    let mut id = 1_u64;
    let end = n as u64 + 1;
    while id < end {
        let batch_end = (id + 4095).min(end);
        let mut recs = Vec::with_capacity((batch_end - id) as usize);
        for i in id..batch_end {
            recs.push(synthetic_record(i, dim, &mut state, now));
        }
        persist(&db, &recs, &[], &[], None, true).unwrap();
        id = batch_end;
    }
}

struct BenchEmbedder {
    dim: usize,
    q: Vec<f32>,
}

impl Embedder for BenchEmbedder {
    fn embed_query(&self, _text: &str) -> Vec<f32> {
        self.q.clone()
    }

    fn embed_doc(&self, _text: &str) -> Vec<f32> {
        self.q.clone()
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn id(&self) -> &str {
        "bench-fake"
    }
}

#[test]
#[ignore]
fn bench_memory() {
    let sizes: Vec<usize> = match std::env::var("LUPA_BENCH_SIZES") {
        Ok(s) => s
            .split(',')
            .filter_map(|x| x.trim().parse::<usize>().ok())
            .collect(),
        Err(_) => vec![10_000, 100_000, 1_000_000],
    };
    let dim = 384_usize;
    let query = "w17 w291 w1024";
    let mut qstate = 0xFEED_FACE_CAFE_BEEF_u64;
    let mut q = Vec::with_capacity(dim);
    for _ in 0..dim {
        let v = (xorshift(&mut qstate) as f64 / u64::MAX as f64) * 2.0 - 1.0;
        q.push(v as f32);
    }
    let emb = BenchEmbedder { dim, q };
    println!(
        "| n | mode | open_rebuild_ms | p50_ms | p95_ms | p99_ms | snapshot_open_ms | snapshot_save_ms | file_mb | rss_mb | hwm_mb | seed_s |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    for &n in &sizes {
        let dir = std::env::temp_dir().join(format!(
            "lupa-memory-bench-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("memory.redb");
        let seed_t = Instant::now();
        seed_db(&path, n, dim);
        let seed_s = seed_t.elapsed().as_secs_f64();
        let t = Instant::now();
        let mem = open_inner(&path, dim, Some(VecMode::Float)).unwrap();
        let open_rebuild_ms = t.elapsed().as_secs_f64() * 1000.0;
        mem.lock().save_snapshot = false;
        let opts = RetrieveOpts::default();
        let mut results = Vec::new();
        for mode in [VecMode::Float, VecMode::Bit] {
            mem.lock().vec_mode = mode;
            for _ in 0..3 {
                let hits = mem.retrieve(query, &emb, 8, &opts).unwrap();
                std::hint::black_box(&hits);
            }
            mem.flush_access().unwrap();
            let samples = if n <= 10_000 { 200 } else { 25 };
            let mut times = Vec::with_capacity(samples);
            let mut hit_count = 0;
            for _ in 0..samples {
                let t = Instant::now();
                let hits = mem.retrieve(query, &emb, 8, &opts).unwrap();
                let dt = t.elapsed().as_secs_f64() * 1000.0;
                hit_count = hits.len();
                std::hint::black_box(&hits);
                times.push(dt);
            }
            assert!(hit_count > 0);
            trim_allocator();
            let (rss, hwm) = rss_kb();
            times.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let p50 = times[times.len() / 2];
            let p95 =
                times[((times.len() as f64 * 0.95).ceil() as usize - 1).min(times.len() - 1)];
            let p99 =
                times[((times.len() as f64 * 0.99).ceil() as usize - 1).min(times.len() - 1)];
            if n == 10_000 {
                assert!(
                    p99 <= RETRIEVAL_P99_GATE_MS,
                    "10k retrieval p99 {p99:.3} ms exceeds gate {RETRIEVAL_P99_GATE_MS} ms"
                );
            }
            results.push((mode, p50, p95, p99, rss, hwm));
        }
        mem.flush_access().unwrap();
        let save_t = Instant::now();
        {
            let inner = mem.lock();
            snapshot::save_if_stale(&inner).unwrap();
        }
        {
            let mut inner = mem.lock();
            if let Some(db) = inner.db.as_mut() {
                maybe_compact(db, &path).unwrap();
            }
        }
        let snapshot_save_ms = save_t.elapsed().as_secs_f64() * 1000.0;
        drop(mem);
        trim_allocator();
        let snap_t = Instant::now();
        let snap_mem = open_inner(&path, dim, Some(VecMode::Bit)).unwrap();
        let snapshot_open_ms = snap_t.elapsed().as_secs_f64() * 1000.0;
        snap_mem.lock().save_snapshot = false;
        assert_eq!(snap_mem.lock().slots.ids.len(), n);
        trim_allocator();
        let (rss_snap, hwm_snap) = rss_kb();
        let indices: Vec<u64> = snap_mem
            .retrieve(query, &emb, 8, &opts)
            .unwrap()
            .into_iter()
            .map(|h| h.id)
            .collect();
        std::hint::black_box(&indices);
        drop(snap_mem);
        let final_mb = mb(fs::metadata(&path).unwrap().len());
        let _ = fs::remove_dir_all(&dir);
        trim_allocator();
        for (mode, p50, p95, p99, rss, hwm) in results {
            println!(
                "| {n} | {mode:?} | {open_rebuild_ms:.1} | {p50:.3} | {p95:.3} | {p99:.3} | {snapshot_open_ms:.1} | {snapshot_save_ms:.1} | {final_mb:.1} | {:.1} | {:.1} | {seed_s:.1} |",
                mb(rss.max(rss_snap) * 1024),
                mb(hwm.max(hwm_snap) * 1024)
            );
        }
    }
}

struct MapEmbedder {
    dim: usize,
    map: HashMap<String, Vec<f32>>,
}

impl Embedder for MapEmbedder {
    fn embed_query(&self, text: &str) -> Vec<f32> {
        self.embed_doc(text)
    }

    fn embed_doc(&self, text: &str) -> Vec<f32> {
        if let Some(v) = self.map.get(text) {
            return v.clone();
        }
        let mut v = vec![0.0_f32; self.dim];
        for (i, b) in text.bytes().enumerate() {
            v[(b as usize + i) % self.dim] += 1.0;
        }
        v
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn id(&self) -> &str {
        "map-v1"
    }
}

#[test]
fn bit_mode_matches_float() {
    let dir = std::env::temp_dir().join(format!("lupa-memory-bit-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let path = dir.join("memory.redb");
    let dim = 16_usize;
    let mut alpha = vec![0.0_f32; dim];
    alpha[0] = 1.0;
    let mut beta = vec![0.0_f32; dim];
    beta[1] = 1.0;
    let mut gamma = vec![0.0_f32; dim];
    gamma[0] = 0.7;
    gamma[1] = 0.7;
    let emb = MapEmbedder {
        dim,
        map: HashMap::from([
            ("alpha doc".to_string(), alpha),
            ("beta doc".to_string(), beta),
            ("gamma doc".to_string(), gamma),
            ("alpha query".to_string(), {
                let mut v = vec![0.0_f32; dim];
                v[0] = 1.0;
                v
            }),
        ]),
    };
    {
        let mem = open_inner(&path, dim, Some(VecMode::Float)).unwrap();
        for text in ["alpha doc", "beta doc", "gamma doc"] {
            let out = mem.write(&Candidate::new(Kind::Fact, text), &emb).unwrap();
            assert!(matches!(out, WriteOutcome::Added(_)));
        }
    }
    let float_ids: Vec<u64> = {
        let mem = open_inner(&path, dim, Some(VecMode::Float)).unwrap();
        mem.retrieve("alpha query", &emb, 4, &RetrieveOpts::default())
            .unwrap()
            .into_iter()
            .map(|h| h.id)
            .collect()
    };
    let bit_ids: Vec<u64> = {
        let mem = open_inner(&path, dim, Some(VecMode::Bit)).unwrap();
        mem.retrieve("alpha query", &emb, 4, &RetrieveOpts::default())
            .unwrap()
            .into_iter()
            .map(|h| h.id)
            .collect()
    };
    assert!(!float_ids.is_empty());
    assert_eq!(float_ids, bit_ids);
    let _ = fs::remove_dir_all(&dir);
}

fn gpu_used_mb() -> Option<u64> {
    let out = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=memory.used", "--format=csv,noheader,nounits"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().parse::<u64>().ok())
        .min()
}

fn percentiles(times: &mut [f64]) -> (f64, f64) {
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p = |q: f64| -> f64 {
        let idx = ((times.len() as f64 * q).ceil() as usize)
            .saturating_sub(1)
            .min(times.len() - 1);
        times[idx]
    };
    (p(0.5), p(0.99))
}

#[test]
#[ignore]
fn bench_embed() {
    let dir = OrtEmbedder::model_dir();
    assert!(
        OrtEmbedder::files_present(&dir),
        "model files missing at {}",
        dir.display()
    );
    let sentence = "The physician reviewed the patient chart before morning rounds.";
    println!(
        "| ep | actual | load_s | dim | p50_ms | p99_ms | gpu_used_mb | gpu_delta_mb |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    for ep in [Ep::Cuda, Ep::Cpu] {
        let before = gpu_used_mb();
        let t = Instant::now();
        let embedder = OrtEmbedder::load_with_ep(&dir, ep).unwrap();
        let load_s = t.elapsed().as_secs_f64();
        for _ in 0..10 {
            std::hint::black_box(embedder.embed_doc(sentence));
        }
        let mut times = Vec::with_capacity(200);
        for _ in 0..200 {
            let t = Instant::now();
            let v = embedder.embed_doc(sentence);
            times.push(t.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(v.len(), OrtEmbedder::DIM);
            std::hint::black_box(&v);
        }
        let used = gpu_used_mb();
        let (p50, p99) = percentiles(&mut times);
        let delta = match (before, used) {
            (Some(b), Some(u)) => u.saturating_sub(b).to_string(),
            _ => "n/a".into(),
        };
        println!(
            "| {ep} | {} | {load_s:.2} | {} | {p50:.3} | {p99:.3} | {} | {delta} |",
            embedder.ep(),
            embedder.dim(),
            used.map(|u| u.to_string()).unwrap_or_else(|| "n/a".into())
        );
        drop(embedder);
    }
}

#[derive(Clone, Copy, Debug)]
struct RecallReport {
    bm25: f64,
    hashing: f64,
    bge: f64,
}

fn seed_embedded(path: &Path, dim: usize, texts: &[String], emb: &dyn Embedder) {
    ensure_path(path).unwrap();
    let db = db_builder().create(path).unwrap();
    set_perm(path, 0o600).unwrap();
    let _ = init_db(&db, dim).unwrap();
    let now = now_secs();
    let mut recs = Vec::with_capacity(texts.len());
    for (i, text) in texts.iter().enumerate() {
        let id = i as u64 + 1;
        let embedding = emb.embed_doc(text);
        recs.push(MemoryRecord {
            id,
            kind: Kind::Fact,
            text: text.clone(),
            user: None,
            subject: None,
            predicate: None,
            object: None,
            status: Status::Active,
            importance: 0.5,
            confidence: 0.7,
            source: Source::Manual,
            source_session: None,
            source_turn: None,
            valid_from: Some(now),
            valid_to: None,
            recorded_at: now,
            updated_at: now,
            superseded_by: None,
            content_hash: content_hash(text),
            pinned: false,
            last_accessed_at: None,
            access_count: 0,
            embedding,
        });
    }
    persist(&db, &recs, &[], &[], Some(emb.id()), true).unwrap();
}

fn recall_hybrid(
    name: &str,
    texts: &[String],
    queries: &[String],
    emb: &dyn Embedder,
) -> f64 {
    let dir = std::env::temp_dir().join(format!(
        "lupa-memory-recall-{}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let path = dir.join("memory.redb");
    seed_embedded(&path, emb.dim(), texts, emb);
    let mem = open_inner(&path, emb.dim(), Some(VecMode::Float)).unwrap();
    mem.lock().save_snapshot = false;
    let opts = RetrieveOpts::default();
    let mut found = 0usize;
    for (i, query) in queries.iter().enumerate() {
        let target = i as u64 + 1;
        let hits = mem.retrieve(query, emb, 5, &opts).unwrap();
        if hits.iter().any(|h| h.id == target) {
            found += 1;
        }
    }
    drop(mem);
    let _ = fs::remove_dir_all(&dir);
    found as f64 / queries.len() as f64
}

fn recall_path() -> PathBuf {
    lupa_core::paths::eval().join("memory/recall_pairs.tsv")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn recall_set(path: &Path) -> std::result::Result<(Vec<String>, Vec<String>), String> {
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let actual = sha256_hex(&bytes);
    let sha_path = path.with_file_name("recall_pairs.tsv.sha256");
    let sha_text = fs::read_to_string(&sha_path)
        .map_err(|error| format!("{}: {error}", sha_path.display()))?;
    let recorded = sha_text
        .split_whitespace()
        .next()
        .ok_or_else(|| format!("empty sha file: {}", sha_path.display()))?;
    if recorded != actual {
        return Err(format!(
            "recall set sha mismatch: file={actual} recorded={recorded}"
        ));
    }
    let text = String::from_utf8(bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut texts = Vec::new();
    let mut queries = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        if index == 0 && line == "text\tquery" {
            continue;
        }
        let (text, query) = line
            .split_once('\t')
            .ok_or_else(|| format!("{} line {}: missing tab", path.display(), index + 1))?;
        if text.trim().is_empty() || query.trim().is_empty() {
            return Err(format!("{} line {}: empty field", path.display(), index + 1));
        }
        texts.push(text.to_string());
        queries.push(query.to_string());
    }
    if texts.len() != queries.len() || texts.is_empty() {
        return Err(format!(
            "{}: expected paired rows, got {} texts and {} queries",
            path.display(),
            texts.len(),
            queries.len()
        ));
    }
    for (i, (text, query)) in texts.iter().zip(queries.iter()).enumerate() {
        let ft: HashSet<String> = index::tokenize(text).into_iter().collect();
        let qt: HashSet<String> = index::tokenize(query).into_iter().collect();
        if !ft.is_disjoint(&qt) {
            return Err(format!(
                "pair {i} shares keywords: {text} vs {query}"
            ));
        }
    }
    Ok((texts, queries))
}

fn recall_scores() -> std::result::Result<RecallReport, String> {
    let (texts, queries) = recall_set(&recall_path())?;
    let mut index = TextIndex::default();
    for (i, text) in texts.iter().enumerate() {
        index.add_doc(i as u64 + 1, text);
    }
    let mut bm25_found = 0usize;
    for (i, query) in queries.iter().enumerate() {
        let top = index.search(query, |_| Some(1), 5);
        if top.contains(&(i as u64 + 1)) {
            bm25_found += 1;
        }
    }
    let bm25 = bm25_found as f64 / queries.len() as f64;
    let hashing_emb = HashingEmbedder::new(OrtEmbedder::DIM);
    let hashing = recall_hybrid("hashing", &texts, &queries, &hashing_emb);
    let dir = OrtEmbedder::model_dir();
    let bge = if OrtEmbedder::files_present(&dir) {
        let bge_emb = OrtEmbedder::load(&dir).unwrap();
        recall_hybrid("bge", &texts, &queries, &bge_emb)
    } else {
        f64::NAN
    };
    Ok(RecallReport { bm25, hashing, bge })
}

#[test]
#[ignore]
fn bench_recall() {
    let path = recall_path();
    if !path.is_file() {
        println!(
            "bench_recall skipped: missing fixture {}",
            path.display()
        );
        return;
    }
    let r = recall_scores().unwrap_or_else(|error| panic!("recall fixture: {error}"));
    println!("| method | recall_at_5 |");
    println!("|---|---|");
    println!("| BM25 | {:.3} |", r.bm25);
    println!("| BM25 + hashing | {:.3} |", r.hashing);
    println!("| BM25 + bge | {:.3} |", r.bge);
}
