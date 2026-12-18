use lupa_bench::metrics::Direction;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccuracyUnit {
    Ratio,
    Percent,
    PerHour,
    Count,
}

impl AccuracyUnit {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ratio => "ratio",
            Self::Percent => "%",
            Self::PerHour => "/h",
            Self::Count => "",
        }
    }

    pub fn format(self, value: f64) -> String {
        match self {
            Self::Ratio => format!("{value:.3}"),
            Self::Percent => format!("{value:.2} %"),
            Self::PerHour => format!("{value:.2} /h"),
            Self::Count => format!("{value:.0}"),
        }
    }

    pub fn bound(self, direction: Direction, bound: f64) -> String {
        let sign = match direction {
            Direction::Lower => "<=",
            Direction::Higher => ">=",
        };
        format!("{sign} {}", self.format(bound))
    }

    pub fn passes(self, direction: Direction, value: f64, bound: f64) -> bool {
        match direction {
            Direction::Lower => value <= bound,
            Direction::Higher => value >= bound,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GateSpec {
    pub id: &'static str,
    pub unit: AccuracyUnit,
    pub direction: Direction,
    pub bound: f64,
}

const fn spec(id: &'static str, unit: AccuracyUnit, direction: Direction, bound: f64) -> GateSpec {
    GateSpec { id, unit, direction, bound }
}

pub const GATES: &[GateSpec] = &[
    spec("stt.wer.test_clean.foreword-lupa", AccuracyUnit::Percent, Direction::Lower, 8.0),
    spec("stt.wer.test_clean.foreword-stock", AccuracyUnit::Percent, Direction::Lower, 8.0),
    spec("stt.wer.test_other.foreword-lupa", AccuracyUnit::Percent, Direction::Lower, 15.0),
    spec("stt.wer.test_other.foreword-stock", AccuracyUnit::Percent, Direction::Lower, 15.0),
    spec("stt.commands_clean", AccuracyUnit::Ratio, Direction::Higher, 0.95),
    spec("stt.commands_noisy", AccuracyUnit::Ratio, Direction::Higher, 0.90),
    spec("stt.commands_fresh_clean", AccuracyUnit::Ratio, Direction::Higher, 0.9006),
    spec("stt.commands_fresh_noisy", AccuracyUnit::Ratio, Direction::Higher, 0.8832),
    spec("stt.librispeech_wer.test_clean", AccuracyUnit::Percent, Direction::Lower, 4.538),
    spec("stt.librispeech_wer.test_other", AccuracyUnit::Percent, Direction::Lower, 13.793),
    spec("wake.recall", AccuracyUnit::Ratio, Direction::Higher, 0.90),
    spec("wake.fa_per_hour", AccuracyUnit::PerHour, Direction::Lower, 0.5),
    spec("vad.frame_f1", AccuracyUnit::Ratio, Direction::Higher, 0.9),
    spec("ocr.cer", AccuracyUnit::Percent, Direction::Lower, 3.0),
    spec("detector.map50", AccuracyUnit::Ratio, Direction::Higher, 0.3032),
    spec("detector.map50_95", AccuracyUnit::Ratio, Direction::Higher, 0.177),
    spec("icon.top1", AccuracyUnit::Ratio, Direction::Higher, 0.70),
    spec("intents.fast_path_accuracy", AccuracyUnit::Ratio, Direction::Higher, 0.95),
    spec("llm.action_accuracy", AccuracyUnit::Ratio, Direction::Higher, 0.80),
    spec("llm.gemma.accuracy", AccuracyUnit::Ratio, Direction::Higher, 0.7075),
    spec("llm.gemma.action.accuracy", AccuracyUnit::Ratio, Direction::Higher, 0.645),
    spec("llm.gemma.tool_call.json_valid", AccuracyUnit::Ratio, Direction::Higher, 0.845),
    spec("llm.gemma.tool_call.accuracy", AccuracyUnit::Ratio, Direction::Higher, 0.770),
    spec("memory.recall_at_5", AccuracyUnit::Ratio, Direction::Higher, 0.76),
    spec("smartturn.eot_accuracy", AccuracyUnit::Ratio, Direction::Higher, 0.91),
    spec("smartturn.false_cut_rate", AccuracyUnit::Ratio, Direction::Lower, 0.14),
    spec("omni.gemma.accuracy", AccuracyUnit::Ratio, Direction::Higher, 0.628),
    spec("screenspot_v2.gemma.accuracy", AccuracyUnit::Ratio, Direction::Higher, 0.85),
    spec("screenspot_v2.gemma_vs_uivenus.accuracy", AccuracyUnit::Ratio, Direction::Higher, -0.03),
    spec("screenspot_pro.gemma.accuracy", AccuracyUnit::Ratio, Direction::Higher, 0.50),
    spec("screenspot_pro.gemma_vs_uivenus.accuracy", AccuracyUnit::Ratio, Direction::Higher, -0.03),
    spec("osworld_g.gemma.accuracy", AccuracyUnit::Ratio, Direction::Higher, 0.52),
    spec("osworld_g.gemma_vs_uivenus.accuracy", AccuracyUnit::Ratio, Direction::Higher, -0.03),
    spec("ui_vision.gemma.accuracy", AccuracyUnit::Ratio, Direction::Higher, 0.37),
    spec("ui_vision.gemma_vs_uivenus.accuracy", AccuracyUnit::Ratio, Direction::Higher, -0.03),
    spec("grounding.gemma.accuracy", AccuracyUnit::Ratio, Direction::Higher, 0.1771),
];

pub fn gate(id: &str) -> Option<&'static GateSpec> {
    GATES.iter().find(|candidate| candidate.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_plan_gate_is_present_with_initial_bounds() {
        let expected = [
            ("stt.wer.test_clean.foreword-lupa", 8.0),
            ("stt.wer.test_clean.foreword-stock", 8.0),
            ("stt.wer.test_other.foreword-lupa", 15.0),
            ("stt.wer.test_other.foreword-stock", 15.0),
            ("stt.commands_clean", 0.95),
            ("stt.commands_noisy", 0.90),
            ("stt.commands_fresh_clean", 0.9006),
            ("stt.commands_fresh_noisy", 0.8832),
            ("stt.librispeech_wer.test_clean", 4.538),
            ("stt.librispeech_wer.test_other", 13.793),
            ("wake.recall", 0.90),
            ("wake.fa_per_hour", 0.5),
            ("vad.frame_f1", 0.9),
            ("ocr.cer", 3.0),
            ("detector.map50", 0.3032),
            ("detector.map50_95", 0.177),
            ("icon.top1", 0.70),
            ("intents.fast_path_accuracy", 0.95),
            ("llm.action_accuracy", 0.80),
            ("llm.gemma.accuracy", 0.7075),
            ("llm.gemma.action.accuracy", 0.645),
            ("llm.gemma.tool_call.json_valid", 0.845),
            ("llm.gemma.tool_call.accuracy", 0.770),
            ("memory.recall_at_5", 0.76),
            ("smartturn.eot_accuracy", 0.91),
            ("smartturn.false_cut_rate", 0.14),
            ("omni.gemma.accuracy", 0.628),
            ("screenspot_v2.gemma.accuracy", 0.85),
            ("screenspot_v2.gemma_vs_uivenus.accuracy", -0.03),
            ("screenspot_pro.gemma.accuracy", 0.50),
            ("screenspot_pro.gemma_vs_uivenus.accuracy", -0.03),
            ("osworld_g.gemma.accuracy", 0.52),
            ("osworld_g.gemma_vs_uivenus.accuracy", -0.03),
            ("ui_vision.gemma.accuracy", 0.37),
            ("ui_vision.gemma_vs_uivenus.accuracy", -0.03),
            ("grounding.gemma.accuracy", 0.1771),
        ];
        for (id, bound) in expected {
            let spec = gate(id).unwrap_or_else(|| panic!("missing {id}"));
            assert_eq!(spec.bound, bound, "{id}");
        }
        assert_eq!(GATES.len(), expected.len());
    }

    #[test]
    fn units_format_and_compare() {
        assert_eq!(AccuracyUnit::Percent.format(3.2), "3.20 %");
        assert_eq!(AccuracyUnit::Ratio.format(0.95), "0.950");
        assert_eq!(AccuracyUnit::PerHour.format(0.25), "0.25 /h");
        assert_eq!(AccuracyUnit::Percent.bound(Direction::Lower, 8.0), "<= 8.00 %");
        assert_eq!(AccuracyUnit::Ratio.bound(Direction::Higher, 0.9), ">= 0.900");
        assert!(AccuracyUnit::Ratio.passes(Direction::Higher, 0.9, 0.9));
        assert!(!AccuracyUnit::Ratio.passes(Direction::Higher, 0.89, 0.9));
        assert!(AccuracyUnit::Percent.passes(Direction::Lower, 8.0, 8.0));
        assert!(!AccuracyUnit::Percent.passes(Direction::Lower, 8.01, 8.0));
    }
}
