pub use lupa_ortenv::Ep;
use ort::session::Session;
use ort::session::builder::SessionBuilder;

use crate::error::EarsError;

pub fn from_env() -> Ep {
    Ep::from_env_var("LUPA_EARS_EP")
}

pub(crate) fn load_session(
    requested: Ep,
    options: lupa_ortenv::LoadOptions<'_>,
    commit: impl FnMut(SessionBuilder) -> Result<Session, String>,
) -> Result<(Session, Ep), EarsError> {
    lupa_ortenv::load_session(requested, options, commit).map_err(EarsError::Model)
}
