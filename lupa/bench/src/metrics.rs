#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Ms,
    ClicksPerMin,
    MovesPerMin,
    Wpm,
    Percent,
    Mb,
    Count,
}

impl Unit {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ms => "ms",
            Self::ClicksPerMin => "clicks/min",
            Self::MovesPerMin => "moves/min",
            Self::Wpm => "WPM",
            Self::Percent => "%",
            Self::Mb => "MB",
            Self::Count => "",
        }
    }

    pub fn format(self, value: f64) -> String {
        let number = match self {
            Self::Ms => format!("{value:.3}"),
            Self::ClicksPerMin => format!("{value:.0}"),
            Self::MovesPerMin => format!("{value:.1}"),
            Self::Wpm => format!("{value:.1}"),
            Self::Percent => format!("{value:.2}"),
            Self::Mb => format!("{value:.1}"),
            Self::Count => format!("{value:.0}"),
        };
        if self.as_str().is_empty() {
            number
        } else {
            format!("{number} {}", self.as_str())
        }
    }

    pub fn bound(self, value: f64) -> String {
        let number = if (value - value.round()).abs() < 1e-9 {
            format!("{value:.0}")
        } else if value.abs() < 1.0 {
            format!("{value:.2}")
        } else if value.abs() < 100.0 {
            format!("{value:.1}")
        } else {
            format!("{value:.0}")
        };
        if self.as_str().is_empty() {
            number
        } else {
            format!("{number} {}", self.as_str())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stat {
    P50,
    P90,
    P99,
    Max,
}

impl Stat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::P50 => "p50",
            Self::P90 => "p90",
            Self::P99 => "p99",
            Self::Max => "max",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Lower,
    Higher,
}

#[derive(Clone, Copy, Debug)]
pub struct GateSpec {
    pub stat: Stat,
    pub gate: f64,
    pub target: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub struct MetricSpec {
    pub id: &'static str,
    pub unit: Unit,
    pub direction: Direction,
    pub gates: &'static [GateSpec],
}

const fn gate(stat: Stat, gate: f64, target: f64) -> GateSpec {
    GateSpec { stat, gate, target: Some(target) }
}

const fn gate_p99(gate: f64) -> GateSpec {
    GateSpec { stat: Stat::P99, gate, target: None }
}

const fn above(reference: f64) -> GateSpec {
    GateSpec { stat: Stat::P50, gate: reference.next_up(), target: None }
}

const fn below(reference: f64) -> GateSpec {
    GateSpec { stat: Stat::P50, gate: reference.next_down(), target: None }
}

const fn at_least(reference: f64) -> GateSpec {
    GateSpec { stat: Stat::P50, gate: reference, target: None }
}

const fn at_most(reference: f64) -> GateSpec {
    GateSpec { stat: Stat::P50, gate: reference, target: None }
}

pub const METRICS: &[MetricSpec] = &[
    MetricSpec {
        id: "agent.aim",
        unit: Unit::ClicksPerMin,
        direction: Direction::Higher,
        gates: &[above(322.0)],
    },
    MetricSpec {
        id: "agent.aim.accuracy",
        unit: Unit::Percent,
        direction: Direction::Higher,
        gates: &[at_least(95.0)],
    },
    MetricSpec {
        id: "agent.aim.reaction_p50",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[below(178.0)],
    },
    MetricSpec {
        id: "agent.aim.reaction_mean",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[below(178.0)],
    },
    MetricSpec {
        id: "agent.balloons",
        unit: Unit::ClicksPerMin,
        direction: Direction::Higher,
        gates: &[at_least(37.0)],
    },
    MetricSpec {
        id: "agent.balloons.misses",
        unit: Unit::Percent,
        direction: Direction::Lower,
        gates: &[at_most(11.9)],
    },
    MetricSpec {
        id: "agent.2048",
        unit: Unit::MovesPerMin,
        direction: Direction::Higher,
        gates: &[],
    },
    MetricSpec {
        id: "agent.2048.steps",
        unit: Unit::Percent,
        direction: Direction::Higher,
        gates: &[at_least(100.0)],
    },
    MetricSpec {
        id: "agent.2048.invalid",
        unit: Unit::Percent,
        direction: Direction::Higher,
        gates: &[at_least(100.0)],
    },
    MetricSpec {
        id: "agent.2048.valid_moves",
        unit: Unit::Count,
        direction: Direction::Higher,
        gates: &[at_least(17.0)],
    },
    MetricSpec {
        id: "agent.typing",
        unit: Unit::Wpm,
        direction: Direction::Higher,
        gates: &[above(120.0)],
    },
    MetricSpec {
        id: "agent.typing.accuracy",
        unit: Unit::Percent,
        direction: Direction::Higher,
        gates: &[at_least(99.0)],
    },
    MetricSpec {
        id: "wake.first_motion",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate(Stat::P50, 100.0, 50.0), gate(Stat::P99, 255.0, 80.0)],
    },
    MetricSpec {
        id: "wake.first_motion_fast",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[],
    },
    MetricSpec {
        id: "wake.trigger_coverage",
        unit: Unit::Percent,
        direction: Direction::Higher,
        gates: &[gate(Stat::P50, 99.0, 100.0)],
    },
    MetricSpec {
        id: "wake.wakeword",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(3.5)],
    },
    MetricSpec {
        id: "wake.vad",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(0.5)],
    },
    MetricSpec {
        id: "wake.smart_turn",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(27.5)],
    },
    MetricSpec {
        id: "wake.foreword",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(13.0)],
    },
    MetricSpec {
        id: "input.op_to_event",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate(Stat::P99, 2.0, 0.5)],
    },
    MetricSpec {
        id: "eyes.tile_to_index",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate(Stat::P99, 8.0, 4.0)],
    },
    MetricSpec {
        id: "eyes.full_rescan",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate(Stat::P99, 16.0, 8.0)],
    },
    MetricSpec {
        id: "eyes.first_after_idle",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(165.0)],
    },
    MetricSpec {
        id: "eyes.capture_to_index",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(30.0)],
    },
    MetricSpec {
        id: "eyes.capture_to_index.cpu",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[],
    },
    MetricSpec {
        id: "eyes.ocr_det",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(10.5)],
    },
    MetricSpec {
        id: "eyes.ocr_rec",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(2.5)],
    },
    MetricSpec {
        id: "eyes.detector",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(7.0)],
    },
    MetricSpec {
        id: "eyes.icon_embed",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(17.5)],
    },
    MetricSpec {
        id: "memory.embedder",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(10_000.0)],
    },
    MetricSpec {
        id: "mind.first_motion",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate(Stat::P50, 700.0, 350.0), gate_p99(150.0)],
    },
    MetricSpec {
        id: "mind.action",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(370.0)],
    },
    MetricSpec {
        id: "mind.grounding",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(1420.0)],
    },
    MetricSpec {
        id: "a11y.snapshot",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(190.0)],
    },
    MetricSpec {
        id: "hands.wpm",
        unit: Unit::Wpm,
        direction: Direction::Higher,
        gates: &[],
    },
    MetricSpec {
        id: "hands.wpm.accuracy",
        unit: Unit::Percent,
        direction: Direction::Higher,
        gates: &[gate(Stat::P50, 99.9, 100.0)],
    },
    MetricSpec {
        id: "hands.clicks_per_min",
        unit: Unit::ClicksPerMin,
        direction: Direction::Higher,
        gates: &[],
    },
    MetricSpec {
        id: "hands.clicks_per_min.accuracy",
        unit: Unit::Percent,
        direction: Direction::Higher,
        gates: &[gate(Stat::P50, 100.0, 100.0)],
    },
    MetricSpec {
        id: "idle.cpu",
        unit: Unit::Percent,
        direction: Direction::Lower,
        gates: &[gate(Stat::Max, 1.0, 0.2)],
    },
    MetricSpec {
        id: "idle.rss",
        unit: Unit::Mb,
        direction: Direction::Lower,
        gates: &[gate(Stat::Max, 40.0, 20.0)],
    },
    MetricSpec {
        id: "idle.vram",
        unit: Unit::Mb,
        direction: Direction::Lower,
        gates: &[gate(Stat::Max, 0.0, 0.0)],
    },
    MetricSpec {
        id: "idle.poll",
        unit: Unit::Count,
        direction: Direction::Lower,
        gates: &[gate(Stat::Max, 5000.0, 4000.0)],
    },
    MetricSpec {
        id: "active.vram",
        unit: Unit::Mb,
        direction: Direction::Lower,
        gates: &[gate(Stat::Max, 5632.0, 4096.0)],
    },
    MetricSpec {
        id: "active.alloc_per_frame",
        unit: Unit::Count,
        direction: Direction::Lower,
        gates: &[gate(Stat::Max, 0.0, 0.0)],
    },
    MetricSpec {
        id: "active.tile_copies",
        unit: Unit::Count,
        direction: Direction::Lower,
        gates: &[gate(Stat::Max, 0.0, 0.0)],
    },
    MetricSpec {
        id: "wake.fast_path",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate_p99(0.01)],
    },
    MetricSpec {
        id: "wake.first_click",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[],
    },
    MetricSpec {
        id: "core.ring_latency",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[],
    },
];

pub fn spec(id: &str) -> Option<&'static MetricSpec> {
    METRICS.iter().find(|metric| metric.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_plan_metric_is_present() {
        let ids = [
            "wake.first_motion",
            "input.op_to_event",
            "eyes.tile_to_index",
            "eyes.full_rescan",
            "mind.first_motion",
            "idle.cpu",
            "idle.rss",
            "idle.vram",
            "idle.poll",
            "active.vram",
            "active.alloc_per_frame",
            "active.tile_copies",
        ];
        for id in ids {
            assert!(spec(id).is_some(), "{id}");
        }
    }

    #[test]
    fn agent_throughput_must_beat_reference() {
        use crate::baseline::{Verdict, evaluate};

        for (id, reference) in [("agent.aim", 322.0_f64), ("agent.typing", 120.0)] {
            let metric = spec(id).unwrap();
            let check = |value| evaluate(metric.direction, metric.gates[0].gate, value, None);
            assert_eq!(check(reference), Verdict::GateMiss);
            assert_eq!(check(reference.next_up()), Verdict::Pass);
        }
        for (id, floor) in [
            ("agent.aim.accuracy", 95.0_f64),
            ("agent.typing.accuracy", 99.0),
            ("agent.balloons", 37.0),
            ("agent.balloons.misses", 11.9),
            ("agent.2048.steps", 100.0),
            ("agent.2048.invalid", 100.0),
        ] {
            let metric = spec(id).unwrap_or_else(|| panic!("{id}"));
            assert_eq!(metric.gates.len(), 1, "{id}");
            let check = |value| evaluate(metric.direction, metric.gates[0].gate, value, None);
            match metric.direction {
                Direction::Higher => {
                    assert_eq!(check(floor - 0.01), Verdict::GateMiss, "{id}");
                    assert_eq!(check(floor), Verdict::Pass, "{id}");
                }
                Direction::Lower => {
                    assert_eq!(check(floor), Verdict::Pass, "{id}");
                    assert_eq!(check(floor + 0.01), Verdict::GateMiss, "{id}");
                }
            }
        }
        for id in ["agent.aim.reaction_p50", "agent.aim.reaction_mean"] {
            let metric = spec(id).unwrap_or_else(|| panic!("{id}"));
            assert_eq!(metric.direction, Direction::Lower, "{id}");
            let check = |value| evaluate(metric.direction, metric.gates[0].gate, value, None);
            assert_eq!(check(178.0), Verdict::GateMiss, "{id}");
            assert_eq!(check(177.9), Verdict::Pass, "{id}");
        }
        assert_eq!(spec("agent.aim").unwrap().unit, Unit::ClicksPerMin);
        assert_eq!(spec("agent.aim.accuracy").unwrap().unit, Unit::Percent);
        assert_eq!(spec("agent.aim.reaction_p50").unwrap().unit, Unit::Ms);
        assert_eq!(spec("agent.2048").unwrap().unit, Unit::MovesPerMin);
        assert_eq!(spec("agent.typing").unwrap().unit, Unit::Wpm);
    }

    #[test]
    fn latency_cases_have_p99_gates() {
        for id in [
            "mind.action",
            "mind.grounding",
            "a11y.snapshot",
            "wake.wakeword",
            "wake.vad",
            "wake.smart_turn",
            "wake.foreword",
            "eyes.ocr_det",
            "eyes.ocr_rec",
            "eyes.detector",
            "eyes.icon_embed",
            "eyes.first_after_idle",
            "eyes.capture_to_index",
            "memory.embedder",
            "wake.fast_path",
        ] {
            let metric = spec(id).unwrap_or_else(|| panic!("{id}"));
            assert_eq!(metric.unit, Unit::Ms, "{id}");
            assert_eq!(metric.direction, Direction::Lower, "{id}");
            assert_eq!(metric.gates.len(), 1, "{id}");
            assert_eq!(metric.gates[0].stat, Stat::P99, "{id}");
            assert!(metric.gates[0].gate > 0.0, "{id}");
        }
        let first = spec("mind.first_motion").unwrap();
        assert!(first.gates.iter().any(|gate| gate.stat == Stat::P50 && gate.gate == 700.0));
        assert!(first.gates.iter().any(|gate| gate.stat == Stat::P99 && gate.gate > 0.0));
    }

    #[test]
    fn agent_2048_valid_moves_gate_uses_baseline_minimum() {
        let metric = spec("agent.2048.valid_moves").unwrap();
        assert_eq!(metric.unit, Unit::Count);
        assert_eq!(metric.direction, Direction::Higher);
        assert_eq!(metric.gates.len(), 1);
        assert_eq!(metric.gates[0].stat, Stat::P50);
        assert_eq!(metric.gates[0].gate, 17.0);
    }

    #[test]
    fn wake_trigger_coverage_gate_is_99_percent() {
        let metric = spec("wake.trigger_coverage").unwrap();
        assert_eq!(metric.direction, Direction::Higher);
        assert_eq!(metric.unit, Unit::Percent);
        assert_eq!(metric.gates.len(), 1);
        assert_eq!(metric.gates[0].stat, Stat::P50);
        assert_eq!(metric.gates[0].gate, 99.0);
    }

    #[test]
    fn hands_accuracy_floor_only_gates_accuracy() {
        assert!(spec("hands.wpm").unwrap().gates.is_empty());
        assert!(spec("hands.clicks_per_min").unwrap().gates.is_empty());
        let wpm = spec("hands.wpm.accuracy").unwrap().gates;
        assert_eq!(wpm.len(), 1);
        assert_eq!(wpm[0].gate, 99.9);
        assert_eq!(wpm[0].stat, Stat::P50);
        let clicks = spec("hands.clicks_per_min.accuracy").unwrap().gates;
        assert_eq!(clicks.len(), 1);
        assert_eq!(clicks[0].gate, 100.0);
        assert_eq!(clicks[0].stat, Stat::P50);
    }

    #[test]
    fn targets_are_stricter_than_gates() {
        for metric in METRICS {
            for gate in metric.gates {
                let Some(target) = gate.target else {
                    continue;
                };
                match metric.direction {
                    Direction::Lower => assert!(target <= gate.gate, "{}", metric.id),
                    Direction::Higher => assert!(target >= gate.gate, "{}", metric.id),
                }
            }
        }
    }
}
