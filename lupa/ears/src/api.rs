use crate::error::EarsError;
use crate::models::ModelPaths;
use crate::predictive::transcribe_predictive_with;

pub fn transcribe(samples_16k: &[f32]) -> Result<String, EarsError> {
    transcribe_with(&ModelPaths::default(), samples_16k)
}

pub fn transcribe_with(
    paths: &ModelPaths,
    samples_16k: &[f32],
) -> Result<String, EarsError> {
    let (text, _) = transcribe_predictive_with(paths, samples_16k)?;
    Ok(text)
}
