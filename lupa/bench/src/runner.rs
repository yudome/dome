use crate::baseline::{evaluate, ratchet, Baseline, Verdict};
use crate::benches;
use crate::metrics::{MetricSpec, Stat, METRICS};
use crate::recorder::{Recorder, Stats};

pub trait Bench {
    fn id(&self) -> &'static str;

    fn skip_reason(&self) -> Option<String> {
        None
    }

    fn run(&self, recorder: &mut Recorder);
}

pub enum Outcome {
    Skipped(String),
    Measured(Stats),
}

pub struct GateCheck {
    pub stat: Stat,
    pub gate: f64,
    pub target: Option<f64>,
    pub value: f64,
    pub baseline: Option<f64>,
    pub verdict: Verdict,
}

pub struct MetricReport {
    pub spec: &'static MetricSpec,
    pub outcome: Outcome,
    pub checks: Vec<GateCheck>,
}

impl MetricReport {
    pub fn failed(&self) -> bool {
        self.checks.iter().any(|check| check.verdict != Verdict::Pass)
    }
}

pub fn run_all(filter: Option<&str>, baseline: &Baseline) -> Vec<MetricReport> {
    let registry = benches::registry();
    let mut reports = Vec::new();
    for spec in METRICS {
        if let Some(filter) = filter
            && !spec.id.contains(filter)
        {
            continue;
        }
        let bench = registry.iter().find(|bench| bench.id() == spec.id);
        let outcome = match bench {
            None => Outcome::Skipped("not built".into()),
            Some(bench) => match bench.skip_reason() {
                Some(reason) => Outcome::Skipped(reason),
                None => {
                    let mut recorder = Recorder::new();
                    bench.run(&mut recorder);
                    if recorder.is_empty() {
                        Outcome::Skipped("no samples".into())
                    } else {
                        Outcome::Measured(recorder.stats())
                    }
                }
            },
        };
        let mut checks = Vec::new();
        if let Outcome::Measured(stats) = &outcome {
            for gate in spec.gates {
                let value = stats.get(gate.stat);
                let baseline_value = baseline.get(spec.id, gate.stat).map(|entry| entry.value);
                checks.push(GateCheck {
                    stat: gate.stat,
                    gate: gate.gate,
                    target: gate.target,
                    value,
                    baseline: baseline_value,
                    verdict: evaluate(spec.direction, gate.gate, value, baseline_value),
                });
            }
        }
        reports.push(MetricReport { spec, outcome, checks });
    }
    reports
}

pub fn apply_update(baseline: &mut Baseline, reports: &[MetricReport]) {
    for report in reports {
        let Outcome::Measured(_) = &report.outcome else {
            continue;
        };
        for check in &report.checks {
            if check.verdict == Verdict::GateMiss {
                continue;
            }
            let key = Baseline::key(report.spec.id, check.stat);
            let entry = ratchet(report.spec.direction, check.gate, check.value, baseline.entries.get(&key).copied());
            baseline.entries.insert(key, entry);
        }
    }
}

pub fn failed(reports: &[MetricReport]) -> bool {
    reports.iter().any(MetricReport::failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::baseline::Entry;
    use crate::metrics::{spec, Direction};

    #[test]
    fn registry_ids_all_have_specs() {
        for bench in benches::registry() {
            assert!(spec(bench.id()).is_some(), "{}", bench.id());
        }
    }

    #[test]
    fn unbuilt_metrics_are_skipped_without_numbers() {
        let reports = run_all(Some("hands.click_target"), &Baseline::default());
        assert_eq!(reports.len(), 1);
        assert!(matches!(reports[0].outcome, Outcome::Skipped(_)));
        assert!(reports[0].checks.is_empty());
        assert!(!failed(&reports));
    }

    #[test]
    fn filter_matches_substrings() {
        let reports = run_all(Some("idle."), &Baseline::default());
        let ids: Vec<&str> = reports.iter().map(|report| report.spec.id).collect();
        assert_eq!(ids, ["idle.cpu", "idle.rss", "idle.vram", "idle.poll"]);
    }

    fn measured_report(id: &str, value: f64, baseline: Option<f64>) -> MetricReport {
        let spec = spec(id).unwrap();
        let gate = &spec.gates[0];
        let mut recorder = Recorder::with_capacity(16);
        recorder.record(value);
        MetricReport {
            spec,
            outcome: Outcome::Measured(recorder.stats()),
            checks: vec![GateCheck {
                stat: gate.stat,
                gate: gate.gate,
                target: gate.target,
                value,
                baseline,
                verdict: evaluate(spec.direction, gate.gate, value, baseline),
            }],
        }
    }

    #[test]
    fn apply_update_seeds_then_ratchets() {
        let mut baseline = Baseline::default();
        apply_update(&mut baseline, &[measured_report("input.op_to_event", 1.0, None)]);
        let entry = baseline.get("input.op_to_event", Stat::P99).copied().unwrap();
        assert_eq!(entry, Entry { value: 1.0, streak: 1 });

        apply_update(&mut baseline, &[measured_report("input.op_to_event", 0.9, Some(1.0))]);
        let entry = baseline.get("input.op_to_event", Stat::P99).copied().unwrap();
        assert_eq!(entry, Entry { value: 1.0, streak: 2 });

        apply_update(&mut baseline, &[measured_report("input.op_to_event", 0.8, Some(1.0))]);
        let entry = baseline.get("input.op_to_event", Stat::P99).copied().unwrap();
        assert_eq!(entry, Entry { value: 0.8, streak: 0 });
    }

    #[test]
    fn apply_update_does_not_seed_gate_misses() {
        let mut baseline = Baseline::default();
        let report = measured_report("input.op_to_event", 3.0, None);
        assert!(report.failed());
        apply_update(&mut baseline, &[report]);
        assert!(baseline.entries.is_empty());
    }

    #[test]
    fn regression_marks_report_failed() {
        let report = measured_report("input.op_to_event", 1.2, Some(1.0));
        assert_eq!(report.checks[0].verdict, Verdict::Regression);
        assert!(report.failed());
    }

    #[test]
    fn higher_direction_reports_gate_miss() {
        let report = measured_report("hands.click_target", 200.0, None);
        assert_eq!(report.checks[0].verdict, Verdict::GateMiss);
        assert_eq!(report.spec.direction, Direction::Higher);
    }
}
