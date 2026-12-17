use std::collections::HashSet;
use std::fs;
use std::path::Path;

use ort::session::builder::GraphOptimizationLevel;
use ort::session::{Session, SessionInputValue, SessionOutputs};
use ort::value::{Tensor, TensorRef};

use crate::error::EarsError;
use crate::models::ModelPaths;
use crate::wake::environment;

const CHUNK: usize = 1280;
const HIDDEN: usize = 320;
const C1: usize = 640;
const HEADS: usize = 8;
const HEAD_DIM: usize = 40;
const LAYERS: usize = 6;
const VOCAB: usize = 19007;
const BOS: i64 = 1;
const EOS: i64 = 2;
const MIN_S: f32 = 0.24;
const TOK_PER_S: f32 = 6.5;

type NamedInputs<'a> = Vec<(String, SessionInputValue<'a>)>;
type CrossKv = Vec<(Vec<f32>, Vec<f32>)>;
type DecoderOutputs = (Vec<f32>, Vec<Vec<f32>>, Vec<Vec<f32>>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PredictiveModel {
    Earlybird,
    #[default]
    Foreword,
}

impl PredictiveModel {
    pub fn dir(self, paths: &ModelPaths) -> &Path {
        match self {
            Self::Earlybird => &paths.earlybird,
            Self::Foreword => &paths.foreword,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WordPrediction {
    pub word: String,
    pub confidence: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PredictiveUpdate {
    pub time_s: f32,
    pub text: String,
    pub words: Vec<WordPrediction>,
    pub guess: Vec<WordPrediction>,
}

impl PredictiveUpdate {
    pub fn partial_event(&self, t0_ns: u64) -> crate::Event {
        crate::Event::Partial {
            text: self.text.clone(),
            t_ns: t0_ns + (f64::from(self.time_s) * 1e9) as u64,
            predicted: true,
            confidence: self.words.last().map_or(0.0, |w| w.confidence),
        }
    }
}

struct Tokenizer {
    id_to_token: Vec<String>,
    special: HashSet<i64>,
    starts: Vec<Option<bool>>,
}

impl Tokenizer {
    fn load(path: &Path) -> Result<Self, EarsError> {
        let text = fs::read_to_string(path)?;
        let json: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| EarsError::Model(format!("tokenizer: {e}")))?;
        let vocab = json
            .get("model")
            .and_then(|m| m.get("vocab"))
            .and_then(|v| v.as_object())
            .ok_or_else(|| EarsError::Model("tokenizer vocab missing".into()))?;
        let max_id = vocab
            .values()
            .filter_map(|v| v.as_u64())
            .max()
            .unwrap_or(0) as usize;
        let mut id_to_token = vec![String::new(); max_id + 1];
        for (token, id) in vocab {
            if let Some(id) = id.as_u64() {
                id_to_token[id as usize] = token.clone();
            }
        }
        let mut special = HashSet::new();
        special.insert(0);
        special.insert(1);
        special.insert(2);
        if let Some(added) = json.get("added_tokens").and_then(|a| a.as_array()) {
            for item in added {
                if item.get("special").and_then(|s| s.as_bool()) == Some(true)
                    && let Some(id) = item.get("id").and_then(|i| i.as_i64())
                {
                    special.insert(id);
                }
            }
        }
        let starts = vec![None; id_to_token.len()];
        Ok(Self {
            id_to_token,
            special,
            starts,
        })
    }

    fn is_start(&mut self, id: i64) -> bool {
        let index = id as usize;
        if index >= self.starts.len() {
            return false;
        }
        if let Some(value) = self.starts[index] {
            return value;
        }
        let value = self
            .id_to_token
            .get(index)
            .is_some_and(|token| token.starts_with('\u{2581}'));
        self.starts[index] = Some(value);
        value
    }

    fn decode(&self, tokens: &[i64]) -> String {
        let mut bytes = Vec::new();
        for &id in tokens {
            if self.special.contains(&id) {
                continue;
            }
            let Some(token) = self.id_to_token.get(id as usize) else {
                continue;
            };
            if let Some(hex) = token
                .strip_prefix("<0x")
                .and_then(|t| t.strip_suffix('>'))
                && let Ok(byte) = u8::from_str_radix(hex, 16)
            {
                bytes.push(byte);
                continue;
            }
            for ch in token.chars() {
                if ch == '\u{2581}' {
                    bytes.push(b' ');
                } else {
                    let mut buf = [0u8; 4];
                    bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
            }
        }
        String::from_utf8_lossy(&bytes).trim().to_string()
    }

    fn words(&mut self, tokens: &[i64], probs: &[f32]) -> Vec<WordPrediction> {
        let mut out = Vec::new();
        let mut start = 0usize;
        let len = tokens.len();
        for i in 1..=len {
            if i == len || self.is_start(tokens[i]) {
                let word = self.decode(&tokens[start..i]);
                if !word.is_empty() {
                    let mut confidence = 1.0f64;
                    for prob in &probs[start..i] {
                        confidence *= f64::from(*prob);
                    }
                    out.push(WordPrediction {
                        word,
                        confidence: confidence as f32,
                    });
                }
                start = i;
            }
        }
        out
    }
}

pub struct PredictiveStt {
    enc: Session,
    cross: Session,
    dec: Session,
    tokenizer: Tokenizer,
    n_samples: usize,
    buf: Vec<f32>,
    c0: Vec<f32>,
    c1: Vec<f32>,
    fins: Vec<Vec<f32>>,
    fin_lens: Vec<usize>,
    cross_kv: Vec<Option<(Vec<f32>, Vec<f32>)>>,
    cross_len: usize,
    hyp: Vec<i64>,
    probs: Vec<f32>,
}

impl PredictiveStt {
    pub fn new(model_dir: &Path) -> Result<Self, EarsError> {
        for name in [
            "encoder_step.onnx",
            "cross_kv.onnx",
            "decoder_step.onnx",
            "tokenizer.json",
        ] {
            if !model_dir.join(name).is_file() {
                return Err(EarsError::Model(format!(
                    "missing {name} in {}",
                    model_dir.display()
                )));
            }
        }
        let env = environment()?;
        let open = |name: &str| -> Result<Session, EarsError> {
            Session::builder(&env)
                .map_err(|e| EarsError::Model(format!("predictive builder: {e}")))?
                .with_optimization_level(GraphOptimizationLevel::Level3)
                .map_err(|e| EarsError::Model(format!("predictive opt: {e}")))?
                .with_intra_threads(1)
                .map_err(|e| EarsError::Model(format!("predictive threads: {e}")))?
                .commit_from_file(model_dir.join(name))
                .map_err(|e| EarsError::Model(format!("predictive {name}: {e}")))
        };
        let enc = open("encoder_step.onnx")?;
        let cross = open("cross_kv.onnx")?;
        let dec = open("decoder_step.onnx")?;
        let tokenizer = Tokenizer::load(&model_dir.join("tokenizer.json"))?;
        Ok(Self {
            enc,
            cross,
            dec,
            tokenizer,
            n_samples: 0,
            buf: Vec::new(),
            c0: vec![0.0; HIDDEN * 4],
            c1: vec![0.0; C1 * 4],
            fins: vec![Vec::new(); 7],
            fin_lens: vec![0; 7],
            cross_kv: (0..LAYERS).map(|_| None).collect(),
            cross_len: 0,
            hyp: Vec::new(),
            probs: Vec::new(),
        })
    }

    pub fn reset(&mut self) {
        self.n_samples = 0;
        self.buf.clear();
        self.c0.fill(0.0);
        self.c1.fill(0.0);
        for fin in &mut self.fins {
            fin.clear();
        }
        self.fin_lens.fill(0);
        self.cross_kv.fill(None);
        self.cross_len = 0;
        self.hyp.clear();
        self.probs.clear();
    }

    pub fn feed(&mut self, samples_16k: &[f32]) -> Result<Vec<PredictiveUpdate>, EarsError> {
        self.buf.extend_from_slice(samples_16k);
        let mut updates = Vec::new();
        let mut offset = 0usize;
        while self.buf.len() - offset >= CHUNK {
            let chunk: Vec<f32> = self.buf[offset..offset + CHUNK].to_vec();
            offset += CHUNK;
            self.step(&chunk)?;
            updates.push(self.update());
        }
        if offset > 0 {
            self.buf.drain(..offset);
        }
        Ok(updates)
    }

    pub fn finish(&mut self) -> Result<PredictiveUpdate, EarsError> {
        if !self.buf.is_empty() {
            let mut chunk = std::mem::take(&mut self.buf);
            chunk.resize(CHUNK, 0.0);
            self.step(&chunk)?;
        }
        Ok(self.update())
    }

    fn update(&mut self) -> PredictiveUpdate {
        let time_s = self.n_samples as f32 / 16_000.0;
        let hyp = self.hyp.clone();
        let probs = self.probs.clone();
        let words = self.tokenizer.words(&hyp, &probs);
        let text = self.tokenizer.decode(&hyp);
        PredictiveUpdate {
            time_s,
            text,
            words,
            guess: Vec::new(),
        }
    }

    fn step(&mut self, chunk: &[f32]) -> Result<(), EarsError> {
        self.n_samples += CHUNK;
        let (new_final_len, new_final, prov_len, prov) = self.encoder_step(chunk)?;
        let fin_prev = self.fin_lens[6] - new_final_len;
        if new_final_len > 0 {
            let text = self.cross_kv_run(&new_final, fin_prev, new_final_len)?;
            self.append_cross(&text, new_final_len)?;
        }
        let t = self.n_samples as f32 / 16_000.0;
        if t < MIN_S || self.fin_lens[6] + prov_len == 0 {
            return Ok(());
        }
        let prov_kv = if prov_len > 0 {
            Some(self.cross_kv_run(&prov, self.fin_lens[6], prov_len)?)
        } else {
            None
        };
        let cross_len = self.cross_len + prov_len;
        let cross: Vec<(Vec<f32>, Vec<f32>)> = if let Some(prov_kv) = prov_kv {
            (0..LAYERS)
                .map(|i| {
                    let (pk, pv) = &prov_kv[i];
                    match &self.cross_kv[i] {
                        Some((ck, cv)) if self.cross_len > 0 => (
                            merge_kv(ck, self.cross_len, pk, prov_len),
                            merge_kv(cv, self.cross_len, pv, prov_len),
                        ),
                        _ => (pk.clone(), pv.clone()),
                    }
                })
                .collect()
        } else {
            self.cross_kv
                .iter()
                .map(|kv| kv.clone().unwrap_or_default())
                .collect()
        };
        let max_new = (t * TOK_PER_S) as usize + 4;
        self.decode(&cross, cross_len, max_new)?;
        Ok(())
    }

    fn encoder_step(&mut self, chunk: &[f32]) -> Result<(usize, Vec<f32>, usize, Vec<f32>), EarsError> {
        let outputs = {
            let mut inputs: Vec<(String, SessionInputValue)> = Vec::with_capacity(10);
            inputs.push((
                "chunk".into(),
                TensorRef::from_array_view(([1usize, CHUNK], chunk))
                    .map_err(ort_err)?
                    .into(),
            ));
            inputs.push((
                "c0".into(),
                TensorRef::from_array_view((vec![1usize, HIDDEN, 4], self.c0.as_slice()))
                    .map_err(ort_err)?
                    .into(),
            ));
            inputs.push((
                "c1".into(),
                TensorRef::from_array_view((vec![1usize, C1, 4], self.c1.as_slice()))
                    .map_err(ort_err)?
                    .into(),
            ));
            for i in 0..7 {
                let shape = vec![1usize, self.fin_lens[i], HIDDEN];
                inputs.push((
                    format!("fin{i}"),
                    TensorRef::from_array_view((shape, self.fins[i].as_slice()))
                        .map_err(ort_err)?
                        .into(),
                ));
            }
            self.enc.run(inputs).map_err(ort_err)?
        };
        let mut outputs = outputs;
        let (_, c0) = take_f32(&mut outputs, "c0_out")?;
        let (_, c1) = take_f32(&mut outputs, "c1_out")?;
        self.c0 = c0;
        self.c1 = c1;
        for i in 0..7 {
            let (shape, data) = take_f32(&mut outputs, &format!("fin{i}_out"))?;
            self.fin_lens[i] = shape.get(1).copied().unwrap_or(0);
            self.fins[i] = data;
        }
        let (nf_shape, new_final) = take_f32(&mut outputs, "new_final")?;
        let new_len = nf_shape.get(1).copied().unwrap_or(0);
        let (p_shape, prov) = take_f32(&mut outputs, "prov")?;
        let prov_len = p_shape.get(1).copied().unwrap_or(0);
        Ok((new_len, new_final, prov_len, prov))
    }

    fn cross_kv_run(
        &mut self,
        frames: &[f32],
        start: usize,
        len: usize,
    ) -> Result<CrossKv, EarsError> {
        if len == 0 {
            return Ok((0..LAYERS).map(|_| (Vec::new(), Vec::new())).collect());
        }
        let positions: Vec<i64> = (start..start + len).map(|p| p as i64).collect();
        let outputs = {
            let inputs: NamedInputs = vec![
                (
                    "frames".into(),
                    TensorRef::from_array_view((vec![1usize, len, HIDDEN], frames))
                        .map_err(ort_err)?
                        .into(),
                ),
                (
                    "positions".into(),
                    TensorRef::from_array_view((vec![len], positions.as_slice()))
                        .map_err(ort_err)?
                        .into(),
                ),
            ];
            self.cross.run(inputs).map_err(ort_err)?
        };
        let mut outputs = outputs;
        let mut out = Vec::with_capacity(LAYERS);
        for i in 0..LAYERS {
            let (_, k) = take_f32(&mut outputs, &format!("k{i}"))?;
            let (_, v) = take_f32(&mut outputs, &format!("v{i}"))?;
            out.push((k, v));
        }
        Ok(out)
    }

    fn append_cross(&mut self, kv: &[(Vec<f32>, Vec<f32>)], len: usize) -> Result<(), EarsError> {
        for i in 0..LAYERS {
            let (new_k, new_v) = &kv[i];
            match &mut self.cross_kv[i] {
                Some((k, v)) if self.cross_len > 0 => {
                    *k = merge_kv(k, self.cross_len, new_k, len);
                    *v = merge_kv(v, self.cross_len, new_v, len);
                }
                slot => {
                    *slot = Some((new_k.clone(), new_v.clone()));
                }
            }
        }
        self.cross_len += len;
        Ok(())
    }

    fn decode(
        &mut self,
        cross: &[(Vec<f32>, Vec<f32>)],
        cross_len: usize,
        max_new: usize,
    ) -> Result<(), EarsError> {
        if max_new == 0 {
            return Ok(());
        }
        let prev = self.hyp.clone();
        let ids: Vec<i64> = std::iter::once(BOS).chain(prev.iter().copied()).collect();
        let (logits, self_k, self_v) = self.decoder_run(&ids, 0, &[], &[], cross, cross_len)?;
        let rows = ids.len();
        if logits.len() != rows * VOCAB {
            return Err(EarsError::Model("unexpected decoder logits".into()));
        }
        let mut keep = 0usize;
        let mut probs = Vec::with_capacity(max_new);
        while keep < prev.len() && keep < max_new {
            let row = &logits[keep * VOCAB..(keep + 1) * VOCAB];
            let best = argmax(row);
            if best != prev[keep] {
                break;
            }
            probs.push(prob_of(row, best));
            keep += 1;
        }
        let mut toks = prev[..keep].to_vec();
        let mut cache_k: Vec<Vec<f32>> = self_k
            .into_iter()
            .map(|k| trim_seq(&k, rows, keep + 1))
            .collect();
        let mut cache_v: Vec<Vec<f32>> = self_v
            .into_iter()
            .map(|v| trim_seq(&v, rows, keep + 1))
            .collect();
        let mut next_t = argmax(&logits[keep * VOCAB..(keep + 1) * VOCAB]);
        let mut next_prob = prob_of(&logits[keep * VOCAB..(keep + 1) * VOCAB], next_t);
        while toks.len() < max_new {
            if next_t == EOS {
                break;
            }
            toks.push(next_t);
            probs.push(next_prob);
            if toks.len() >= max_new {
                break;
            }
            let pos0 = toks.len();
            let (logits, k_out, v_out) =
                self.decoder_run(&[next_t], pos0, &cache_k, &cache_v, cross, cross_len)?;
            cache_k = k_out;
            cache_v = v_out;
            let last = logits.len().saturating_sub(VOCAB);
            next_t = argmax(&logits[last..]);
            next_prob = prob_of(&logits[last..], next_t);
        }
        self.hyp = toks;
        self.probs = probs;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn decoder_run(
        &mut self,
        ids: &[i64],
        pos0: usize,
        self_k: &[Vec<f32>],
        self_v: &[Vec<f32>],
        cross: &[(Vec<f32>, Vec<f32>)],
        cross_len: usize,
    ) -> Result<DecoderOutputs, EarsError> {
        let len = ids.len();
        let positions: Vec<i64> = (pos0..pos0 + len).map(|p| p as i64).collect();
        let outputs = {
            let mut inputs: NamedInputs = vec![
                (
                    "ids".into(),
                    Tensor::from_array((vec![1usize, len], ids.to_vec()))
                        .map_err(ort_err)?
                        .into(),
                ),
                (
                    "positions".into(),
                    TensorRef::from_array_view((vec![len], positions.as_slice()))
                        .map_err(ort_err)?
                        .into(),
                ),
            ];
            let empty: Vec<f32> = Vec::new();
            for i in 0..LAYERS {
                let (k, klen) = match self_k.get(i) {
                    Some(data) if !data.is_empty() => (data.as_slice(), data.len() / (HEADS * HEAD_DIM)),
                    _ => (empty.as_slice(), 0usize),
                };
                inputs.push((
                    format!("self_k{i}"),
                    TensorRef::from_array_view((vec![1usize, HEADS, klen, HEAD_DIM], k))
                        .map_err(ort_err)?
                        .into(),
                ));
            }
            for i in 0..LAYERS {
                let (v, vlen) = match self_v.get(i) {
                    Some(data) if !data.is_empty() => (data.as_slice(), data.len() / (HEADS * HEAD_DIM)),
                    _ => (empty.as_slice(), 0usize),
                };
                inputs.push((
                    format!("self_v{i}"),
                    TensorRef::from_array_view((vec![1usize, HEADS, vlen, HEAD_DIM], v))
                        .map_err(ort_err)?
                        .into(),
                ));
            }
            for i in 0..LAYERS {
                let (ck, cv) = cross.get(i).ok_or_else(|| EarsError::Model("cross missing".into()))?;
                inputs.push((
                    format!("cross_k{i}"),
                    TensorRef::from_array_view((vec![1usize, HEADS, cross_len, HEAD_DIM], ck.as_slice()))
                        .map_err(ort_err)?
                        .into(),
                ));
                inputs.push((
                    format!("cross_v{i}"),
                    TensorRef::from_array_view((vec![1usize, HEADS, cross_len, HEAD_DIM], cv.as_slice()))
                        .map_err(ort_err)?
                        .into(),
                ));
            }
            self.dec.run(inputs).map_err(ort_err)?
        };
        let mut outputs = outputs;
        let (_, logits) = take_f32(&mut outputs, "logits")?;
        let mut ks = Vec::with_capacity(LAYERS);
        let mut vs = Vec::with_capacity(LAYERS);
        for i in 0..LAYERS {
            let (_, k) = take_f32(&mut outputs, &format!("self_k{i}_out"))?;
            let (_, v) = take_f32(&mut outputs, &format!("self_v{i}_out"))?;
            ks.push(k);
            vs.push(v);
        }
        Ok((logits, ks, vs))
    }
}

fn ort_err(error: impl std::fmt::Display) -> EarsError {
    EarsError::Model(format!("predictive ort: {error}"))
}

fn take_f32(
    outputs: &mut SessionOutputs<'_>,
    name: &str,
) -> Result<(Vec<usize>, Vec<f32>), EarsError> {
    let value = outputs
        .remove(name)
        .ok_or_else(|| EarsError::Model(format!("missing output {name}")))?;
    let (shape, data) = value.try_extract_tensor::<f32>().map_err(ort_err)?;
    let dims: Vec<usize> = shape.iter().map(|&d| d.max(0) as usize).collect();
    Ok((dims, data.to_vec()))
}

fn merge_kv(old: &[f32], old_len: usize, new: &[f32], new_len: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; HEADS * (old_len + new_len) * HEAD_DIM];
    let row = HEAD_DIM;
    for head in 0..HEADS {
        let old_start = head * old_len * row;
        let new_start = head * new_len * row;
        let out_start = head * (old_len + new_len) * row;
        if old_len > 0 {
            out[out_start..out_start + old_len * row]
                .copy_from_slice(&old[old_start..old_start + old_len * row]);
        }
        if new_len > 0 {
            out[out_start + old_len * row..out_start + (old_len + new_len) * row]
                .copy_from_slice(&new[new_start..new_start + new_len * row]);
        }
    }
    out
}

fn trim_seq(data: &[f32], seq_len: usize, keep: usize) -> Vec<f32> {
    let keep = keep.min(seq_len);
    let mut out = vec![0.0f32; HEADS * keep * HEAD_DIM];
    let row = HEAD_DIM;
    for head in 0..HEADS {
        let src = head * seq_len * row;
        let dst = head * keep * row;
        out[dst..dst + keep * row].copy_from_slice(&data[src..src + keep * row]);
    }
    out
}

fn argmax(row: &[f32]) -> i64 {
    let mut best = 0usize;
    let mut best_val = f32::NEG_INFINITY;
    for (i, &value) in row.iter().enumerate() {
        if value > best_val {
            best_val = value;
            best = i;
        }
    }
    best as i64
}

fn prob_of(row: &[f32], token: i64) -> f32 {
    let mut max_val = f32::NEG_INFINITY;
    for &value in row {
        if value > max_val {
            max_val = value;
        }
    }
    let mut sum = 0.0f64;
    for &value in row {
        sum += f64::from((value - max_val).exp());
    }
    let logit = row.get(token as usize).copied().unwrap_or(f32::NEG_INFINITY);
    f64::from(logit - max_val - sum.ln() as f32).exp() as f32
}

pub fn transcribe_predictive_with(
    paths: &ModelPaths,
    samples_16k: &[f32],
    model: PredictiveModel,
) -> Result<(String, Vec<WordPrediction>), EarsError> {
    let dir = model.dir(paths);
    let mut stt = PredictiveStt::new(dir)?;
    let chunks = stt.feed(samples_16k)?;
    let last = chunks.last().cloned();
    let fin = stt.finish()?;
    let words = if !fin.words.is_empty() {
        fin.words
    } else {
        last.as_ref().map(|u| u.words.clone()).unwrap_or_default()
    };
    let text = if !fin.text.is_empty() {
        fin.text
    } else {
        last.map(|u| u.text).unwrap_or_default()
    };
    Ok((text, words))
}

pub fn transcribe_predictive(
    samples_16k: &[f32],
    model: PredictiveModel,
) -> Result<(String, Vec<WordPrediction>), EarsError> {
    transcribe_predictive_with(&ModelPaths::default(), samples_16k, model)
}
