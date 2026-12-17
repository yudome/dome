use crate::predictive::PredictiveModel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SttModelKind {
    Earlybird,
    Foreword,
}

impl SttModelKind {
    pub fn predictive_model(self) -> PredictiveModel {
        match self {
            Self::Earlybird => PredictiveModel::Earlybird,
            Self::Foreword => PredictiveModel::Foreword,
        }
    }
}
