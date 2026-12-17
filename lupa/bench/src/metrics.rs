#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Ms,
    ClicksPerMin,
    Percent,
    Mb,
    Count,
}

impl Unit {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ms => "ms",
            Self::ClicksPerMin => "clicks/min",
            Self::Percent => "%",
            Self::Mb => "MB",
            Self::Count => "",
        }
    }

    pub fn format(self, value: f64) -> String {
        let number = match self {
            Self::Ms => format!("{value:.3}"),
            Self::ClicksPerMin => format!("{value:.0}"),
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

pub const METRICS: &[MetricSpec] = &[
    MetricSpec {
        id: "wake.first_motion",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate(Stat::P50, 100.0, 50.0), gate(Stat::P99, 150.0, 80.0)],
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
        id: "voice.stop_to_audio",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate(Stat::P50, 500.0, 250.0)],
    },
    MetricSpec {
        id: "voice.barge_in_cut",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate(Stat::Max, 80.0, 30.0)],
    },
    MetricSpec {
        id: "mind.first_motion",
        unit: Unit::Ms,
        direction: Direction::Lower,
        gates: &[gate(Stat::P50, 700.0, 350.0)],
    },
    MetricSpec {
        id: "hands.click_target",
        unit: Unit::ClicksPerMin,
        direction: Direction::Higher,
        gates: &[gate(Stat::P50, 300.0, 600.0)],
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
        gates: &[gate(Stat::Max, 0.0, 0.0)],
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
        gates: &[],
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
            "voice.stop_to_audio",
            "voice.barge_in_cut",
            "mind.first_motion",
            "hands.click_target",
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
    fn targets_are_stricter_than_gates() {
        for metric in METRICS {
            for gate in metric.gates {
                let target = gate.target.expect("target");
                match metric.direction {
                    Direction::Lower => assert!(target <= gate.gate, "{}", metric.id),
                    Direction::Higher => assert!(target >= gate.gate, "{}", metric.id),
                }
            }
        }
    }
}
