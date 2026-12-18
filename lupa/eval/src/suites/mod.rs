use crate::gates::AccuracyUnit;

pub mod ears_suites;
pub mod grounding;
pub mod intents;
pub mod llm;
pub mod memory;
pub mod omni_tier;
pub mod stt_eval;
pub mod vision;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suite {
    Stt,
    Wake,
    Vad,
    Ocr,
    Detector,
    Icon,
    Intents,
    Llm,
    LlmGemma,
    Memory,
    SmartTurn,
    OmniTier,
    ScreenSpotV2,
    ScreenSpotPro,
    OSworldG,
    UiVision,
    GroundingMix,
    Grounding,
    All,
}

impl Suite {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "stt" => Self::Stt,
            "wake" => Self::Wake,
            "vad" => Self::Vad,
            "ocr" => Self::Ocr,
            "detector" => Self::Detector,
            "icon" => Self::Icon,
            "intents" => Self::Intents,
            "llm" => Self::Llm,
            "llm-gemma" | "llm_gemma" | "gemma-llm" | "gemma_llm" => Self::LlmGemma,
            "memory" => Self::Memory,
            "smartturn" | "smart-turn" | "smart_turn" => Self::SmartTurn,
            "omni-tier" | "omni_tier" | "gemma-omni" | "gemma_omni" | "omni" => Self::OmniTier,
            "screenspot-v2" | "screenspot_v2" => Self::ScreenSpotV2,
            "screenspot-pro" | "screenspot_pro" => Self::ScreenSpotPro,
            "osworld-g" | "osworld_g" => Self::OSworldG,
            "ui-vision" | "ui_vision" => Self::UiVision,
            "grounding-mix" | "grounding_mix" | "grounding-280" | "grounding_280" => {
                Self::GroundingMix
            }
            "grounding" => Self::Grounding,
            "all" => Self::All,
            _ => return None,
        })
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Stt => "stt",
            Self::Wake => "wake",
            Self::Vad => "vad",
            Self::Ocr => "ocr",
            Self::Detector => "detector",
            Self::Icon => "icon",
            Self::Intents => "intents",
            Self::Llm => "llm",
            Self::LlmGemma => "llm-gemma",
            Self::Memory => "memory",
            Self::SmartTurn => "smartturn",
            Self::OmniTier => "omni-tier",
            Self::ScreenSpotV2 => "screenspot-v2",
            Self::ScreenSpotPro => "screenspot-pro",
            Self::OSworldG => "osworld-g",
            Self::UiVision => "ui-vision",
            Self::GroundingMix => "grounding-mix",
            Self::Grounding => "grounding",
            Self::All => "all",
        }
    }

    pub fn members(self) -> &'static [Suite] {
        const ALL: &[Suite] = &[
            Suite::Stt,
            Suite::Wake,
            Suite::Vad,
            Suite::Ocr,
            Suite::Detector,
            Suite::Icon,
            Suite::Intents,
            Suite::Llm,
            Suite::LlmGemma,
            Suite::Memory,
            Suite::SmartTurn,
            Suite::OmniTier,
            Suite::ScreenSpotV2,
            Suite::ScreenSpotPro,
            Suite::OSworldG,
            Suite::UiVision,
            Suite::GroundingMix,
        ];
        const GROUNDING: &[Suite] = &[
            Suite::ScreenSpotV2,
            Suite::ScreenSpotPro,
            Suite::OSworldG,
            Suite::UiVision,
            Suite::GroundingMix,
        ];
        match self {
            Self::All => ALL,
            Self::Grounding => GROUNDING,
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
        Suite::Vad => ears_suites::run_vad(),
        Suite::Ocr => vision::run_ocr(),
        Suite::Detector => vision::run_detector(),
        Suite::Icon => vision::run_icon(),
        Suite::Intents => intents::run(),
        Suite::Llm => llm::run(),
        Suite::LlmGemma => llm::run_gemma(),
        Suite::Memory => memory::run(),
        Suite::SmartTurn => ears_suites::run_smartturn(),
        Suite::OmniTier => omni_tier::run(),
        Suite::ScreenSpotV2 => grounding::run_screenspot_v2(),
        Suite::ScreenSpotPro => grounding::run_screenspot_pro(),
        Suite::OSworldG => grounding::run_osworld_g(),
        Suite::UiVision => grounding::run_ui_vision(),
        Suite::GroundingMix => grounding::run_grounding_mix(),
        Suite::Grounding => unreachable!(),
        Suite::All => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_eval_grammar_passes_runtime_validation() {
        let built = lupa_mind::build_request(&lupa_mind::Scene::default(), "click Save");
        let grammars = [
            ("action", lupa_mind::action_grammar().0),
            ("grounding", lupa_mind::grounding::grammar().0),
            ("omni-triage", super::omni_tier::OMNI_TRIAGE_GRAMMAR.to_string()),
            ("build-request", built.grammar.expect("grammar").0),
        ];
        for (name, grammar) in grammars {
            lupa_mind::validate_grammar(&grammar)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
        }
    }
}
