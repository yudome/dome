use lupa_delegate::{
    verify_loop, Budget, BudgetKind, CancelToken, Criteria, Event, Harness, HarnessError,
    ItemResult, StopReason, Task, Usage, Verifier, VerifyContext,
};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

struct FakeHarness {
    budget: Budget,
    started_at: Instant,
    turns: u32,
    tokens: u64,
    pending: VecDeque<Event>,
    follow_ups: Vec<String>,
    cancelled: bool,
    started: bool,
}

impl FakeHarness {
    fn new() -> Self {
        Self {
            budget: Budget::default(),
            started_at: Instant::now(),
            turns: 0,
            tokens: 0,
            pending: VecDeque::new(),
            follow_ups: Vec::new(),
            cancelled: false,
            started: false,
        }
    }

    fn check_before_turn(&self) -> Result<(), BudgetKind> {
        if self.turns > self.budget.max_turns {
            return Err(BudgetKind::Turns);
        }
        if self.tokens > self.budget.max_tokens {
            return Err(BudgetKind::Tokens);
        }
        if self.started_at.elapsed() > self.budget.max_wall_time {
            return Err(BudgetKind::WallTime);
        }
        if self.turns >= self.budget.max_turns {
            return Err(BudgetKind::Turns);
        }
        Ok(())
    }

    fn begin_turn(&mut self) {
        self.turns = self.turns.saturating_add(1);
        self.tokens = self.tokens.saturating_add(10);
        self.pending.push_back(Event::Text(format!("turn {}", self.turns)));
        self.pending.push_back(Event::Done);
    }
}

impl Harness for FakeHarness {
    fn start(&mut self, task: &Task) -> Result<(), HarnessError> {
        if self.started {
            return Err(HarnessError::InvalidConfig("already started".into()));
        }
        self.started = true;
        self.budget = task.budget.clone();
        self.started_at = Instant::now();
        self.check_before_turn()
            .map_err(HarnessError::BudgetExceeded)?;
        self.begin_turn();
        Ok(())
    }

    fn next_event(&mut self, _timeout: Duration) -> Result<Option<Event>, HarnessError> {
        Ok(self.pending.pop_front())
    }

    fn send(&mut self, message: &str) -> Result<(), HarnessError> {
        self.check_before_turn()
            .map_err(HarnessError::BudgetExceeded)?;
        self.follow_ups.push(message.to_string());
        self.begin_turn();
        Ok(())
    }

    fn cancel(&mut self) -> Result<(), HarnessError> {
        self.cancelled = true;
        self.pending.clear();
        Ok(())
    }

    fn usage(&self) -> Usage {
        Usage {
            turns: self.turns,
            tokens: self.tokens,
        }
    }
}

struct FakeVerifier {
    calls: u32,
    fail_second_until_call: u32,
    fail_all: bool,
    cancel_on_call: Option<u32>,
    token: Option<CancelToken>,
}

impl FakeVerifier {
    fn passing() -> Self {
        Self {
            calls: 0,
            fail_second_until_call: 0,
            fail_all: false,
            cancel_on_call: None,
            token: None,
        }
    }
}

impl Verifier for FakeVerifier {
    fn verify(
        &mut self,
        criteria: &Criteria,
        _ctx: &VerifyContext<'_>,
    ) -> Result<Vec<ItemResult>, String> {
        self.calls += 1;
        if let (Some(at), Some(token)) = (self.cancel_on_call, &self.token)
            && self.calls == at
        {
            token.cancel();
        }
        Ok(criteria
            .0
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let passed = if self.fail_all {
                    false
                } else {
                    !(index == 1 && self.calls < self.fail_second_until_call)
                };
                ItemResult {
                    item: item.clone(),
                    passed,
                    detail: if passed {
                        None
                    } else {
                        Some("failed".to_string())
                    },
                }
            })
            .collect())
    }
}

fn criteria(items: &[&str]) -> Criteria {
    Criteria(items.iter().map(|item| item.to_string()).collect())
}

#[test]
fn verify_loop_passes_on_first_turn() {
    let mut harness = FakeHarness::new();
    let mut verifier = FakeVerifier::passing();
    let task = Task::new("build it", "/tmp");
    let cancel = CancelToken::new();
    let summary = verify_loop(
        &mut harness,
        &mut verifier,
        &task,
        &criteria(&["file exists", "tests pass"]),
        &cancel,
    );
    assert!(summary.passed);
    assert_eq!(summary.reason, StopReason::Passed);
    assert_eq!(summary.iterations, 1);
    assert_eq!(summary.results.len(), 2);
    assert!(summary.results.iter().all(|r| r.passed));
    assert_eq!(summary.usage, Usage { turns: 1, tokens: 10 });
    assert!(harness.follow_ups.is_empty());
    assert!(summary.voice_summary.contains("Done"));
}

#[test]
fn verify_loop_feeds_back_failing_items_and_passes() {
    let mut harness = FakeHarness::new();
    let mut verifier = FakeVerifier {
        fail_second_until_call: 2,
        ..FakeVerifier::passing()
    };
    let task = Task::new("build it", "/tmp");
    let cancel = CancelToken::new();
    let summary = verify_loop(
        &mut harness,
        &mut verifier,
        &task,
        &criteria(&["file exists", "tests pass"]),
        &cancel,
    );
    assert!(summary.passed);
    assert_eq!(summary.reason, StopReason::Passed);
    assert_eq!(summary.iterations, 2);
    assert!(summary.results.iter().all(|r| r.passed));
    assert_eq!(summary.usage, Usage { turns: 2, tokens: 20 });
    assert_eq!(harness.follow_ups.len(), 1);
    assert!(harness.follow_ups[0].contains("tests pass"));
    assert!(!harness.follow_ups[0].contains("file exists"));
    assert_eq!(harness.turns, 2);
}

#[test]
fn verify_loop_stops_on_budget_exhaustion() {
    let mut harness = FakeHarness::new();
    let mut verifier = FakeVerifier {
        fail_all: true,
        ..FakeVerifier::passing()
    };
    let mut task = Task::new("build it", "/tmp");
    task.budget = Budget {
        max_turns: 2,
        max_tokens: 1_000,
        max_wall_time: Duration::from_secs(60),
    };
    let cancel = CancelToken::new();
    let summary = verify_loop(
        &mut harness,
        &mut verifier,
        &task,
        &criteria(&["never passes"]),
        &cancel,
    );
    assert!(!summary.passed);
    assert_eq!(summary.reason, StopReason::BudgetExceeded(BudgetKind::Turns));
    assert_eq!(summary.iterations, 2);
    assert_eq!(summary.usage, Usage { turns: 2, tokens: 20 });
    assert_eq!(harness.follow_ups.len(), 1);
    assert!(summary.voice_summary.contains("budget"));
    assert!(!summary.results[0].passed);
}

#[test]
fn verify_loop_cancels_running_harness() {
    let token = CancelToken::new();
    let mut harness = FakeHarness::new();
    let mut verifier = FakeVerifier {
        cancel_on_call: Some(1),
        token: Some(token.clone()),
        ..FakeVerifier::passing()
    };
    let task = Task::new("build it", "/tmp");
    let summary = verify_loop(
        &mut harness,
        &mut verifier,
        &task,
        &criteria(&["anything"]),
        &token,
    );
    assert!(!summary.passed);
    assert_eq!(summary.reason, StopReason::Cancelled);
    assert!(harness.cancelled);
    assert_eq!(summary.iterations, 1);
    assert!(summary.voice_summary.contains("Cancelled"));
    assert!(harness.follow_ups.is_empty());
}
