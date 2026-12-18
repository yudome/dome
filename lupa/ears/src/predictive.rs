use std::collections::HashSet;
use std::fs;
use std::path::Path;

use ort::memory::{AllocationDevice, AllocatorType, MemoryInfo, MemoryType};
use ort::session::builder::GraphOptimizationLevel;
use ort::session::{IoBinding, Session, SessionInputValue, SessionOutputs};
use ort::value::{DynValue, Tensor, TensorRef};

use crate::ep::{self, Ep};
use crate::error::EarsError;
use crate::models::ModelPaths;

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

const FIN_INPUTS: [&str; 7] = ["fin0", "fin1", "fin2", "fin3", "fin4", "fin5", "fin6"];
const ENCODER_OUTPUTS: [&str; 11] = [
    "c0_out", "c1_out", "fin0_out", "fin1_out", "fin2_out", "fin3_out", "fin4_out",
    "fin5_out", "fin6_out", "new_final", "prov",
];
const FIN_OUTPUTS: [&str; 7] = [
    "fin0_out", "fin1_out", "fin2_out", "fin3_out", "fin4_out", "fin5_out", "fin6_out",
];
const CROSS_K_INPUTS: [&str; 6] = [
    "cross_k0", "cross_k1", "cross_k2", "cross_k3", "cross_k4", "cross_k5",
];
const CROSS_V_INPUTS: [&str; 6] = [
    "cross_v0", "cross_v1", "cross_v2", "cross_v3", "cross_v4", "cross_v5",
];
const CROSS_OUTPUTS: [&str; 12] = [
    "k0", "k1", "k2", "k3", "k4", "k5", "v0", "v1", "v2", "v3", "v4", "v5",
];
const CROSS_K_OUTPUTS: [&str; 6] = ["k0", "k1", "k2", "k3", "k4", "k5"];
const CROSS_V_OUTPUTS: [&str; 6] = ["v0", "v1", "v2", "v3", "v4", "v5"];
const SELF_K_INPUTS: [&str; 6] = [
    "self_k0", "self_k1", "self_k2", "self_k3", "self_k4", "self_k5",
];
const SELF_V_INPUTS: [&str; 6] = [
    "self_v0", "self_v1", "self_v2", "self_v3", "self_v4", "self_v5",
];
const SELF_K_OUTPUTS: [&str; 6] = [
    "self_k0_out", "self_k1_out", "self_k2_out", "self_k3_out", "self_k4_out",
    "self_k5_out",
];
const SELF_V_OUTPUTS: [&str; 6] = [
    "self_v0_out", "self_v1_out", "self_v2_out", "self_v3_out", "self_v4_out",
    "self_v5_out",
];

type CrossKv = Vec<(Vec<f32>, Vec<f32>)>;
type DecoderOutputs = (DynValue, Vec<DynValue>, Vec<DynValue>);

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
    enc_binding: IoBinding,
    cross_binding: IoBinding,
    dec_binding: IoBinding,
    enc_mem: MemoryInfo<'static>,
    dec_mem: MemoryInfo<'static>,
    cross_host_mem: MemoryInfo<'static>,
    dec_host_mem: MemoryInfo<'static>,
    tokenizer: Tokenizer,
    n_samples: usize,
    buf: Vec<f32>,
    c0: DynValue,
    c1: DynValue,
    fins: Vec<DynValue>,
    fin_lens: Vec<usize>,
    cross_kv: Vec<(Vec<f32>, Vec<f32>)>,
    cross_scratch: Vec<(Vec<f32>, Vec<f32>)>,
    cross_len: usize,
    hyp: Vec<i64>,
    probs: Vec<f32>,
    ids_scratch: Vec<i64>,
    run_cpu: bool,
    ep: Ep,
}

impl PredictiveStt {
    pub fn new(model_dir: &Path) -> Result<Self, EarsError> {
        Self::new_with_ep(model_dir, crate::ep::from_env())
    }

    pub fn new_with_ep(model_dir: &Path, requested: Ep) -> Result<Self, EarsError> {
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
        let tokenizer = Tokenizer::load(&model_dir.join("tokenizer.json"))?;
        let load = |name: &str| -> Result<(Session, Ep), EarsError> {
            let options = lupa_ortenv::LoadOptions {
                threads: Some(1),
                optimization: GraphOptimizationLevel::Level3,
                prefix: "",
                profiles: &[],
                tensorrt: false,
                parallel_execution: None,
                config_entries: &[],
            };
            ep::load_session(requested, options, |mut builder| {
                builder
                    .commit_from_file(model_dir.join(name))
                    .map_err(|error| format!("predictive {name}: {error}"))
            })
        };
        let (enc, enc_ep) = load("encoder_step.onnx")?;
        let (cross, cross_ep) = load("cross_kv.onnx")?;
        let (dec, dec_ep) = load("decoder_step.onnx")?;
        let ep = if enc_ep == cross_ep && cross_ep == dec_ep {
            enc_ep
        } else {
            Ep::Cpu
        };
        let run_cpu = ep != Ep::Cuda;
        let enc_binding = enc.create_binding().map_err(ort_err)?;
        let cross_binding = cross.create_binding().map_err(ort_err)?;
        let dec_binding = dec.create_binding().map_err(ort_err)?;
        let enc_mem = output_memory_info(enc_ep == Ep::Cuda)?;
        let dec_mem = output_memory_info(dec_ep == Ep::Cuda)?;
        let cross_host_mem = host_output_memory_info(cross_ep == Ep::Cuda)?;
        let dec_host_mem = host_output_memory_info(dec_ep == Ep::Cuda)?;
        Ok(Self {
            enc,
            cross,
            dec,
            enc_binding,
            cross_binding,
            dec_binding,
            enc_mem,
            dec_mem,
            cross_host_mem,
            dec_host_mem,
            tokenizer,
            n_samples: 0,
            buf: Vec::new(),
            c0: zero_c0()?,
            c1: zero_c1()?,
            fins: empty_fins()?,
            fin_lens: vec![0; 7],
            cross_kv: (0..LAYERS).map(|_| (Vec::new(), Vec::new())).collect(),
            cross_scratch: (0..LAYERS).map(|_| (Vec::new(), Vec::new())).collect(),
            cross_len: 0,
            hyp: Vec::new(),
            probs: Vec::new(),
            ids_scratch: Vec::new(),
            run_cpu,
            ep,
        })
    }

    pub fn ep(&self) -> Ep {
        self.ep
    }

    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> (Vec<i64>, Vec<f32>) {
        (self.hyp.clone(), self.probs.clone())
    }

    pub fn reset(&mut self) {
        self.n_samples = 0;
        self.buf.clear();
        self.c0 = zero_c0().expect("reset c0");
        self.c1 = zero_c1().expect("reset c1");
        self.fins = empty_fins().expect("reset fins");
        self.fin_lens.fill(0);
        for kv in &mut self.cross_kv {
            kv.0.clear();
            kv.1.clear();
        }
        for kv in &mut self.cross_scratch {
            kv.0.clear();
            kv.1.clear();
        }
        self.cross_len = 0;
        self.hyp.clear();
        self.probs.clear();
        self.ids_scratch.clear();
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
        let words = self.tokenizer.words(&self.hyp, &self.probs);
        let text = self.tokenizer.decode(&self.hyp);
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
            let kv = self.cross_kv_run(&new_final, fin_prev, new_final_len)?;
            self.append_cross(kv, new_final_len)?;
        }
        let t = self.n_samples as f32 / 16_000.0;
        if t < MIN_S || self.fin_lens[6] + prov_len == 0 {
            return Ok(());
        }
        let cross_len = self.cross_len + prov_len;
        let max_new = (t * TOK_PER_S) as usize + 4;
        if prov_len > 0 {
            let prov_kv = self.cross_kv_run(&prov, self.fin_lens[6], prov_len)?;
            let mut cross = std::mem::take(&mut self.cross_scratch);
            for i in 0..LAYERS {
                let (ck, cv) = &self.cross_kv[i];
                let (pk, pv) = &prov_kv[i];
                merge_kv_into(&mut cross[i].0, ck, self.cross_len, pk, prov_len);
                merge_kv_into(&mut cross[i].1, cv, self.cross_len, pv, prov_len);
            }
            let result = self.decode(&cross, cross_len, max_new);
            self.cross_scratch = cross;
            result?;
        } else {
            let cross = std::mem::take(&mut self.cross_kv);
            let result = self.decode(&cross, cross_len, max_new);
            self.cross_kv = cross;
            result?;
        }
        Ok(())
    }

    fn encoder_step(
        &mut self,
        chunk: &[f32],
    ) -> Result<(usize, DynValue, usize, DynValue), EarsError> {
        if self.run_cpu {
            self.encoder_step_cpu(chunk)
        } else {
            self.encoder_step_bind(chunk)
        }
    }

    fn encoder_step_bind(
        &mut self,
        chunk: &[f32],
    ) -> Result<(usize, DynValue, usize, DynValue), EarsError> {
        let Self {
            enc,
            enc_binding,
            enc_mem,
            c0,
            c1,
            fins,
            fin_lens,
            ..
        } = self;
        let chunk_tensor = Tensor::from_array((vec![1usize, CHUNK], chunk.to_vec())).map_err(ort_err)?;
        enc_binding
            .bind_input("chunk", &chunk_tensor)
            .map_err(ort_err)?;
        enc_binding.bind_input("c0", &*c0).map_err(ort_err)?;
        enc_binding.bind_input("c1", &*c1).map_err(ort_err)?;
        for i in 0..7 {
            enc_binding
                .bind_input(FIN_INPUTS[i], &fins[i])
                .map_err(ort_err)?;
        }
        enc_binding.clear_outputs();
        for name in ENCODER_OUTPUTS {
            enc_binding
                .bind_output_to_device(name, enc_mem)
                .map_err(ort_err)?;
        }
        let mut outputs = {
            let session = &mut *enc;
            let binding = &*enc_binding;
            session.run_binding(binding).map_err(ort_err)?
        };
        *c0 = take_value(&mut outputs, "c0_out")?;
        *c1 = take_value(&mut outputs, "c1_out")?;
        for i in 0..7 {
            let value = take_value(&mut outputs, FIN_OUTPUTS[i])?;
            fin_lens[i] = value_dim(&value, 1);
            fins[i] = value;
        }
        let new_final = take_value(&mut outputs, "new_final")?;
        let new_len = value_dim(&new_final, 1);
        let prov = take_value(&mut outputs, "prov")?;
        let prov_len = value_dim(&prov, 1);
        Ok((new_len, new_final, prov_len, prov))
    }

    fn encoder_step_cpu(
        &mut self,
        chunk: &[f32],
    ) -> Result<(usize, DynValue, usize, DynValue), EarsError> {
        let Self {
            enc,
            c0,
            c1,
            fins,
            fin_lens,
            ..
        } = self;
        let mut outputs = {
            let chunk_tensor =
                TensorRef::from_array_view(([1usize, CHUNK], chunk)).map_err(ort_err)?;
            let mut inputs: Vec<(&'static str, SessionInputValue)> = Vec::with_capacity(10);
            inputs.push(("chunk", chunk_tensor.into()));
            inputs.push(("c0", SessionInputValue::from(&*c0)));
            inputs.push(("c1", SessionInputValue::from(&*c1)));
            for i in 0..7 {
                inputs.push((FIN_INPUTS[i], SessionInputValue::from(&fins[i])));
            }
            enc.run(inputs).map_err(ort_err)?
        };
        *c0 = take_value(&mut outputs, "c0_out")?;
        *c1 = take_value(&mut outputs, "c1_out")?;
        for i in 0..7 {
            let value = take_value(&mut outputs, FIN_OUTPUTS[i])?;
            fin_lens[i] = value_dim(&value, 1);
            fins[i] = value;
        }
        let new_final = take_value(&mut outputs, "new_final")?;
        let new_len = value_dim(&new_final, 1);
        let prov = take_value(&mut outputs, "prov")?;
        let prov_len = value_dim(&prov, 1);
        Ok((new_len, new_final, prov_len, prov))
    }

    fn cross_kv_run(
        &mut self,
        frames: &DynValue,
        start: usize,
        len: usize,
    ) -> Result<CrossKv, EarsError> {
        if self.run_cpu {
            self.cross_kv_run_cpu(frames, start, len)
        } else {
            self.cross_kv_run_bind(frames, start, len)
        }
    }

    fn cross_kv_run_bind(
        &mut self,
        frames: &DynValue,
        start: usize,
        len: usize,
    ) -> Result<CrossKv, EarsError> {
        if len == 0 {
            return Ok((0..LAYERS).map(|_| (Vec::new(), Vec::new())).collect());
        }
        let positions: Vec<i64> = (start..start + len).map(|p| p as i64).collect();
        let pos_tensor = Tensor::from_array((vec![len], positions)).map_err(ort_err)?;
        let Self {
            cross,
            cross_binding,
            cross_host_mem,
            ..
        } = self;
        cross_binding
            .bind_input("frames", frames)
            .map_err(ort_err)?;
        cross_binding
            .bind_input("positions", &pos_tensor)
            .map_err(ort_err)?;
        cross_binding.clear_outputs();
        for name in CROSS_OUTPUTS {
            cross_binding
                .bind_output_to_device(name, cross_host_mem)
                .map_err(ort_err)?;
        }
        let mut outputs = {
            let session = &mut *cross;
            let binding = &*cross_binding;
            session.run_binding(binding).map_err(ort_err)?
        };
        let mut out = Vec::with_capacity(LAYERS);
        for i in 0..LAYERS {
            let k = take_value(&mut outputs, CROSS_K_OUTPUTS[i])?;
            let v = take_value(&mut outputs, CROSS_V_OUTPUTS[i])?;
            out.push((value_to_vec(&k)?, value_to_vec(&v)?));
        }
        Ok(out)
    }

    fn cross_kv_run_cpu(
        &mut self,
        frames: &DynValue,
        start: usize,
        len: usize,
    ) -> Result<CrossKv, EarsError> {
        if len == 0 {
            return Ok((0..LAYERS).map(|_| (Vec::new(), Vec::new())).collect());
        }
        let positions: Vec<i64> = (start..start + len).map(|p| p as i64).collect();
        let pos_tensor =
            TensorRef::from_array_view((vec![len], positions.as_slice())).map_err(ort_err)?;
        let mut outputs = {
            let inputs: Vec<(&'static str, SessionInputValue)> = vec![
                ("frames", SessionInputValue::from(frames)),
                ("positions", pos_tensor.into()),
            ];
            self.cross.run(inputs).map_err(ort_err)?
        };
        let mut out = Vec::with_capacity(LAYERS);
        for i in 0..LAYERS {
            let k = take_value(&mut outputs, CROSS_K_OUTPUTS[i])?;
            let v = take_value(&mut outputs, CROSS_V_OUTPUTS[i])?;
            out.push((value_to_vec(&k)?, value_to_vec(&v)?));
        }
        Ok(out)
    }

    fn append_cross(&mut self, kv: CrossKv, len: usize) -> Result<(), EarsError> {
        if self.cross_len == 0 {
            self.cross_kv = kv;
        } else {
            let old_len = self.cross_len;
            for i in 0..LAYERS {
                let (new_k, new_v) = &kv[i];
                extend_kv(&mut self.cross_kv[i].0, old_len, new_k, len);
                extend_kv(&mut self.cross_kv[i].1, old_len, new_v, len);
            }
        }
        self.cross_len += len;
        Ok(())
    }

    fn bind_cross(
        &mut self,
        cross: &[(Vec<f32>, Vec<f32>)],
        cross_len: usize,
    ) -> Result<(), EarsError> {
        if self.run_cpu {
            return Ok(());
        }
        self.dec_binding.clear_inputs();
        for i in 0..LAYERS {
            let (ck, cv) = &cross[i];
            let k = Tensor::from_array((
                vec![1usize, HEADS, cross_len, HEAD_DIM],
                ck.clone(),
            ))
            .map_err(ort_err)?;
            self.dec_binding
                .bind_input(CROSS_K_INPUTS[i], &k)
                .map_err(ort_err)?;
            let v = Tensor::from_array((
                vec![1usize, HEADS, cross_len, HEAD_DIM],
                cv.clone(),
            ))
            .map_err(ort_err)?;
            self.dec_binding
                .bind_input(CROSS_V_INPUTS[i], &v)
                .map_err(ort_err)?;
        }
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
        let mut prev = std::mem::take(&mut self.hyp);
        let mut probs = std::mem::take(&mut self.probs);
        probs.clear();
        let mut ids = std::mem::take(&mut self.ids_scratch);
        ids.clear();
        ids.push(BOS);
        ids.extend_from_slice(&prev);
        let result = self.decode_run(&mut prev, &mut probs, &ids, cross, cross_len, max_new);
        self.hyp = prev;
        self.probs = probs;
        self.ids_scratch = ids;
        result
    }

    fn decode_run(
        &mut self,
        prev: &mut Vec<i64>,
        probs: &mut Vec<f32>,
        ids: &[i64],
        cross: &[(Vec<f32>, Vec<f32>)],
        cross_len: usize,
        max_new: usize,
    ) -> Result<(), EarsError> {
        self.bind_cross(cross, cross_len)?;
        let (logits_value, mut cache_k, mut cache_v) =
            self.decoder_run(ids, 0, None, None, cross, cross_len, false)?;
        let rows = ids.len();
        let mut keep = 0usize;
        let (mut next_t, mut next_prob) = {
            let (_, logits) = logits_value.try_extract_tensor::<f32>().map_err(ort_err)?;
            if logits.len() != rows * VOCAB {
                return Err(EarsError::Model("unexpected decoder logits".into()));
            }
            let mut next = None;
            while keep < prev.len() && keep < max_new {
                let row = &logits[keep * VOCAB..(keep + 1) * VOCAB];
                let (best, max_val) = argmax_max(row);
                if best != prev[keep] {
                    next = Some((best, max_val));
                    break;
                }
                probs.push(prob_of(row, best, max_val));
                keep += 1;
            }
            let (next_t, max_val) = match next {
                Some(found) => found,
                None => argmax_max(&logits[keep * VOCAB..(keep + 1) * VOCAB]),
            };
            let next_prob = prob_of(&logits[keep * VOCAB..(keep + 1) * VOCAB], next_t, max_val);
            (next_t, next_prob)
        };
        drop(logits_value);
        let keep_len = keep + 1;
        if keep_len != rows {
            for i in 0..LAYERS {
                cache_k[i] = trim_value(&cache_k[i], rows, keep_len)?;
                cache_v[i] = trim_value(&cache_v[i], rows, keep_len)?;
            }
        }
        prev.truncate(keep);
        while prev.len() < max_new {
            if next_t == EOS {
                break;
            }
            prev.push(next_t);
            probs.push(next_prob);
            if prev.len() >= max_new {
                break;
            }
            let pos0 = prev.len();
            let (logits_value, k_out, v_out) = self.decoder_run(
                &[next_t],
                pos0,
                Some(&cache_k),
                Some(&cache_v),
                cross,
                cross_len,
                true,
            )?;
            cache_k = k_out;
            cache_v = v_out;
            let (_, logits) = logits_value.try_extract_tensor::<f32>().map_err(ort_err)?;
            let last = logits.len().saturating_sub(VOCAB);
            let row = &logits[last..];
            let (best, max_val) = argmax_max(row);
            next_t = best;
            next_prob = prob_of(row, next_t, max_val);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn decoder_run(
        &mut self,
        ids: &[i64],
        pos0: usize,
        self_k: Option<&[DynValue]>,
        self_v: Option<&[DynValue]>,
        cross: &[(Vec<f32>, Vec<f32>)],
        cross_len: usize,
        device_kv: bool,
    ) -> Result<DecoderOutputs, EarsError> {
        if self.run_cpu {
            self.decoder_run_cpu(ids, pos0, self_k, self_v, cross, cross_len)
        } else {
            self.decoder_run_bind(ids, pos0, self_k, self_v, device_kv)
        }
    }

    fn decoder_run_bind(
        &mut self,
        ids: &[i64],
        pos0: usize,
        self_k: Option<&[DynValue]>,
        self_v: Option<&[DynValue]>,
        device_kv: bool,
    ) -> Result<DecoderOutputs, EarsError> {
        let Self {
            dec,
            dec_binding,
            dec_mem,
            dec_host_mem,
            ..
        } = self;
        let len = ids.len();
        let positions: Vec<i64> = (pos0..pos0 + len).map(|p| p as i64).collect();
        let ids_tensor = Tensor::from_array((vec![1usize, len], ids.to_vec())).map_err(ort_err)?;
        let pos_tensor = Tensor::from_array((vec![len], positions)).map_err(ort_err)?;
        dec_binding
            .bind_input("ids", &ids_tensor)
            .map_err(ort_err)?;
        dec_binding
            .bind_input("positions", &pos_tensor)
            .map_err(ort_err)?;
        let empty = if self_k.is_none() || self_v.is_none() {
            Some(
                Tensor::from_array((
                    vec![1usize, HEADS, 0usize, HEAD_DIM],
                    Vec::<f32>::new(),
                ))
                .map_err(ort_err)?
                .into_dyn(),
            )
        } else {
            None
        };
        for i in 0..LAYERS {
            let value = match self_k {
                Some(values) => &values[i],
                None => empty.as_ref().unwrap(),
            };
            dec_binding
                .bind_input(SELF_K_INPUTS[i], value)
                .map_err(ort_err)?;
        }
        for i in 0..LAYERS {
            let value = match self_v {
                Some(values) => &values[i],
                None => empty.as_ref().unwrap(),
            };
            dec_binding
                .bind_input(SELF_V_INPUTS[i], value)
                .map_err(ort_err)?;
        }
        dec_binding.clear_outputs();
        dec_binding
            .bind_output_to_device("logits", &*dec_host_mem)
            .map_err(ort_err)?;
        let kv_mem = if device_kv {
            &*dec_mem
        } else {
            &*dec_host_mem
        };
        for i in 0..LAYERS {
            dec_binding
                .bind_output_to_device(SELF_K_OUTPUTS[i], kv_mem)
                .map_err(ort_err)?;
            dec_binding
                .bind_output_to_device(SELF_V_OUTPUTS[i], kv_mem)
                .map_err(ort_err)?;
        }
        let mut outputs = {
            let session = &mut *dec;
            let binding = &*dec_binding;
            session.run_binding(binding).map_err(ort_err)?
        };
        let logits = take_value(&mut outputs, "logits")?;
        let mut ks = Vec::with_capacity(LAYERS);
        let mut vs = Vec::with_capacity(LAYERS);
        for i in 0..LAYERS {
            ks.push(take_value(&mut outputs, SELF_K_OUTPUTS[i])?);
            vs.push(take_value(&mut outputs, SELF_V_OUTPUTS[i])?);
        }
        Ok((logits, ks, vs))
    }

    fn decoder_run_cpu(
        &mut self,
        ids: &[i64],
        pos0: usize,
        self_k: Option<&[DynValue]>,
        self_v: Option<&[DynValue]>,
        cross: &[(Vec<f32>, Vec<f32>)],
        cross_len: usize,
    ) -> Result<DecoderOutputs, EarsError> {
        let len = ids.len();
        let positions: Vec<i64> = (pos0..pos0 + len).map(|p| p as i64).collect();
        let mut outputs = {
            let ids_tensor =
                TensorRef::from_array_view((vec![1usize, len], ids)).map_err(ort_err)?;
            let pos_tensor = TensorRef::from_array_view((vec![len], positions.as_slice()))
                .map_err(ort_err)?;
            let empty = if self_k.is_none() || self_v.is_none() {
                Some(
                    Tensor::from_array((
                        vec![1usize, HEADS, 0usize, HEAD_DIM],
                        Vec::<f32>::new(),
                    ))
                    .map_err(ort_err)?
                    .into_dyn(),
                )
            } else {
                None
            };
            let mut inputs: Vec<(&'static str, SessionInputValue)> = Vec::with_capacity(26);
            inputs.push(("ids", ids_tensor.into()));
            inputs.push(("positions", pos_tensor.into()));
            for i in 0..LAYERS {
                let value = match self_k {
                    Some(values) => &values[i],
                    None => empty.as_ref().unwrap(),
                };
                inputs.push((SELF_K_INPUTS[i], SessionInputValue::from(value)));
            }
            for i in 0..LAYERS {
                let value = match self_v {
                    Some(values) => &values[i],
                    None => empty.as_ref().unwrap(),
                };
                inputs.push((SELF_V_INPUTS[i], SessionInputValue::from(value)));
            }
            for i in 0..LAYERS {
                let (ck, cv) = &cross[i];
                inputs.push((
                    CROSS_K_INPUTS[i],
                    TensorRef::from_array_view((
                        vec![1usize, HEADS, cross_len, HEAD_DIM],
                        ck.as_slice(),
                    ))
                    .map_err(ort_err)?
                    .into(),
                ));
                inputs.push((
                    CROSS_V_INPUTS[i],
                    TensorRef::from_array_view((
                        vec![1usize, HEADS, cross_len, HEAD_DIM],
                        cv.as_slice(),
                    ))
                    .map_err(ort_err)?
                    .into(),
                ));
            }
            self.dec.run(inputs).map_err(ort_err)?
        };
        let logits = take_value(&mut outputs, "logits")?;
        let mut ks = Vec::with_capacity(LAYERS);
        let mut vs = Vec::with_capacity(LAYERS);
        for i in 0..LAYERS {
            ks.push(take_value(&mut outputs, SELF_K_OUTPUTS[i])?);
            vs.push(take_value(&mut outputs, SELF_V_OUTPUTS[i])?);
        }
        Ok((logits, ks, vs))
    }
}

fn ort_err(error: impl std::fmt::Display) -> EarsError {
    EarsError::Model(format!("predictive ort: {error}"))
}

fn zero_c0() -> Result<DynValue, EarsError> {
    Ok(
        Tensor::from_array((vec![1usize, HIDDEN, 4], vec![0.0f32; HIDDEN * 4]))
            .map_err(ort_err)?
            .into_dyn(),
    )
}

fn zero_c1() -> Result<DynValue, EarsError> {
    Ok(Tensor::from_array((vec![1usize, C1, 4], vec![0.0f32; C1 * 4]))
        .map_err(ort_err)?
        .into_dyn())
}

fn empty_fins() -> Result<Vec<DynValue>, EarsError> {
    let mut fins = Vec::with_capacity(7);
    for _ in 0..7 {
        fins.push(
            Tensor::from_array((vec![1usize, 0usize, HIDDEN], Vec::<f32>::new()))
                .map_err(ort_err)?
                .into_dyn(),
        );
    }
    Ok(fins)
}

fn output_memory_info(cuda: bool) -> Result<MemoryInfo<'static>, EarsError> {
    let (device, memory_type) = if cuda {
        (AllocationDevice::CUDA, MemoryType::Default)
    } else {
        (AllocationDevice::CPU, MemoryType::CPUOutput)
    };
    MemoryInfo::new(device, 0, AllocatorType::Device, memory_type).map_err(ort_err)
}

fn host_output_memory_info(cuda: bool) -> Result<MemoryInfo<'static>, EarsError> {
    let device = if cuda {
        AllocationDevice::CUDA_PINNED
    } else {
        AllocationDevice::CPU
    };
    MemoryInfo::new(device, 0, AllocatorType::Device, MemoryType::CPUOutput).map_err(ort_err)
}

fn take_value(outputs: &mut SessionOutputs<'_>, name: &str) -> Result<DynValue, EarsError> {
    outputs
        .remove(name)
        .ok_or_else(|| EarsError::Model(format!("missing output {name}")))
}

fn value_dim(value: &DynValue, index: usize) -> usize {
    value.shape().get(index).copied().unwrap_or(0).max(0) as usize
}

fn value_to_vec(value: &DynValue) -> Result<Vec<f32>, EarsError> {
    let (_, data) = value.try_extract_tensor::<f32>().map_err(ort_err)?;
    Ok(data.to_vec())
}

fn trim_value(value: &DynValue, seq_len: usize, keep: usize) -> Result<DynValue, EarsError> {
    let keep = keep.min(seq_len);
    let (_, data) = value.try_extract_tensor::<f32>().map_err(ort_err)?;
    let out = trim_seq(data, seq_len, keep);
    let tensor = Tensor::from_array((vec![1usize, HEADS, keep, HEAD_DIM], out))
        .map_err(ort_err)?;
    Ok(tensor.into_dyn())
}

fn extend_kv(dst: &mut Vec<f32>, old_len: usize, new: &[f32], new_len: usize) {
    let row = HEAD_DIM;
    dst.resize(HEADS * (old_len + new_len) * row, 0.0);
    for head in (0..HEADS).rev() {
        let old_start = head * old_len * row;
        let new_start = head * new_len * row;
        let dst_start = head * (old_len + new_len) * row;
        if old_len > 0 {
            dst.copy_within(old_start..old_start + old_len * row, dst_start);
        }
        if new_len > 0 {
            dst[dst_start + old_len * row..dst_start + (old_len + new_len) * row]
                .copy_from_slice(&new[new_start..new_start + new_len * row]);
        }
    }
}

fn merge_kv_into(
    dst: &mut Vec<f32>,
    old: &[f32],
    old_len: usize,
    new: &[f32],
    new_len: usize,
) {
    let row = HEAD_DIM;
    dst.resize(HEADS * (old_len + new_len) * row, 0.0);
    for head in 0..HEADS {
        let old_start = head * old_len * row;
        let new_start = head * new_len * row;
        let dst_start = head * (old_len + new_len) * row;
        if old_len > 0 {
            dst[dst_start..dst_start + old_len * row]
                .copy_from_slice(&old[old_start..old_start + old_len * row]);
        }
        if new_len > 0 {
            dst[dst_start + old_len * row..dst_start + (old_len + new_len) * row]
                .copy_from_slice(&new[new_start..new_start + new_len * row]);
        }
    }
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

fn argmax_max(row: &[f32]) -> (i64, f32) {
    let mut best = 0usize;
    let mut best_val = f32::NEG_INFINITY;
    for (i, &value) in row.iter().enumerate() {
        if value > best_val {
            best_val = value;
            best = i;
        }
    }
    (best as i64, best_val)
}

fn prob_of(row: &[f32], token: i64, max_val: f32) -> f32 {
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
) -> Result<(String, Vec<WordPrediction>), EarsError> {
    let mut stt = PredictiveStt::new(&paths.foreword)?;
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
) -> Result<(String, Vec<WordPrediction>), EarsError> {
    transcribe_predictive_with(&ModelPaths::default(), samples_16k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kv_append_and_merge_match_layout() {
        let old: Vec<f32> = (0..HEADS * 2 * HEAD_DIM).map(|i| i as f32).collect();
        let new: Vec<f32> = (0..HEADS * 3 * HEAD_DIM)
            .map(|i| 1000.0 + i as f32)
            .collect();
        let mut extended = old.clone();
        extend_kv(&mut extended, 2, &new, 3);
        let mut merged = Vec::new();
        merge_kv_into(&mut merged, &old, 2, &new, 3);
        assert_eq!(extended, merged);
        for head in 0..HEADS {
            let dst = head * 5 * HEAD_DIM;
            let old_src = head * 2 * HEAD_DIM;
            let new_src = head * 3 * HEAD_DIM;
            assert_eq!(
                &merged[dst..dst + 2 * HEAD_DIM],
                &old[old_src..old_src + 2 * HEAD_DIM]
            );
            assert_eq!(
                &merged[dst + 2 * HEAD_DIM..dst + 5 * HEAD_DIM],
                &new[new_src..new_src + 3 * HEAD_DIM]
            );
        }
        let trimmed = trim_seq(&merged, 5, 3);
        for head in 0..HEADS {
            let src = head * 5 * HEAD_DIM;
            let dst = head * 3 * HEAD_DIM;
            assert_eq!(
                &trimmed[dst..dst + 3 * HEAD_DIM],
                &merged[src..src + 3 * HEAD_DIM]
            );
        }
    }
}
