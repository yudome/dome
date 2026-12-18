use std::path::Path;

use ort::session::builder::GraphOptimizationLevel;
use ort::value::TensorElementType;

use crate::bound::BoundSession;
use crate::error::{EyesError, Result};
pub use lupa_ortenv::Ep;

pub(crate) fn load_bound_session(
    model: &Path,
    requested: Ep,
    prefix: &str,
    dimensions: &[(&str, i64)],
    inputs: &[(&str, TensorElementType, &[usize])],
    outputs: &[(&str, TensorElementType, &[usize])],
) -> Result<(BoundSession, Ep)> {
    if !model.exists() {
        return Err(EyesError::Model(format!(
            "missing model {}",
            model.display()
        )));
    }
    let options = lupa_ortenv::LoadOptions {
        threads: Some(2),
        optimization: GraphOptimizationLevel::All,
        prefix,
        profiles: &[],
        tensorrt: true,
        parallel_execution: None,
        config_entries: &[],
    };
    let (session, ep) = lupa_ortenv::load_file_session_with_overrides(
        requested,
        options,
        model,
        dimensions,
    )
    .map_err(EyesError::Model)?;
    let bound = BoundSession::new(session, ep != Ep::Cpu, inputs, outputs)?;
    Ok((bound, ep))
}
