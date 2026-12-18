pub mod backends;
pub mod client;
mod omni;
pub mod placement;
pub mod process;
pub mod protocol;
pub mod server;

pub use backends::{
    BackendProvider, EarsBackend, EarsEvent, EyesBackend, OmniBackend, OmniSink, RealOmni,
    RealProvider,
};
pub use client::{EngineClient, Events};
pub use placement::{
    GpuProbe, Model, NvidiaProbe, OmniVramEstimator, PlacementOverrides, Planner,
    overrides_from_env,
};
pub use process::{ProcessServer, worker_exe};
pub use protocol::{
    AudioFrame, Command, EmbedVectors, EngineEvent, EngineStatus, FeedbackEvent, Listen, OmniUsage,
    Placement, Placements, Residency, Response, VramStatus,
};
pub use server::{EngineConfig, EngineServer, ServerHandle, worker_run};

pub(crate) fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0);
    }
}

use std::fmt;

#[derive(Debug)]
pub struct Error(String);

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<rustix::io::Errno> for Error {
    fn from(error: rustix::io::Errno) -> Self {
        Self(error.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self(error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
