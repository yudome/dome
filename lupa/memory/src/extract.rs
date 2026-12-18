use crate::validate;
use crate::{Kind, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskText {
    request: String,
    outcome: String,
}

impl TaskText {
    pub fn finished(request: &str, outcome: &str) -> Result<Self> {
        validate::validate_task_text(request, outcome).map_err(crate::Error::Invalid)?;
        Ok(Self {
            request: request.trim().to_string(),
            outcome: outcome.trim().to_string(),
        })
    }

    pub fn request(&self) -> &str {
        &self.request
    }

    pub fn outcome(&self) -> &str {
        &self.outcome
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtractedKind {
    Fact,
    Preference,
    Note,
}

impl ExtractedKind {
    pub fn as_kind(self) -> Kind {
        match self {
            ExtractedKind::Fact => Kind::Fact,
            ExtractedKind::Preference => Kind::Preference,
            ExtractedKind::Note => Kind::Note,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extracted {
    pub kind: ExtractedKind,
    pub text: String,
}

impl Extracted {
    pub fn new(kind: ExtractedKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
        }
    }
}

pub trait Extractor {
    fn extract(&self, task: &TaskText) -> Result<Vec<Extracted>>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LearnReport {
    pub paused: bool,
    pub learned: Vec<u64>,
    pub duplicates: usize,
    pub rejected: usize,
}
