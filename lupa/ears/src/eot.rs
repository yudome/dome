use std::fs;

use ort::session::builder::GraphOptimizationLevel;
use ort::session::{Session, SessionInputValue};
use ort::value::Tensor;

use crate::error::EarsError;
use crate::mel::WhisperMel;
use crate::wake::environment;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EotModel {
    SmartTurn,
}

pub struct EndOfTurn {
    mel: WhisperMel,
    session: Session,
    threshold: f32,
}

impl EndOfTurn {
    pub fn new(_model: EotModel, path: &std::path::Path) -> Result<Self, EarsError> {
        let env = environment()?;
        let bytes = fs::read(path)?;
        let session = Session::builder(&env)
            .map_err(|e| EarsError::Model(format!("eot builder: {e}")))?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| EarsError::Model(format!("eot opt: {e}")))?
            .with_intra_threads(1)
            .map_err(|e| EarsError::Model(format!("eot threads: {e}")))?
            .commit_from_memory(&bytes)
            .map_err(|e| EarsError::Model(format!("eot session: {e}")))?;
        Ok(Self {
            mel: WhisperMel::new(),
            session,
            threshold: 0.5,
        })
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
