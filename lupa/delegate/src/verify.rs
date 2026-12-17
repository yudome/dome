use crate::{BudgetKind, Event, Harness, HarnessError, Task, Usage};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Criteria(pub Vec<String>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemResult {
    pub item: String,
    pub passed: bool,
    pub detail: Option<String>,
}

pub struct VerifyContext<'a> {
    pub task: &'a Task,
    pub output: &'a str,
}

pub trait Verifier: Send {
    fn verify(
        &mut self,
        criteria: &Criteria,
        ctx: &VerifyContext<'_>,
    ) -> Result<Vec<ItemResult>, String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopReason {
    Passed,
    Cancelled,
    BudgetExceeded(BudgetKind),
    HarnessError(String),
    VerifierError(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifySummary {
    pub passed: bool,
    pub results: Vec<ItemResult>,
    pub iterations: u32,
    pub usage: Usage,
    pub reason: StopReason,
    pub voice_summary: String,
}

#[derive(Clone, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

pub fn verify_loop(
    harness: &mut dyn Harness,
    verifier: &mut dyn Verifier,
    task: &Task,
    criteria: &Criteria,
    cancel: &CancelToken,
) -> VerifySummary {
    let mut results: Vec<ItemResult> = Vec::new();
    let mut iterations = 0u32;
    let mut output = String::new();

    if cancel.is_cancelled() {
        let _ = harness.cancel();
        return finish(
            harness,
            results,
            iterations,
            StopReason::Cancelled,
        );
    }

    if let Err(e) = harness.start(task) {
        return finish(
            harness,
            results,
            iterations,
            reason_from_error(e),
        );
    }

    loop {
        loop {
            if cancel.is_cancelled() {
                let _ = harness.cancel();
                return finish(harness, results, iterations, StopReason::Cancelled);
            }
            match harness.next_event(POLL) {
                Ok(Some(Event::Text(text))) => output.push_str(&text),
                Ok(Some(Event::ToolUse { .. })) | Ok(Some(Event::FileEdit { .. })) => {}
                Ok(Some(Event::Error(message))) => {
                    return finish(
                        harness,
                        results,
                        iterations,
                        StopReason::HarnessError(message),
                    );
                }
                Ok(Some(Event::Done)) => {
                    iterations = iterations.saturating_add(1);
                    break;
                }
                Ok(None) => continue,
                Err(e) => {
                    return finish(
                        harness,
                        results,
                        iterations,
                        reason_from_error(e),
                    );
                }
            }
        }

        if cancel.is_cancelled() {
            let _ = harness.cancel();
            return finish(harness, results, iterations, StopReason::Cancelled);
        }

        let raw = match verifier.verify(
            criteria,
            &VerifyContext {
                task,
                output: &output,
            },
        ) {
            Ok(raw) => raw,
            Err(e) => {
                return finish(
                    harness,
                    results,
                    iterations,
                    StopReason::VerifierError(e),
                );
            }
        };
        results = normalize(criteria, raw);
        if cancel.is_cancelled() {
            let _ = harness.cancel();
            return finish(harness, results, iterations, StopReason::Cancelled);
        }
        if results.iter().all(|r| r.passed) {
            return finish(harness, results, iterations, StopReason::Passed);
        }

        let follow_up = follow_up_message(&results);
        if let Err(e) = harness.send(&follow_up) {
            return finish(
                harness,
                results,
                iterations,
                reason_from_error(e),
            );
        }
    }
}

fn reason_from_error(error: HarnessError) -> StopReason {
    match error {
        HarnessError::BudgetExceeded(kind) => StopReason::BudgetExceeded(kind),
        other => StopReason::HarnessError(other.to_string()),
    }
}

fn normalize(criteria: &Criteria, raw: Vec<ItemResult>) -> Vec<ItemResult> {
    criteria
        .0
        .iter()
        .map(|item| {
            raw.iter()
                .find(|result| result.item == *item)
                .cloned()
                .unwrap_or_else(|| ItemResult {
                    item: item.clone(),
                    passed: false,
                    detail: Some("not checked".to_string()),
                })
        })
        .collect()
}

fn follow_up_message(results: &[ItemResult]) -> String {
    let mut message =
        String::from("These acceptance criteria are still failing. Fix them:\n");
    for result in results.iter().filter(|r| !r.passed) {
        message.push_str("- ");
        message.push_str(&result.item);
        if let Some(detail) = &result.detail {
            message.push_str(" (");
            message.push_str(detail);
            message.push(')');
        }
        message.push('\n');
    }
    message
}

fn finish(
    harness: &dyn Harness,
    results: Vec<ItemResult>,
    iterations: u32,
    reason: StopReason,
) -> VerifySummary {
    let passed = matches!(reason, StopReason::Passed);
    let total = results.len();
    let passed_count = results.iter().filter(|r| r.passed).count();
    let failing: Vec<&str> = results
        .iter()
        .filter(|r| !r.passed)
        .map(|r| r.item.as_str())
        .collect();
    let mut voice_summary = match &reason {
        StopReason::Passed => format!(
            "Done. {passed_count} of {total} checks passed in {iterations} turns."
        ),
        StopReason::Cancelled => {
            format!("Cancelled after {iterations} turns. {passed_count} of {total} checks passed.")
        }
        StopReason::BudgetExceeded(kind) => format!(
            "Stopped: {kind} budget reached after {iterations} turns. {passed_count} of {total} checks passed."
        ),
        StopReason::HarnessError(error) => format!(
            "Stopped by harness error: {error}. {passed_count} of {total} checks passed."
        ),
        StopReason::VerifierError(error) => format!("Stopped by verifier error: {error}."),
    };
    if !failing.is_empty() && !passed {
        voice_summary.push_str(" Still failing: ");
        voice_summary.push_str(&failing.join(", "));
        voice_summary.push('.');
    }
    VerifySummary {
        passed,
        results,
        iterations,
        usage: harness.usage(),
        reason,
        voice_summary,
    }
}
