use std::path::Path;

use ort::session::builder::GraphOptimizationLevel;
use ort::session::{Session, SessionInputValue};
use ort::value::{DynValue, Tensor, TensorElementType, TensorRef, ValueType};

use crate::ep::{self, Ep};
use crate::error::EarsError;

const CHUNK_INPUT: &str = "chunk";
const SCORE_OUTPUT: &str = "score";
const FRAME_SAMPLES: usize = 1280;
const WARMUP_FRAMES: usize = 25;

fn ort_error(error: impl std::fmt::Display) -> EarsError {
    EarsError::Model(format!("ort: {error}"))
}

struct StreamingClassifier {
    session: Session,
    chunk_index: usize,
    state_outputs: Vec<String>,
    state: Vec<DynValue>,
    warm: Vec<DynValue>,
}

impl StreamingClassifier {
    fn new(model_path: &Path, requested: Ep) -> Result<(Self, Ep), EarsError> {
        let options = lupa_ortenv::LoadOptions {
            threads: Some(1),
            optimization: GraphOptimizationLevel::Level3,
            prefix: "",
            profiles: &[],
            tensorrt: false,
            parallel_execution: Some(false),
            config_entries: &[("mlas.disable_kleidiai", "1")],
        };
        let (session, actual_ep) = ep::load_session(requested, options, |mut builder| {
            builder
                .commit_from_file(model_path)
                .map_err(|error| format!("{}: {error}", model_path.display()))
        })?;

        let not_streaming = || {
            EarsError::Model(format!(
                "not a streaming wake word model: {}",
                model_path.display()
            ))
        };
        let inputs = session.inputs();
        let chunk_index = inputs
            .iter()
            .position(|i| i.name() == CHUNK_INPUT)
            .ok_or_else(not_streaming)?;
        let mut state_outputs = Vec::with_capacity(inputs.len().saturating_sub(1));
        let mut state = Vec::with_capacity(inputs.len().saturating_sub(1));
        for input in inputs.iter().filter(|i| i.name() != CHUNK_INPUT) {
            let ValueType::Tensor { ty, shape, .. } = input.dtype() else {
                return Err(not_streaming());
            };
            let dims: Vec<i64> = shape.iter().copied().collect();
            if dims.iter().any(|&d| d < 0) {
                return Err(not_streaming());
            }
            state.push(zeros(*ty, &dims)?);
            state_outputs.push(format!("{}_out", input.name()));
        }
        let outputs = session.outputs();
        let declares = |name: &str| outputs.iter().any(|o| o.name() == name);
        if !declares(SCORE_OUTPUT) || !state_outputs.iter().all(|name| declares(name)) {
            return Err(not_streaming());
        }

        let mut classifier = Self {
            session,
            chunk_index,
            state_outputs,
            state,
            warm: Vec::new(),
        };
        let silence = [0.0f32; FRAME_SAMPLES];
        for _ in 0..WARMUP_FRAMES {
            classifier.step(&silence)?;
        }
        classifier.warm = classifier
            .state
            .iter()
            .map(clone_value)
            .collect::<Result<Vec<_>, _>>()?;
        Ok((classifier, actual_ep))
    }

    fn reset(&mut self) -> Result<(), EarsError> {
        self.state = self
            .warm
            .iter()
            .map(clone_value)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(())
    }

    fn step(&mut self, frame: &[f32]) -> Result<f32, EarsError> {
        let Self {
            session,
            chunk_index,
            state_outputs,
            state,
            ..
        } = self;
        let chunk_index = *chunk_index;
        let chunk =
            TensorRef::from_array_view(([1usize, FRAME_SAMPLES], frame)).map_err(ort_error)?;
        let mut chunk = Some(SessionInputValue::from(chunk));
        let mut state_inputs = state.iter();
        let inputs: Vec<SessionInputValue> = (0..=state.len())
            .map(|i| {
                if i == chunk_index {
                    chunk.take().expect("chunk input")
                } else {
                    SessionInputValue::from(state_inputs.next().expect("state input"))
                }
            })
            .collect();
        let mut outputs = session.run(inputs.as_slice()).map_err(ort_error)?;
        let score = outputs
            .get(SCORE_OUTPUT)
            .ok_or_else(|| EarsError::Model(format!("missing wake output {SCORE_OUTPUT}")))?
            .try_extract_tensor::<f32>()
            .map_err(ort_error)?
            .1
            .first()
            .copied()
            .unwrap_or(0.0);
        let next = state_outputs
            .iter()
            .map(|name| {
                outputs
                    .remove(name)
                    .ok_or_else(|| EarsError::Model(format!("missing wake output {name}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        drop(outputs);
        *state = next;
        Ok(score)
    }
}

fn zeros(ty: TensorElementType, dims: &[i64]) -> Result<DynValue, EarsError> {
    let elements = dims
        .iter()
        .map(|&d| usize::try_from(d).unwrap_or(0))
        .product::<usize>()
        .max(1);
    let shape = dims.to_vec();
    match ty {
        TensorElementType::Float32 => Tensor::from_array((shape, vec![0.0f32; elements]))
            .map(|t| t.into_dyn())
            .map_err(ort_error),
        TensorElementType::Int64 => Tensor::from_array((shape, vec![0i64; elements]))
            .map(|t| t.into_dyn())
            .map_err(ort_error),
        other => Err(EarsError::Model(format!(
            "unsupported wake state type: {other:?}"
        ))),
    }
}

fn clone_value(value: &DynValue) -> Result<DynValue, EarsError> {
    if let Ok((shape, data)) = value.try_extract_tensor::<f32>() {
        return Tensor::from_array((shape.to_vec(), data.to_vec()))
            .map(|t| t.into_dyn())
            .map_err(ort_error);
    }
    let (shape, data) = value.try_extract_tensor::<i64>().map_err(ort_error)?;
    Tensor::from_array((shape.to_vec(), data.to_vec()))
        .map(|t| t.into_dyn())
        .map_err(ort_error)
}

pub struct WakeWord {
    classifier: StreamingClassifier,
    threshold: f32,
    pending: [f32; FRAME_SAMPLES],
    pending_len: usize,
    ep: Ep,
}

impl WakeWord {
    pub fn new(model_path: &Path, threshold: f32) -> Result<Self, EarsError> {
        Self::new_with_ep(model_path, threshold, crate::ep::from_env())
    }

    pub fn new_with_ep(model_path: &Path, threshold: f32, ep: Ep) -> Result<Self, EarsError> {
        let (classifier, actual_ep) = StreamingClassifier::new(model_path, ep)?;
        Ok(Self {
            classifier,
            threshold,
            pending: [0.0; FRAME_SAMPLES],
            pending_len: 0,
            ep: actual_ep,
        })
    }

    pub fn ep(&self) -> Ep {
        self.ep
    }

    pub fn score(&mut self, chunk: &[f32]) -> Result<f32, EarsError> {
        let mut best = 0.0f32;
        let mut offset = 0usize;
        while offset < chunk.len() {
            let room = FRAME_SAMPLES - self.pending_len;
            let take = room.min(chunk.len() - offset);
            self.pending[self.pending_len..self.pending_len + take]
                .copy_from_slice(&chunk[offset..offset + take]);
            self.pending_len += take;
            offset += take;
            if self.pending_len == FRAME_SAMPLES {
                let frame = self.pending;
                self.pending_len = 0;
                let score = self.classifier.step(&frame)?;
                best = best.max(score);
            }
        }
        Ok(best)
    }

    pub fn accept(&mut self, chunk: &[f32]) -> Result<Option<f32>, EarsError> {
        let score = self.score(chunk)?;
        if score >= self.threshold {
            self.reset()?;
            return Ok(Some(score));
        }
        Ok(None)
    }

    pub fn reset(&mut self) -> Result<(), EarsError> {
        self.classifier.reset()?;
        self.pending_len = 0;
        Ok(())
    }
}
