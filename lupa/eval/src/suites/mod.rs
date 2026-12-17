use crate::gates::AccuracyUnit;

pub mod ears_suites;
pub mod intents;
pub mod llm;
pub mod stt_eval;
pub mod tts;
pub mod vision;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suite {
    Stt,
    Wake,
    Kws,
    Vad,
    Ocr,
    Detector,
    Icon,
    Intents,
    Llm,
    Tts,
    All,
}

impl Suite {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "stt" => Self::Stt,
            "wake" => Self::Wake,
            "kws" => Self::Kws,
            "vad" => Self::Vad,
            "ocr" => Self::Ocr,
            "detector" => Self::Detector,
            "icon" => Self::Icon,
            "intents" => Self::Intents,
            "llm" => Self::Llm,
            "tts" => Self::Tts,
            "all" => Self::All,
            _ => return None,
        })
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Stt => "stt",
            Self::Wake => "wake",
            Self::Kws => "kws",
            Self::Vad => "vad",
            Self::Ocr => "ocr",
            Self::Detector => "detector",
            Self::Icon => "icon",
            Self::Intents => "intents",
            Self::Llm => "llm",
            Self::Tts => "tts",
            Self::All => "all",
        }
    }

    pub fn members(self) -> &'static [Suite] {
        const ALL: &[Suite] = &[
            Suite::Stt,
            Suite::Wake,
            Suite::Kws,
            Suite::Vad,
            Suite::Ocr,
            Suite::Detector,
            Suite::Icon,
            Suite::Intents,
            Suite::Llm,
            Suite::Tts,
        ];
        match self {
            Self::All => ALL,
            _ => std::slice::from_ref(ALL.iter().find(|suite| **suite == self).unwrap()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Sample {
    pub id: String,
    pub value: f64,
    pub dataset_size: usize,
    pub detail: Option<String>,
    pub gate_bound: Option<f64>,
    pub unit: Option<AccuracyUnit>,
}

#[derive(Clone, Debug)]
pub struct MetricSkip {
    pub metric: String,
    pub reason: String,
    pub dataset_size: usize,
}

#[derive(Clone, Debug)]
pub struct SuiteOutput {
    pub dataset_size: usize,
    pub samples: Vec<Sample>,
    pub skipped_metrics: Vec<MetricSkip>,
}

impl SuiteOutput {
    pub fn new(dataset_size: usize) -> Self {
        Self {
            dataset_size,
            samples: Vec::new(),
            skipped_metrics: Vec::new(),
        }
    }

    pub fn push(
        &mut self,
        id: impl Into<String>,
        value: f64,
        dataset_size: usize,
        detail: Option<String>,
    ) {
        self.samples.push(Sample {
            id: id.into(),
            value,
            dataset_size,
            detail,
            gate_bound: None,
            unit: None,
        });
    }

    pub fn push_bounded(
        &mut self,
        id: impl Into<String>,
        value: f64,
        dataset_size: usize,
        detail: Option<String>,
        gate_bound: f64,
    ) {
        self.samples.push(Sample {
            id: id.into(),
            value,
            dataset_size,
            detail,
            gate_bound: Some(gate_bound),
            unit: None,
        });
    }

    pub fn push_info(
        &mut self,
        id: impl Into<String>,
        value: f64,
        dataset_size: usize,
        detail: Option<String>,
        unit: AccuracyUnit,
    ) {
        self.samples.push(Sample {
            id: id.into(),
            value,
            dataset_size,
            detail,
            gate_bound: None,
            unit: Some(unit),
        });
    }

    pub fn skip_metric(
        &mut self,
        metric: impl Into<String>,
        reason: impl Into<String>,
        dataset_size: usize,
    ) {
        self.skipped_metrics.push(MetricSkip {
            metric: metric.into(),
            reason: reason.into(),
            dataset_size,
        });
    }
}

#[derive(Clone, Debug)]
pub struct Skip {
    pub reason: String,
    pub dataset_size: usize,
}

impl Skip {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            dataset_size: 0,
        }
    }
}

impl From<String> for Skip {
    fn from(reason: String) -> Self {
        Self::new(reason)
    }
}

pub fn models_enabled() -> bool {
    std::env::var("LUPA_EVAL_RUN_MODELS").is_ok_and(|value| value == "1")
}

pub fn model_skip() -> Skip {
    Skip::new("model suite disabled on low-memory host; set LUPA_EVAL_RUN_MODELS=1 to run")
}

pub type SuiteResult = Result<SuiteOutput, Skip>;

pub fn run_one(suite: Suite) -> SuiteResult {
    match suite {
        Suite::Stt => stt_eval::run(),
        Suite::Wake => ears_suites::run_wake(),
        Suite::Kws => ears_suites::run_kws(),
        Suite::Vad => ears_suites::run_vad(),
        Suite::Ocr => vision::run_ocr(),
        Suite::Detector => vision::run_detector(),
        Suite::Icon => vision::run_icon(),
        Suite::Intents => intents::run(),
        Suite::Llm => llm::run(),
        Suite::Tts => tts::run(),
        Suite::All => unreachable!(),
    }
}
