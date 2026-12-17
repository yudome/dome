use std::fmt;

#[derive(Debug)]
pub enum EarsError {
    Model(String),
    Io(std::io::Error),
    Audio(String),
    Sherpa(String),
}

impl fmt::Display for EarsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(message) => write!(f, "model: {message}"),
            Self::Io(error) => write!(f, "io: {error}"),
            Self::Audio(message) => write!(f, "audio: {message}"),
            Self::Sherpa(message) => write!(f, "sherpa: {message}"),
        }
    }
}

impl std::error::Error for EarsError {}

impl From<std::io::Error> for EarsError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
