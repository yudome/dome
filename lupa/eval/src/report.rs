use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use serde::Serialize;

use crate::gates::gate;
use crate::suites::{self, Suite};

#[derive(Clone, Debug, Serialize)]
pub struct MetricReport {
    pub metric: String,
    pub value: f64,
    pub unit: &'static str,
    pub gate: Option<String>,
    pub passed: bool,
    pub dataset_size: usize,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SkippedMetricReport {
    pub metric: String,
    pub reason: String,
    pub dataset_size: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct SuiteReport {
    pub suite: &'static str,
    pub status: &'static str,
    pub reason: Option<String>,
    pub passed: bool,
    pub dataset_size: usize,
    pub metrics: Vec<MetricReport>,
    pub skipped_metrics: Vec<SkippedMetricReport>,
}

#[derive(Clone, Debug, Serialize)]
pub struct EvalReport {
    pub failed: bool,
    pub suites: Vec<SuiteReport>,
}

pub fn report_for(suite: Suite) -> SuiteReport {
    match suites::run_one(suite) {
        Ok(output) => {
            let mut failed = false;
            let metrics = output
                .samples
                .iter()
                .map(|sample| {
                    let spec = gate(&sample.id);
                    let unit = sample
                        .unit
                        .or_else(|| spec.map(|spec| spec.unit))
                        .map_or("ratio", |unit| unit.as_str());
                    let bound = sample.gate_bound.or_else(|| spec.map(|spec| spec.bound));
                    let gate_text = match (spec, bound) {
                        (Some(spec), Some(bound)) => Some(spec.unit.bound(spec.direction, bound)),
                        _ => None,
                    };
                    let passed = match (spec, bound) {
                        (Some(spec), Some(bound)) => spec.unit.passes(spec.direction, sample.value, bound),
                        _ => true,
                    };
                    if !passed {
                        failed = true;
                    }
                    MetricReport {
                        metric: sample.id.clone(),
                        value: sample.value,
                        unit,
                        gate: gate_text,
                        passed,
                        dataset_size: sample.dataset_size,
                        detail: sample.detail.clone(),
                    }
                })
                .collect();
            let skipped_metrics = output
                .skipped_metrics
                .iter()
                .map(|skip| SkippedMetricReport {
                    metric: skip.metric.clone(),
                    reason: skip.reason.clone(),
                    dataset_size: skip.dataset_size,
                })
                .collect();
            SuiteReport {
                suite: suite.id(),
                status: if failed { "fail" } else { "pass" },
                reason: None,
                passed: !failed,
                dataset_size: output.dataset_size,
                metrics,
                skipped_metrics,
            }
        }
        Err(skip) => SuiteReport {
            suite: suite.id(),
            status: "skipped",
            reason: Some(skip.reason),
            passed: true,
            dataset_size: skip.dataset_size,
            metrics: Vec::new(),
            skipped_metrics: Vec::new(),
        },
    }
}

pub fn run(selected: Suite) -> EvalReport {
    let suites = selected
        .members()
        .iter()
        .map(|suite| report_for(*suite))
        .collect::<Vec<_>>();
    let failed = suites.iter().any(|suite| !suite.passed);
    EvalReport { failed, suites }
}

pub fn run_suite(selected: Suite) -> Vec<SuiteReport> {
    run(selected).suites
}

pub fn write_json_report(selected: Suite, report: &EvalReport) -> Result<PathBuf, String> {
    let dir = crate::dataset::root();
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(format!("{}.json", selected.id()));
    let text = serde_json::to_string_pretty(report).map_err(|e| format!("json: {e}"))?;
    fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

pub fn format_table(report: &EvalReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<8} {:<31} {:>12} {:<16} {:<7} {:>6}  detail",
        "suite", "metric", "value", "gate", "result", "size"
    );
    for suite in &report.suites {
        if suite.status == "skipped" {
            let _ = writeln!(
                out,
                "{:<8} {:<31} {:>12} {:<16} {:<7} {:>6}  {}",
                suite.suite,
                "skipped",
                "-",
                "-",
                "skip",
                suite.dataset_size,
                suite.reason.as_deref().unwrap_or("")
            );
            continue;
        }
        for metric in &suite.metrics {
            let formatted_value = match metric.unit {
                "%" => format!("{:.2} %", metric.value),
                "/h" => format!("{:.2} /h", metric.value),
                "" => format!("{:.0}", metric.value),
                _ => format!("{:.3}", metric.value),
            };
            let _ = writeln!(
                out,
                "{:<8} {:<31} {:>12} {:<16} {:<7} {:>6}  {}",
                suite.suite,
                metric.metric,
                formatted_value,
                metric.gate.as_deref().unwrap_or("-"),
                if metric.gate.is_none() {
                    "info"
                } else if metric.passed {
                    "ok"
                } else {
                    "FAIL"
                },
                metric.dataset_size,
                metric.detail.as_deref().unwrap_or("")
            );
        }
        for skip in &suite.skipped_metrics {
            let gate_text = gate(&skip.metric)
                .map(|spec| spec.unit.bound(spec.direction, spec.bound))
                .unwrap_or_else(|| "-".to_string());
            let _ = writeln!(
                out,
                "{:<8} {:<31} {:>12} {:<16} {:<7} {:>6}  {}",
                suite.suite,
                skip.metric,
                "-",
                gate_text,
                "skip",
                skip.dataset_size,
                skip.reason
            );
        }
    }
    out
}
