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

    fn run_checked(&self, recorder: &mut Recorder) -> Result<(), String> {
        self.run(recorder);
        Ok(())
    }

    fn incomplete_reason(&self) -> Option<String> {
        None
    }

    fn details(&self) -> Option<DetailTable> {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DetailTable {
    pub title: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub note: String,
}

pub enum Outcome {
    Skipped(String),
    Failed(String),
    Incomplete(String),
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
    pub details: Option<DetailTable>,
}

impl MetricReport {
    pub fn failed(&self) -> bool {
        matches!(
            self.outcome,
            Outcome::Failed(_) | Outcome::Incomplete(_)
        ) || self.checks.iter().any(|check| check.verdict != Verdict::Pass)
    }
}

fn sandbox_active() -> bool {
    std::env::var(crate::benches::input::SANDBOX_ENV).ok().as_deref() == Some("1")
}

fn skip_outcome(reason: String, sandbox: bool, require_all: bool) -> Outcome {
    if require_all {
        Outcome::Failed(format!("skipped in strict mode: {reason}"))
    } else if sandbox {
        Outcome::Failed(format!("skipped in sandbox: {reason}"))
    } else {
        Outcome::Skipped(reason)
    }
}

fn empty_outcome(sandbox: bool, require_all: bool) -> Outcome {
    if require_all {
        Outcome::Failed("no samples in strict mode".into())
    } else if sandbox {
        Outcome::Failed("no samples in sandbox".into())
    } else {
        Outcome::Skipped("no samples".into())
    }
}

pub fn run_all(filter: Option<&str>, baseline: &Baseline) -> Vec<MetricReport> {
    run_all_with(filter, baseline, false)
}

pub fn run_all_with(
    filter: Option<&str>,
    baseline: &Baseline,
    require_all: bool,
) -> Vec<MetricReport> {
    let registry = benches::registry();
    let sandbox = sandbox_active();
    let mut reports = Vec::new();
    for spec in METRICS {
        if let Some(filter) = filter
            && !spec.id.contains(filter)
        {
            continue;
        }
        let bench = registry.iter().find(|bench| bench.id() == spec.id);
        let (outcome, details) = match bench {
            None => (skip_outcome("not built".into(), sandbox, require_all), None),
            Some(bench) => match bench.skip_reason() {
                Some(reason) => (skip_outcome(reason, sandbox, require_all), None),
                None => {
                    let mut recorder = Recorder::new();
                    match bench.run_checked(&mut recorder) {
                        Err(error) => (Outcome::Failed(error), None),
                        Ok(()) => {
                            if let Some(reason) = bench.incomplete_reason() {
                                (Outcome::Incomplete(reason), bench.details())
                            } else {
                                let details = bench.details();
                                if recorder.is_empty() {
                                    (empty_outcome(sandbox, require_all), details)
                                } else {
                                    (Outcome::Measured(recorder.stats()), details)
                                }
                            }
                        }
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
        reports.push(MetricReport {
            spec,
            outcome,
            checks,
            details,
        });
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
        let reports = run_all(Some("agent.aim"), &Baseline::default());
        assert_eq!(reports.len(), 4);
        for report in &reports {
            assert!(matches!(report.outcome, Outcome::Skipped(_)));
            assert!(report.checks.is_empty());
        }
        assert!(!failed(&reports));
    }

    #[test]
    fn filter_matches_substrings() {
        let reports = run_all(Some("idle."), &Baseline::default());
        let ids: Vec<&str> = reports.iter().map(|report| report.spec.id).collect();
        assert_eq!(ids, ["idle.cpu", "idle.rss", "idle.vram", "idle.poll"]);
    }

    #[test]
    fn hands_filter_selects_throughput_and_accuracy_cases() {
        let reports = run_all(Some("hands.wpm"), &Baseline::default());
        let ids: Vec<&str> = reports.iter().map(|report| report.spec.id).collect();
        assert_eq!(ids, ["hands.wpm", "hands.wpm.accuracy"]);
        let reports = run_all(Some("hands.clicks_per_min"), &Baseline::default());
        let ids: Vec<&str> = reports.iter().map(|report| report.spec.id).collect();
        assert_eq!(ids, ["hands.clicks_per_min", "hands.clicks_per_min.accuracy"]);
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
            details: None,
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
    fn sandbox_skips_become_failures() {
        assert!(matches!(
            skip_outcome("missing".into(), false, false),
            Outcome::Skipped(_)
        ));
        assert!(matches!(
            skip_outcome("missing".into(), true, false),
            Outcome::Failed(_)
        ));
        assert!(matches!(
            skip_outcome("missing".into(), false, true),
            Outcome::Failed(_)
        ));
        assert!(matches!(
            empty_outcome(false, false),
            Outcome::Skipped(_)
        ));
        assert!(matches!(
            empty_outcome(true, false),
            Outcome::Failed(_)
        ));
        assert!(matches!(
            empty_outcome(false, true),
            Outcome::Failed(_)
        ));
    }

    #[test]
    fn strict_mode_fails_on_skips() {
        let reports = run_all_with(Some("agent.aim"), &Baseline::default(), true);
        assert_eq!(reports.len(), 4);
        for report in &reports {
            assert!(matches!(report.outcome, Outcome::Failed(_)));
        }
        assert!(failed(&reports));
    }

    #[test]
    fn incomplete_reports_fail() {
        let report = MetricReport {
            spec: spec("idle.poll").unwrap(),
            outcome: Outcome::Incomplete("missing telemetry".into()),
            checks: Vec::new(),
            details: None,
        };
        assert!(report.failed());
    }

    #[test]
    fn higher_direction_reports_gate_miss() {
        let report = measured_report("hands.clicks_per_min.accuracy", 50.0, None);
        assert_eq!(report.checks[0].verdict, Verdict::GateMiss);
        assert_eq!(report.spec.direction, Direction::Higher);
    }
}
