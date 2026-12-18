use std::fs;

use ort::session::builder::GraphOptimizationLevel;
use ort::session::SessionInputValue;
use ort::value::Tensor;

use crate::ep::{self, Ep};
use crate::error::EarsError;
use crate::mel::WhisperMel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EotModel {
    SmartTurn,
}

pub struct EndOfTurn {
    mel: WhisperMel,
    session: ort::session::Session,
    threshold: f32,
    ep: Ep,
}

impl EndOfTurn {
    pub fn new(model: EotModel, path: &std::path::Path) -> Result<Self, EarsError> {
        Self::new_with_ep(model, path, crate::ep::from_env())
    }

    pub fn new_with_ep(
        _model: EotModel,
        path: &std::path::Path,
        requested: Ep,
    ) -> Result<Self, EarsError> {
        let bytes = fs::read(path)?;
        let options = lupa_ortenv::LoadOptions {
            threads: Some(1),
            optimization: GraphOptimizationLevel::Level3,
            prefix: "",
            profiles: &[],
            tensorrt: false,
            parallel_execution: None,
            config_entries: &[],
        };
        let (session, actual_ep) = ep::load_session(requested, options, |mut builder| {
            builder
                .commit_from_memory(&bytes)
                .map_err(|error| format!("eot session: {error}"))
        })?;
        Ok(Self {
            mel: WhisperMel::new(),
            session,
            threshold: 0.5,
            ep: actual_ep,
        })
    }

    pub fn ep(&self) -> Ep {
        self.ep
    }

    pub fn probability(&mut self, samples_16k: &[f32]) -> Result<f32, EarsError> {
        let features = self.mel.features(samples_16k);
        let input = Tensor::from_array(([1usize, 80, 800], features))
            .map_err(|e| EarsError::Model(format!("eot input: {e}")))?;
        let outputs = self
            .session
            .run([SessionInputValue::from(input)])
            .map_err(|e| EarsError::Model(format!("eot run: {e}")))?;
        let value = outputs
            .iter()
            .next()
            .ok_or_else(|| EarsError::Model("eot output missing".into()))?
            .1
            .try_extract_tensor::<f32>()
            .map_err(|e| EarsError::Model(format!("eot output: {e}")))?
            .1
            .first()
            .copied()
            .unwrap_or(0.0);
        Ok(value)
    }

    pub fn is_complete(&mut self, samples_16k: &[f32]) -> Result<bool, EarsError> {
        Ok(self.probability(samples_16k)? >= self.threshold)
    }
}
