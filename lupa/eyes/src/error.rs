use std::fmt;

#[derive(Debug)]
pub enum EyesError {
    Io(std::io::Error),
    Ort(String),
    Model(String),
    Image(String),
    A11y(String),
}

impl fmt::Display for EyesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io: {e}"),
            Self::Ort(e) => write!(f, "ort: {e}"),
            Self::Model(e) => write!(f, "model: {e}"),
            Self::Image(e) => write!(f, "image: {e}"),
            Self::A11y(e) => write!(f, "a11y: {e}"),
        }
    }
}

impl std::error::Error for EyesError {}

impl From<std::io::Error> for EyesError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<ort::Error> for EyesError {
    fn from(e: ort::Error) -> Self {
        Self::Ort(e.to_string())
    }
}

impl From<ort::Error<ort::session::builder::SessionBuilder>> for EyesError {
    fn from(e: ort::Error<ort::session::builder::SessionBuilder>) -> Self {
        Self::Ort(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, EyesError>;
