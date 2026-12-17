use std::collections::HashMap;
use std::fs;
use std::time::Instant;

use super::*;

fn xorshift(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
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
    let mut builder = redb::Builder::new();
    builder.set_cache_size(CACHE_BYTES);
    let db = builder.create(path).unwrap();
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
        persist(&db, &recs, &[], &[], None).unwrap();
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
        "| n | mode | open_rebuild_ms | p50_ms | p95_ms | file_mb | rss_mb | hwm_mb | seed_s |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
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
        let file_bytes = fs::metadata(&path).unwrap().len();
        for mode in [VecMode::Float, VecMode::Bit] {
            let t = Instant::now();
            let mem = open_inner(&path, dim, Some(mode)).unwrap();
            let open_ms = t.elapsed().as_secs_f64() * 1000.0;
            let opts = RetrieveOpts::default();
            for _ in 0..3 {
                let hits = mem.retrieve(query, &emb, 8, &opts).unwrap();
                std::hint::black_box(&hits);
            }
            mem.flush_access().unwrap();
            let mut times = Vec::with_capacity(25);
            let mut hit_count = 0;
            for _ in 0..25 {
                let t = Instant::now();
                let hits = mem.retrieve(query, &emb, 8, &opts).unwrap();
                let dt = t.elapsed().as_secs_f64() * 1000.0;
                hit_count = hits.len();
                std::hint::black_box(&hits);
                times.push(dt);
            }
            let (rss, hwm) = rss_kb();
            times.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let p50 = times[times.len() / 2];
            let p95 = times[((times.len() as f64 * 0.95).ceil() as usize - 1).min(times.len() - 1)];
            println!(
                "| {n} | {mode:?} | {open_ms:.2} | {p50:.3} | {p95:.3} | {:.1} | {:.1} | {:.1} | {seed_s:.1} |",
                mb(file_bytes),
                mb(rss * 1024),
                mb(hwm * 1024)
            );
            assert!(hit_count > 0 || n == 0);
            if std::env::var("LUPA_BENCH_DIAG").is_ok() {
                let inner = mem.lock();
                let qv = index::normalize(&emb.q);
                let t = Instant::now();
                let _ = index::top_vector_float(
                    &inner.slots.ids,
                    &inner.slots.vectors,
                    dim,
                    &qv,
                    &inner.slots.status,
                    true,
                    30,
                    0.25,
                );
                let scan_ms = t.elapsed().as_secs_f64() * 1000.0;
                let t = Instant::now();
                let _ = inner.text.search(
                    query,
                    |id| inner.slot_of.get(&id).map(|s| inner.slots.doc_len[*s]),
                    30,
                );
                let fts_ms = t.elapsed().as_secs_f64() * 1000.0;
                let ids: Vec<u64> = inner.slots.ids.iter().step_by((n / 60).max(1)).take(60).copied().collect();
                let t = Instant::now();
                let recs = load_many(inner.db.as_ref().unwrap(), &ids).unwrap();
                let load_ms = t.elapsed().as_secs_f64() * 1000.0;
                println!(
                    "diag n={n} mode={mode:?} vec_scan_ms={scan_ms:.3} fts_ms={fts_ms:.3} load{}_ms={load_ms:.3}",
                    recs.len()
                );
            }
            drop(mem);
        }
        let _ = fs::remove_dir_all(&dir);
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
