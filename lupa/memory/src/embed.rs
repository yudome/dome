use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use lupa_ortenv::Ep;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;
use unicode_categories::UnicodeCategories;
use unicode_normalization::UnicodeNormalization;

use crate::{Embedder, Error, Result};

pub struct HashingEmbedder {
    dim: usize,
}

impl HashingEmbedder {
    pub fn new(dim: usize) -> Self {
        Self { dim }
    }

    fn hash_text(&self, text: &str) -> Vec<f32> {
        let mut out = vec![0.0_f32; self.dim];
        for tok in crate::index::tokenize(text) {
            let mut h: u64 = 1469598103934665603;
            for b in tok.bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(1099511628211);
            }
            let idx = (h as usize) % self.dim;
            let sign = if (h >> 63) == 0 { 1.0 } else { -1.0 };
            out[idx] += sign;
        }
        crate::index::normalize_in_place(&mut out);
        out
    }
}

impl Embedder for HashingEmbedder {
    fn embed_query(&self, text: &str) -> Vec<f32> {
        self.hash_text(text)
    }

    fn embed_doc(&self, text: &str) -> Vec<f32> {
        self.hash_text(text)
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn id(&self) -> &str {
        "hashing-v1"
    }
}

pub const BGE_MODEL_ID: &str = "bge-small-en-v1.5";
pub const BGE_INSTRUCTION: &str =
    "Represent this sentence for searching relevant passages: ";

struct Tokenizer {
    vocab: HashMap<String, i64>,
    unk: i64,
    cls: i64,
    sep: i64,
    max_tokens: usize,
}

fn is_chinese(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0x20000..=0x2A6DF
            | 0x2A700..=0x2B73F
            | 0x2B740..=0x2B81F
            | 0x2B920..=0x2CEAF
            | 0xF900..=0xFAFF
            | 0x2F800..=0x2FA1F
    )
}

fn is_control(ch: char) -> bool {
    if matches!(ch, '\t' | '\n' | '\r') {
        return false;
    }
    ch.is_other()
}

fn is_punctuation(ch: char) -> bool {
    ch.is_ascii_punctuation() || ch.is_punctuation()
}

impl Tokenizer {
    fn from_vocab(vocab_text: &str) -> Self {
        let mut vocab = HashMap::new();
        for (i, line) in vocab_text.lines().enumerate() {
            vocab.insert(line.trim_end().to_string(), i as i64);
        }
        let unk = *vocab.get("[UNK]").unwrap_or(&100);
        let cls = *vocab.get("[CLS]").unwrap_or(&101);
        let sep = *vocab.get("[SEP]").unwrap_or(&102);
        Self {
            vocab,
            unk,
            cls,
            sep,
            max_tokens: 510,
        }
    }

    fn basic_words(&self, text: &str) -> Vec<String> {
        let mut spaced = String::with_capacity(text.len() + 8);
        for ch in text.chars() {
            if ch == '\0' || ch == '\u{FFFD}' {
                continue;
            }
            if is_control(ch) {
                continue;
            }
            if ch.is_whitespace() {
                spaced.push(' ');
                continue;
            }
            if is_chinese(ch) {
                spaced.push(' ');
                spaced.push(ch);
                spaced.push(' ');
                continue;
            }
            spaced.push(ch);
        }
        let mut words = Vec::new();
        for segment in spaced.split_whitespace() {
            let mut folded = String::new();
            for ch in segment.nfd() {
                if ch.is_mark_nonspacing() {
                    continue;
                }
                for lc in ch.to_lowercase() {
                    folded.push(lc);
                }
            }
            let mut cur = String::new();
            for ch in folded.chars() {
                if is_punctuation(ch) {
                    if !cur.is_empty() {
                        words.push(std::mem::take(&mut cur));
                    }
                    words.push(ch.to_string());
                } else {
                    cur.push(ch);
                }
            }
            if !cur.is_empty() {
                words.push(cur);
            }
        }
        words
    }

    fn wordpiece(&self, word: &str, out: &mut Vec<i64>) {
        let chars: Vec<char> = word.chars().collect();
        if chars.len() > 100 {
            out.push(self.unk);
            return;
        }
        let mut start = 0usize;
        let mut pieces = Vec::new();
        while start < chars.len() {
            let mut end = chars.len();
            let mut found = None;
            while start < end {
                let mut candidate = String::new();
                if start > 0 {
                    candidate.push_str("##");
                }
                for ch in &chars[start..end] {
                    candidate.push(*ch);
                }
                if let Some(&id) = self.vocab.get(&candidate) {
                    found = Some((end, id));
                    break;
                }
                end -= 1;
            }
            match found {
                Some((next, id)) => {
                    pieces.push(id);
                    start = next;
                }
                None => {
                    out.push(self.unk);
                    return;
                }
            }
        }
        out.extend(pieces);
    }

    fn encode(&self, text: &str) -> Vec<i64> {
        let mut ids = Vec::new();
        ids.push(self.cls);
        for word in self.basic_words(text) {
            if ids.len() > self.max_tokens {
                break;
            }
            self.wordpiece(&word, &mut ids);
        }
        if ids.len() > self.max_tokens + 1 {
            ids.truncate(self.max_tokens + 1);
        }
        ids.push(self.sep);
        ids
    }
}

pub struct OrtEmbedder {
    tokenizer: Tokenizer,
    session: Mutex<Session>,
    ep: Ep,
    dim: usize,
    has_token_type: bool,
}

impl OrtEmbedder {
    pub const DIM: usize = 384;

    pub fn model_dir() -> PathBuf {
        lupa_core::paths::models().join("embed").join(BGE_MODEL_ID)
    }

    pub fn files_present(dir: &Path) -> bool {
        dir.join("model.onnx").is_file() && dir.join("vocab.txt").is_file()
    }

    pub fn load(dir: &Path) -> Result<Self> {
        Self::load_with_ep(dir, default_ep())
    }

    pub fn load_default() -> Result<Self> {
        Self::load(&Self::model_dir())
    }

    pub fn load_with_ep(dir: &Path, ep: Ep) -> Result<Self> {
        let vocab_path = dir.join("vocab.txt");
        let model_path = dir.join("model.onnx");
        if !model_path.is_file() {
            return Err(Error::Model(format!(
                "missing model {}",
                model_path.display()
            )));
        }
        let vocab_text = fs::read_to_string(&vocab_path).map_err(|e| {
            Error::Model(format!("vocab {}: {e}", vocab_path.display()))
        })?;
        let tokenizer = Tokenizer::from_vocab(&vocab_text);
        let options = lupa_ortenv::LoadOptions {
            threads: Some(4),
            optimization: GraphOptimizationLevel::All,
            prefix: "memory-bge-small-en-v1.5",
            profiles: &[],
            tensorrt: false,
            parallel_execution: None,
            config_entries: &[],
        };
        let (session, actual_ep) =
            lupa_ortenv::load_file_session_with_overrides(ep, options, &model_path, &[])
                .map_err(Error::Model)?;
        let has_token_type = session
            .inputs()
            .iter()
            .any(|outlet| outlet.name() == "token_type_ids");
        Ok(Self {
            tokenizer,
            session: Mutex::new(session),
            ep: actual_ep,
            dim: Self::DIM,
            has_token_type,
        })
    }

    pub fn ep(&self) -> Ep {
        self.ep
    }

    fn try_embed(&self, text: &str) -> Result<Vec<f32>> {
        let ids = self.tokenizer.encode(text);
        let n = ids.len();
        let mask = vec![1_i64; n];
        let types = vec![0_i64; n];
        let ids_t = Tensor::from_array(([1usize, n], ids))
            .map_err(|e| Error::Model(format!("ids tensor: {e}")))?;
        let mask_t = Tensor::from_array(([1usize, n], mask))
            .map_err(|e| Error::Model(format!("mask tensor: {e}")))?;
        let mut session = self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let outputs = if self.has_token_type {
            let types_t = Tensor::from_array(([1usize, n], types))
                .map_err(|e| Error::Model(format!("type tensor: {e}")))?;
            session
                .run(ort::inputs![
                    "input_ids" => ids_t,
                    "attention_mask" => mask_t,
                    "token_type_ids" => types_t
                ])
                .map_err(|e| Error::Model(format!("run: {e}")))?
        } else {
            session
                .run(ort::inputs![
                    "input_ids" => ids_t,
                    "attention_mask" => mask_t
                ])
                .map_err(|e| Error::Model(format!("run: {e}")))?
        };
        let value = outputs
            .get("last_hidden_state")
            .unwrap_or_else(|| &outputs[0]);
        let (shape, data) = value
            .try_extract_tensor::<f32>()
            .map_err(|e| Error::Model(format!("output: {e}")))?;
        if data.len() < self.dim {
            return Err(Error::Model(format!(
                "output too small: shape {shape:?}"
            )));
        }
        let mut emb = data[..self.dim].to_vec();
        crate::index::normalize_in_place(&mut emb);
        Ok(emb)
    }
}

impl Embedder for OrtEmbedder {
    fn embed_query(&self, text: &str) -> Vec<f32> {
        let prefixed = format!("{BGE_INSTRUCTION}{text}");
        self.try_embed(&prefixed).unwrap_or_default()
    }

    fn embed_doc(&self, text: &str) -> Vec<f32> {
        self.try_embed(text).unwrap_or_default()
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn id(&self) -> &str {
        BGE_MODEL_ID
    }
}

pub fn default_ep() -> Ep {
    if let Ok(v) = std::env::var("LUPA_MEMORY_EP")
        && !v.is_empty()
    {
        return Ep::from_env_var("LUPA_MEMORY_EP");
    }
    Ep::Cuda
}

pub fn default_embedder() -> Box<dyn Embedder + Send + Sync> {
    let dir = OrtEmbedder::model_dir();
    if OrtEmbedder::files_present(&dir)
        && let Ok(embedder) = OrtEmbedder::load(&dir)
    {
        return Box::new(embedder);
    }
    Box::new(HashingEmbedder::new(OrtEmbedder::DIM))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wordpiece_matches_bert_uncased_rules() {
        let vocab = "[PAD]\n[UNK]\n[CLS]\n[SEP]\nhello\n,\nworld\n!\nplay\n##ing\ncafe\n";
        let tok = Tokenizer::from_vocab(vocab);
        assert_eq!(tok.encode("Hello, world!"), vec![2, 4, 5, 6, 7, 3]);
        assert_eq!(tok.encode("playing"), vec![2, 8, 9, 3]);
        assert_eq!(tok.encode("Café"), vec![2, 10, 3]);
        assert_eq!(tok.encode("zzzz"), vec![2, 1, 3]);
        let long = "word ".repeat(600);
        let ids = tok.encode(&long);
        assert_eq!(ids.len(), 512);
        assert_eq!(ids[0], 2);
        assert_eq!(ids[511], 3);
    }

    #[test]
    fn fallback_is_hashing_when_model_missing() {
        let prev = std::env::var_os("LUPA_DATA");
        let dir = std::env::temp_dir().join(format!("lupa-memory-no-model-{}", std::process::id()));
        unsafe {
            std::env::set_var("LUPA_DATA", &dir);
        }
        let emb = default_embedder();
        let result = (emb.dim(), emb.id().to_string());
        unsafe {
            match prev {
                Some(v) => std::env::set_var("LUPA_DATA", v),
                None => std::env::remove_var("LUPA_DATA"),
            }
        }
        assert_eq!(result, (OrtEmbedder::DIM, "hashing-v1".to_string()));
    }

    fn dump_dir() -> PathBuf {
        lupa_core::paths::eval().join("memory")
    }

    fn decode_hex(hex: &str) -> String {
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        String::from_utf8(bytes).unwrap()
    }

    fn parse_i64_csv(s: &str) -> Vec<i64> {
        s.split(',')
            .filter(|x| !x.is_empty())
            .map(|x| x.parse().unwrap())
            .collect()
    }

    fn parse_f32_csv(s: &str) -> Vec<f32> {
        s.split(',')
            .filter(|x| !x.is_empty())
            .map(|x| x.parse().unwrap())
            .collect()
    }

    #[test]
    fn reference_parity() {
        let dir = dump_dir();
        let tok_path = dir.join("tokenizer_ref.tsv");
        let emb_path = dir.join("embed_ref.tsv");
        let model_dir = OrtEmbedder::model_dir();
        if !tok_path.is_file() || !emb_path.is_file() || !OrtEmbedder::files_present(&model_dir) {
            return;
        }
        let vocab = fs::read_to_string(model_dir.join("vocab.txt")).unwrap();
        let tok = Tokenizer::from_vocab(&vocab);
        let tok_text = fs::read_to_string(&tok_path).unwrap();
        let mut total = 0usize;
        let mut mismatches = 0usize;
        let mut first: Option<String> = None;
        for line in tok_text.lines().skip(1) {
            let mut cols = line.split('\t');
            let hex = cols.next().unwrap();
            let ref_ids = parse_i64_csv(cols.next().unwrap());
            let ref_mask = parse_i64_csv(cols.next().unwrap());
            let sentence = decode_hex(hex);
            let ids = tok.encode(&sentence);
            total += 1;
            let mask_ok = ref_mask.len() == ref_ids.len() && ref_mask.iter().all(|m| *m == 1);
            if ids != ref_ids || !mask_ok {
                mismatches += 1;
                if first.is_none() {
                    let show: String = sentence.chars().take(80).collect();
                    first = Some(format!(
                        "sentence={show:?} ours={:?} ref={:?} mask_ok={mask_ok}",
                        &ids[..ids.len().min(12)],
                        &ref_ids[..ref_ids.len().min(12)]
                    ));
                }
            }
        }
        println!("tokenizer mismatches: {mismatches}/{total}");
        assert_eq!(
            mismatches, 0,
            "tokenizer mismatches {mismatches}/{total}: {}",
            first.unwrap_or_default()
        );

        let emb_text = fs::read_to_string(&emb_path).unwrap();
        let rows: Vec<(String, Vec<f32>)> = emb_text
            .lines()
            .skip(1)
            .map(|line| {
                let (hex, vals) = line.split_once('\t').unwrap();
                (decode_hex(hex), parse_f32_csv(vals))
            })
            .collect();
        for ep in [Ep::Cuda, Ep::Cpu] {
            let embedder = OrtEmbedder::load_with_ep(&model_dir, ep).unwrap();
            let mut min_cos = f32::INFINITY;
            let mut below = 0usize;
            for (sentence, want) in &rows {
                let got = embedder.embed_doc(sentence);
                assert_eq!(got.len(), OrtEmbedder::DIM);
                let cos = crate::index::dot(&got, want);
                min_cos = min_cos.min(cos);
                if cos < 0.9999 || cos.is_nan() {
                    below += 1;
                }
            }
            println!(
                "embedder parity ep={ep} actual={} below_0.9999={below}/{} min_cos={min_cos:.8}",
                embedder.ep(),
                rows.len()
            );
            assert_eq!(below, 0, "embeddings below 0.9999 for {ep}: {below}");
        }
    }

    #[test]
    fn ort_embedder_separates_synonyms() {
        let dir = OrtEmbedder::model_dir();
        if !OrtEmbedder::files_present(&dir) {
            return;
        }
        let emb = OrtEmbedder::load(&dir).unwrap();
        let q = emb.embed_query("physician");
        let near = emb.embed_doc("The doctor reviewed the chart");
        let far = emb.embed_doc("The locomotive crossed the bridge");
        let dot_near = crate::index::dot(&q, &near);
        let dot_far = crate::index::dot(&q, &far);
        assert_eq!(q.len(), OrtEmbedder::DIM);
        assert!(dot_near > dot_far + 0.1, "{dot_near} vs {dot_far}");
        assert!((crate::index::dot(&near, &near) - 1.0).abs() < 1e-3);
    }
}
