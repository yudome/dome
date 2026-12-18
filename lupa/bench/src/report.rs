use std::fmt::Write as _;

use serde_json::{Map, Value, json};

use crate::baseline::Verdict;
use crate::metrics::{Direction, MetricSpec, Stat, Unit};
use crate::runner::{DetailTable, GateCheck, MetricReport, Outcome};

fn write_row(state: &str, id: &str, stat: &str, value: &str, gate: &str, target: &str, baseline: &str) {
    println!(
        "{:<7} {:<30} {:<4} {:>14} {:>26} {:>24}  {}",
        state, id, stat, value, gate, target, baseline
    );
}

pub fn print_detail_table(table: &DetailTable) {
    println!();
    println!("{}", table.title);
    let mut widths: Vec<usize> = table.headers.iter().map(|header| header.chars().count()).collect();
    for row in &table.rows {
        for (index, cell) in row.iter().enumerate() {
            if index < widths.len() {
                widths[index] = widths[index].max(cell.chars().count());
            }
        }
    }
    let print_cells = |cells: &[String]| {
        let mut line = String::new();
        for (index, cell) in cells.iter().enumerate() {
            if index > 0 {
                line.push_str("  ");
            }
            if index + 1 == cells.len() {
                line.push_str(cell);
            } else {
                line.push_str(&format!("{cell:<width$}", width = widths[index].max(cell.chars().count())));
            }
        }
        println!("{line}");
    };
    print_cells(&table.headers);
    for row in &table.rows {
        print_cells(row);
    }
    if !table.note.is_empty() {
        println!("{}", table.note);
    }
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
            Outcome::Failed(reason) => write_row(
                "FAIL",
                report.spec.id,
                "-",
                "-",
                &gates_text(report.spec),
                &targets_text(report.spec),
                reason,
            ),
            Outcome::Incomplete(reason) => write_row(
                "INCOMPLETE",
                report.spec.id,
                "-",
                "-",
                &gates_text(report.spec),
                &targets_text(report.spec),
                reason,
            ),
            Outcome::Measured(_) if report.checks.is_empty() && report.details.is_some() => {
                if let Some(details) = &report.details {
                    print_detail_table(details);
                }
            }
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
        Direction::Lower => "<=",
        Direction::Higher => ">=",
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
            Direction::Lower => "<=",
            Direction::Higher => ">=",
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
            Direction::Lower => "<=",
            Direction::Higher => ">=",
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
                Outcome::Failed(reason) => {
                    object.insert("status".into(), "failed".into());
                    object.insert("reason".into(), reason.clone().into());
                }
                Outcome::Incomplete(reason) => {
                    object.insert("status".into(), "incomplete".into());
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
                    if let Some(details) = &report.details {
                        object.insert(
                            "details".into(),
                            json!({
                                "title": details.title,
                                "headers": details.headers,
                                "rows": details.rows,
                                "note": details.note,
                            }),
                        );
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
        let reports = run_all(Some("agent.aim"), &Baseline::default());
        let body = to_json(&reports);
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["failed"], json!(false));
        let metrics = value["metrics"].as_array().unwrap();
        assert_eq!(metrics.len(), 4);
        for metric in metrics {
            assert_eq!(metric["status"], "skipped");
            assert!(metric["reason"].as_str().is_some_and(|reason| !reason.is_empty()));
        }
    }

    #[test]
    fn json_report_marks_failures() {
        let reports = run_all(Some("agent.aim"), &Baseline::default());
        let failed = crate::runner::failed(&reports);
        assert!(!failed);
        let body = to_json(&reports);
        assert!(body.contains("\"failed\": false"));
        let report = MetricReport {
            spec: crate::metrics::spec("input.op_to_event").unwrap(),
            outcome: Outcome::Failed("boom".into()),
            checks: Vec::new(),
            details: None,
        };
        assert!(report.failed());
        let value: Value = serde_json::from_str(&to_json(&[report])).unwrap();
        assert_eq!(value["failed"], json!(true));
        assert_eq!(value["metrics"][0]["status"], "failed");
        assert_eq!(value["metrics"][0]["reason"], "boom");
        let incomplete = MetricReport {
            spec: crate::metrics::spec("active.vram").unwrap(),
            outcome: Outcome::Incomplete("load timeout".into()),
            checks: Vec::new(),
            details: None,
        };
        assert!(incomplete.failed());
        let value: Value = serde_json::from_str(&to_json(&[incomplete])).unwrap();
        assert_eq!(value["failed"], json!(true));
        assert_eq!(value["metrics"][0]["status"], "incomplete");
        assert_eq!(value["metrics"][0]["reason"], "load timeout");
    }

    #[test]
    fn gate_text_uses_inclusive_floor_and_ceiling() {
        assert_eq!(bound_text(Direction::Higher, 100.0, Unit::Percent), ">= 100 %");
        assert_eq!(bound_text(Direction::Lower, 2.0, Unit::Ms), "<= 2 ms");
        let clicks = crate::metrics::spec("hands.clicks_per_min.accuracy").unwrap();
        assert_eq!(gates_text(clicks), "p50 >= 100 %");
        assert!(targets_text(clicks).contains(">= 100 %"));
    }
}
