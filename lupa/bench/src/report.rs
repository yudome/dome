use std::fmt::Write as _;

use serde_json::{Map, Value, json};

use crate::baseline::Verdict;
use crate::metrics::{Direction, MetricSpec, Stat, Unit};
use crate::runner::{GateCheck, MetricReport, Outcome};

fn write_row(state: &str, id: &str, stat: &str, value: &str, gate: &str, target: &str, baseline: &str) {
    println!(
        "{:<7} {:<30} {:<4} {:>14} {:>26} {:>24}  {}",
        state, id, stat, value, gate, target, baseline
    );
}

pub fn print_table(reports: &[MetricReport]) {
    write_row("state", "metric", "stat", "value", "gate", "target", "baseline");
    for report in reports {
        let unit = report.spec.unit;
        match &report.outcome {
            Outcome::Skipped(reason) => write_row(
                "skipped",
                report.spec.id,
                "-",
                "-",
                &gates_text(report.spec),
                &targets_text(report.spec),
                reason,
            ),
            Outcome::Measured(stats) if report.checks.is_empty() => {
                for stat in [Stat::P50, Stat::P99, Stat::Max] {
                    write_row("info", report.spec.id, stat.as_str(), &unit.format(stats.get(stat)), "-", "-", "");
                }
            }
            Outcome::Measured(_) => {
                for check in &report.checks {
                    let state = match check.verdict {
                        Verdict::Pass => "ok",
                        Verdict::GateMiss | Verdict::Regression => "FAIL",
                    };
                    let baseline = check.baseline.map(|value| unit.format(value)).unwrap_or_else(|| "-".into());
                    let note = match check.verdict {
                        Verdict::Pass => String::new(),
                        Verdict::GateMiss => "gate miss".into(),
                        Verdict::Regression => match check.baseline {
                            Some(baseline) => format!("{:+.1}% vs baseline", delta_percent(report.spec.direction, check.value, baseline)),
                            None => "regression".into(),
                        },
                    };
                    let target = check.target.map(|value| bound_text(report.spec.direction, value, unit)).unwrap_or_else(|| "-".into());
                    let baseline = if note.is_empty() { baseline } else { format!("{baseline}  {note}") };
                    write_row(
                        state,
                        report.spec.id,
                        check.stat.as_str(),
                        &unit.format(check.value),
                        &bound_text(report.spec.direction, check.gate, unit),
                        &target,
                        &baseline,
                    );
                }
            }
        }
    }
}

fn delta_percent(direction: Direction, value: f64, baseline: f64) -> f64 {
    if baseline == 0.0 {
        return 0.0;
    }
    match direction {
        Direction::Lower => (value - baseline) / baseline * 100.0,
        Direction::Higher => (baseline - value) / baseline * 100.0,
    }
}

fn bound_text(direction: Direction, value: f64, unit: Unit) -> String {
    let sign = match direction {
        Direction::Lower => '<',
        Direction::Higher => '>',
    };
    format!("{sign} {}", unit.bound(value))
}

fn gates_text(spec: &MetricSpec) -> String {
    let mut out = String::new();
    for (index, gate) in spec.gates.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        let sign = match spec.direction {
            Direction::Lower => '<',
            Direction::Higher => '>',
        };
        write!(out, "{} {} {}", gate.stat.as_str(), sign, spec.unit.bound(gate.gate)).unwrap();
    }
    if out.is_empty() {
        "-".into()
    } else {
        out
    }
}

fn targets_text(spec: &MetricSpec) -> String {
    let mut out = String::new();
    for (index, gate) in spec.gates.iter().enumerate() {
        let Some(target) = gate.target else {
            continue;
        };
        if index > 0 {
            out.push_str(", ");
        }
        let sign = match spec.direction {
            Direction::Lower => '<',
            Direction::Higher => '>',
        };
        write!(out, "{} {} {}", gate.stat.as_str(), sign, spec.unit.bound(target)).unwrap();
    }
    if out.is_empty() {
        "-".into()
    } else {
        out
    }
}

fn verdict_name(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Pass => "ok",
        Verdict::GateMiss => "gate_miss",
        Verdict::Regression => "regression",
    }
}

fn check_json(check: &GateCheck) -> Value {
    json!({
        "stat": check.stat.as_str(),
        "value": check.value,
        "gate": check.gate,
        "target": check.target,
        "baseline": check.baseline,
        "status": verdict_name(check.verdict),
    })
}

pub fn to_json(reports: &[MetricReport]) -> String {
    let metrics: Vec<Value> = reports
        .iter()
        .map(|report| {
            let mut object = Map::new();
            object.insert("id".into(), report.spec.id.into());
            object.insert("unit".into(), report.spec.unit.as_str().into());
            match &report.outcome {
                Outcome::Skipped(reason) => {
                    object.insert("status".into(), "skipped".into());
                    object.insert("reason".into(), reason.clone().into());
                }
                Outcome::Measured(stats) => {
                    object.insert("status".into(), "measured".into());
                    object.insert(
                        "stats".into(),
                        json!({
                            "count": stats.count,
                            "p50": stats.p50,
                            "p90": stats.p90,
                            "p99": stats.p99,
                            "max": stats.max,
                        }),
                    );
                    if !report.checks.is_empty() {
                        object.insert("checks".into(), report.checks.iter().map(check_json).collect());
                    }
                }
            }
            Value::Object(object)
        })
        .collect();
    let mut out = serde_json::to_string_pretty(&json!({
        "failed": reports.iter().any(MetricReport::failed),
        "metrics": metrics,
    }))
    .expect("report serializes");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::baseline::Baseline;
    use crate::runner::run_all;

    #[test]
    fn json_report_parses_and_carries_skips() {
        let reports = run_all(Some("hands.click_target"), &Baseline::default());
        let body = to_json(&reports);
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["failed"], json!(false));
        let metrics = value["metrics"].as_array().unwrap();
        assert_eq!(metrics.len(), 1);
        assert_eq!(metrics[0]["status"], "skipped");
        assert_eq!(metrics[0]["reason"], "not built");
    }

    #[test]
    fn json_report_marks_failures() {
        let reports = run_all(Some("hands.click_target"), &Baseline::default());
        let failed = crate::runner::failed(&reports);
        assert!(!failed);
        let body = to_json(&reports);
        assert!(body.contains("\"failed\": false"));
    }
}
