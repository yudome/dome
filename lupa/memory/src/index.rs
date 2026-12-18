use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::Status;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VecMode {
    Float,
    Bit,
}

pub(crate) const COARSE_THRESHOLD: usize = 50_000;
pub(crate) const COARSE_CANDIDATES: usize = 256;

impl VecMode {
    pub(crate) fn for_count(n: usize) -> Self {
        if n >= COARSE_THRESHOLD {
            VecMode::Bit
        } else {
            VecMode::Float
        }
    }
}

fn stem(tok: String) -> String {
    if tok.len() > 3
        && tok.ends_with('s')
        && !tok.ends_with("ss")
        && !tok.ends_with("us")
        && !tok.ends_with("is")
    {
        let mut t = tok;
        t.pop();
        t
    } else {
        tok
    }
}

pub(crate) fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    if text.is_ascii() {
        for ch in text.chars() {
            if ch.is_ascii_alphanumeric() {
                cur.push(ch.to_ascii_lowercase());
            } else if !cur.is_empty() {
                out.push(stem(std::mem::take(&mut cur)));
            }
        }
    } else {
        for ch in text.nfd() {
            if is_combining_mark(ch) {
                continue;
            }
            if ch.is_alphanumeric() {
                for lc in ch.to_lowercase() {
                    cur.push(lc);
                }
            } else if !cur.is_empty() {
                out.push(stem(std::mem::take(&mut cur)));
            }
        }
    }
    if !cur.is_empty() {
        out.push(stem(cur));
    }
    out
}

#[derive(Clone, Copy)]
pub(crate) struct Posting(u64);

impl Posting {
    pub(crate) fn new(id: u64, tf: u32) -> Self {
        debug_assert!(id < (1_u64 << 56));
        debug_assert!(tf < 256);
        Self((id << 8) | (tf as u64 & 0xff))
    }

    pub(crate) fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    pub(crate) fn raw(self) -> u64 {
        self.0
    }

    pub(crate) fn id(self) -> u64 {
        self.0 >> 8
    }

    pub(crate) fn tf(self) -> u32 {
        (self.0 & 0xff) as u32
    }
}

#[derive(Default)]
pub(crate) struct TextIndex {
    pub postings: HashMap<String, Vec<Posting>>,
    pub total_len: u64,
    pub docs: u64,
}

impl TextIndex {
    pub(crate) fn add_doc(&mut self, id: u64, text: &str) -> u32 {
        let tokens = tokenize(text);
        let len = tokens.len() as u32;
        let mut counts: Vec<(&str, u32)> = Vec::with_capacity(tokens.len());
        for t in &tokens {
            if let Some(e) = counts.iter_mut().find(|(k, _)| *k == t.as_str()) {
                e.1 += 1;
            } else {
                counts.push((t.as_str(), 1));
            }
        }
        for (tok, count) in counts {
            let posting = Posting::new(id, count);
            if let Some(v) = self.postings.get_mut(tok) {
                v.push(posting);
            } else {
                self.postings.insert(tok.to_string(), vec![posting]);
            }
        }
        self.total_len += len as u64;
        self.docs += 1;
        len
    }

    pub(crate) fn remove_doc(&mut self, id: u64, text: &str, len: u32) {
        let mut tokens = tokenize(text);
        tokens.sort();
        tokens.dedup();
        for tok in &tokens {
            if let Some(v) = self.postings.get_mut(tok) {
                v.retain(|p| p.id() != id);
                if v.is_empty() {
                    self.postings.remove(tok);
                }
            }
        }
        self.total_len = self.total_len.saturating_sub(len as u64);
        self.docs = self.docs.saturating_sub(1);
    }

    pub(crate) fn search<F: Fn(u64) -> Option<u32>>(
        &self,
        query: &str,
        allow: F,
        limit: usize,
    ) -> Vec<u64> {
        if self.docs == 0 || limit == 0 {
            return Vec::new();
        }
        let mut qtokens = tokenize(query);
        qtokens.sort();
        qtokens.dedup();
        if qtokens.is_empty() {
            return Vec::new();
        }
        let n = self.docs as f64;
        let avgdl = (self.total_len as f64 / n).max(1e-9);
        let k1 = 1.2_f64;
        let b = 0.75_f64;
        let mut scores: HashMap<u64, f64> = HashMap::new();
        for q in &qtokens {
            let Some(posts) = self.postings.get(q) else {
                continue;
            };
            let df = posts.len() as f64;
            let idf = (((n - df + 0.5) / (df + 0.5)) + 1.0).ln();
            if idf <= 0.0 {
                continue;
            }
            for p in posts {
                let Some(dl) = allow(p.id()) else {
                    continue;
                };
                let tf = p.tf() as f64;
                let denom = tf + k1 * (1.0 - b + b * dl as f64 / avgdl);
                let s = idf * tf * (k1 + 1.0) / denom;
                *scores.entry(p.id()).or_insert(0.0) += s;
            }
        }
        let mut ranked: Vec<(u64, f64)> = scores.into_iter().collect();
        ranked.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(Ordering::Equal)
                .then(a.0.cmp(&b.0))
        });
        ranked.truncate(limit);
        ranked.into_iter().map(|(id, _)| id).collect()
    }
}

pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let (ca, ra) = a[..n].as_chunks::<8>();
    let (cb, rb) = b[..n].as_chunks::<8>();
    let mut acc = [0.0_f32; 8];
    for (x, y) in ca.iter().zip(cb.iter()) {
        acc[0] += x[0] * y[0];
        acc[1] += x[1] * y[1];
        acc[2] += x[2] * y[2];
        acc[3] += x[3] * y[3];
        acc[4] += x[4] * y[4];
        acc[5] += x[5] * y[5];
        acc[6] += x[6] * y[6];
        acc[7] += x[7] * y[7];
    }
    let mut s = ((acc[0] + acc[1]) + (acc[2] + acc[3])) + ((acc[4] + acc[5]) + (acc[6] + acc[7]));
    for i in 0..ra.len() {
        s += ra[i] * rb[i];
    }
    s
}

pub(crate) fn normalize(v: &[f32]) -> Vec<f32> {
    let norm = dot(v, v).sqrt();
    if norm > 0.0 && norm.is_finite() {
        v.iter().map(|x| x / norm).collect()
    } else {
        vec![0.0; v.len()]
    }
}

pub(crate) fn normalize_in_place(row: &mut [f32]) {
    let norm_sq = dot(row, row);
    let inv = if norm_sq > 0.0 && norm_sq.is_finite() {
        1.0 / norm_sq.sqrt()
    } else {
        0.0
    };
    let (c8, rem) = row.as_chunks_mut::<8>();
    for c in c8 {
        c[0] *= inv;
        c[1] *= inv;
        c[2] *= inv;
        c[3] *= inv;
        c[4] *= inv;
        c[5] *= inv;
        c[6] *= inv;
        c[7] *= inv;
    }
    for x in rem {
        *x *= inv;
    }
}

pub(crate) fn sign_bits(v: &[f32], words: usize) -> Vec<u64> {
    let mut bits = vec![0_u64; words];
    for (i, &x) in v.iter().enumerate() {
        if x > 0.0 {
            bits[i / 64] |= 1_u64 << (i % 64);
        }
    }
    bits
}

pub(crate) fn hamming(a: &[u64], b: &[u64]) -> u32 {
    let mut d = 0_u32;
    for (x, y) in a.iter().zip(b.iter()) {
        d += (x ^ y).count_ones();
    }
    d
}

#[derive(Clone, Copy, Debug)]
struct Scored {
    score: f32,
    id: u64,
}

impl PartialEq for Scored {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Scored {}

impl PartialOrd for Scored {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Scored {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .score
            .total_cmp(&self.score)
            .then(self.id.cmp(&other.id))
    }
}

fn push_top(heap: &mut BinaryHeap<Scored>, k: usize, score: f32, id: u64) {
    if k == 0 {
        return;
    }
    if heap.len() < k {
        heap.push(Scored { score, id });
    } else if let Some(top) = heap.peek()
        && (score > top.score || (score == top.score && id < top.id))
    {
        heap.pop();
        heap.push(Scored { score, id });
    }
}

fn into_ranked(heap: BinaryHeap<Scored>) -> Vec<(u64, f32)> {
    let mut out: Vec<(u64, f32)> = heap.into_iter().map(|s| (s.id, s.score)).collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn top_vector_float(
    ids: &[u64],
    vectors: &[f32],
    dim: usize,
    query: &[f32],
    statuses: &[Status],
    users: &[Option<String>],
    active_only: bool,
    top_n: usize,
    min_sim: f32,
    scope: Option<&str>,
) -> Vec<(u64, f32)> {
    let mut heap = BinaryHeap::new();
    for (i, &id) in ids.iter().enumerate() {
        if active_only && statuses[i] != Status::Active {
            continue;
        }
        if !crate::user_matches(users[i].as_deref(), scope) {
            continue;
        }
        let row = &vectors[i * dim..(i + 1) * dim];
        let sim = dot(query, row);
        if sim >= min_sim {
            push_top(&mut heap, top_n, sim, id);
        }
    }
    into_ranked(heap)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn top_vector_bit(
    ids: &[u64],
    vectors: &[f32],
    dim: usize,
    bits: &[u64],
    bit_words: usize,
    query: &[f32],
    query_bits: &[u64],
    statuses: &[Status],
    users: &[Option<String>],
    active_only: bool,
    top_n: usize,
    min_sim: f32,
    scope: Option<&str>,
) -> Vec<(u64, f32)> {
    let mut coarse: BinaryHeap<Scored> = BinaryHeap::new();
    for i in 0..ids.len() {
        if active_only && statuses[i] != Status::Active {
            continue;
        }
        if !crate::user_matches(users[i].as_deref(), scope) {
            continue;
        }
        let row = &bits[i * bit_words..(i + 1) * bit_words];
        let dist = hamming(query_bits, row);
        push_top(&mut coarse, COARSE_CANDIDATES, -(dist as f32), i as u64);
    }
    let mut heap = BinaryHeap::new();
    for c in coarse {
        let slot = c.id as usize;
        let row = &vectors[slot * dim..(slot + 1) * dim];
        let sim = dot(query, row);
        if sim >= min_sim {
            push_top(&mut heap, top_n, sim, ids[slot]);
        }
    }
    into_ranked(heap)
}
