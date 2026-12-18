use std::sync::OnceLock;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use lupa_hands::{Batch, Button, Point, Preset, resolve_socket_path};

use crate::hands::{
    self, Ev, Lupa, POINTER_BUTTON_LEFT, TARGET_CLASS, Target, ensure_pointer_over_target,
    focus_target, key_code_error, wait_target_window,
};
use crate::recorder::{Recorder, Stats};
use crate::runner::{Bench, DetailTable};

pub const SANDBOX_ENV: &str = "LUPA_BENCH_SANDBOX";
const SAMPLES: usize = 100;
const TEXT_SAMPLES: usize = 20;
const OP_TIMEOUT: Duration = Duration::from_millis(500);
const SEAT: &str = "lupa-1";

pub fn sandbox_guard(value: Option<&str>) -> Result<(), &'static str> {
    match value {
        Some("1") => Ok(()),
        _ => Err("needs sandbox (LUPA_BENCH_SANDBOX=1)"),
    }
}

#[derive(Clone, Debug, Default)]
struct OpTimings {
    click: Vec<f64>,
    key: Vec<f64>,
    motion: Vec<f64>,
    text: Vec<f64>,
}

impl OpTimings {
    fn record(&self, recorder: &mut Recorder) {
        for value in self.click.iter().chain(&self.key).chain(&self.motion) {
            recorder.record(*value);
        }
    }

    fn detail(&self, text: &str) -> DetailTable {
        let mut rows = Vec::new();
        for (label, samples, note) in [
            (
                "click",
                &self.click,
                "submit -> first target P_BUTTON press",
            ),
            ("key", &self.key, "submit -> first target K_KEY press"),
            (
                "move",
                &self.motion,
                "submit -> first target P_MOTION",
            ),
        ] {
            let stats = stats_of(samples);
            rows.push(vec![
                label.to_owned(),
                samples.len().to_string(),
                format!("{:.3} ms", stats.p50),
                format!("{:.3} ms", stats.p99),
                format!("{:.3} ms", stats.max),
                note.to_owned(),
            ]);
        }
        let stats = stats_of(&self.text);
        let chars_per_s = if stats.p50 > 0.0 {
            text.chars().count() as f64 / (stats.p50 / 1000.0)
        } else {
            0.0
        };
        rows.push(vec![
            "text100".to_owned(),
            self.text.len().to_string(),
            format!("{:.3} ms", stats.p50),
            format!("{:.3} ms", stats.p99),
            format!("{:.3} ms", stats.max),
            format!(
                "{} chars per op; {:.0} chars/s at p50; reported separately",
                text.chars().count(),
                chars_per_s
            ),
        ]);
        DetailTable {
            title: "input.op_to_event: submit -> first target event".into(),
            headers: vec![
                "op".into(),
                "samples".into(),
                "p50".into(),
                "p99".into(),
                "max".into(),
                "note".into(),
            ],
            rows,
            note: "Latency is Lupa::submit timestamp to the target.c CLOCK_MONOTONIC timestamp of the first event for one op. The gate covers click/key/move first events only; text100 is separate.".into(),
        }
    }
}

fn stats_of(samples: &[f64]) -> Stats {
    let mut recorder = Recorder::with_capacity(samples.len().max(1));
    for sample in samples {
        recorder.record(*sample);
    }
    recorder.stats()
}

fn event_ns(ev: &Ev) -> Option<u64> {
    match ev {
        Ev::Motion { ns, .. } | Ev::Button { ns, .. } | Ev::Key { ns, .. } => Some(*ns),
        _ => None,
    }
}

fn wait_first(
    target: &Target,
    timeout: Duration,
    mut pred: impl FnMut(&Ev) -> bool,
) -> Result<Ev, String> {
    let deadline = Instant::now() + timeout;
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err("timeout waiting for target event".into());
        };
        match target.rx.recv_timeout(remaining) {
            Ok(ev) if pred(&ev) => return Ok(ev),
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                return Err("timeout waiting for target event".into());
            }
        }
    }
}

fn latency_ms(event_ns: u64, started_ns: u64) -> f64 {
    event_ns.saturating_sub(started_ns) as f64 / 1e6
}

fn collect_text(
    target: &Target,
    expected_chars: usize,
    timeout: Duration,
) -> Result<(String, u64), String> {
    let deadline = Instant::now() + timeout;
    let mut text = String::new();
    let mut last_ns = 0u64;
    while text.chars().count() < expected_chars {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(format!(
                "text timeout ({}/{} chars)",
                text.chars().count(),
                expected_chars
            ));
        };
        match target.rx.recv_timeout(remaining) {
            Ok(Ev::Key { ns, seat, state: 1, text: piece, .. }) if seat == SEAT => {
                text.push_str(&piece);
                last_ns = last_ns.max(ns);
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                return Err(format!(
                    "text timeout ({}/{} chars)",
                    text.chars().count(),
                    expected_chars
                ));
            }
        }
    }
    Ok((text, last_ns))
}

fn measure() -> Result<OpTimings, String> {
    let target = Target::spawn(TARGET_CLASS, false)?;
    let win = wait_target_window()?;
    focus_target();
    ensure_pointer_over_target(&target, &win);
    let mut lupa = Lupa::connect(1)?;
    let center = Point::new((win.width * 0.5) as f32, (win.height * 0.5) as f32);
    let mut current = center;
    let mut timings = OpTimings::default();
    let click = Batch::new().click(Button::Left);
    for _ in 0..SAMPLES {
        target.drain();
        let (started, expected) = lupa.submit(win.address, &click, current)?;
        let ev = wait_first(&target, OP_TIMEOUT, |ev| {
            matches!(
                ev,
                Ev::Button { seat, button, state: 1, .. }
                    if seat.as_str() == SEAT && *button == POINTER_BUTTON_LEFT
            )
        })?;
        let ns = event_ns(&ev).ok_or("click event timestamp missing")?;
        timings.click.push(latency_ms(ns, started));
        lupa.wait_acks(expected, OP_TIMEOUT)?;
    }
    let key = Batch::new()
        .key("a")
        .map_err(key_code_error)?;
    for _ in 0..SAMPLES {
        target.drain();
        let (started, expected) = lupa.submit(win.address, &key, current)?;
        let ev = wait_first(&target, OP_TIMEOUT, |ev| {
            matches!(ev, Ev::Key { seat, state: 1, .. } if seat.as_str() == SEAT)
        })?;
        let ns = event_ns(&ev).ok_or("key event timestamp missing")?;
        timings.key.push(latency_ms(ns, started));
        lupa.wait_acks(expected, OP_TIMEOUT)?;
    }
    let destinations = [
        Point::new((win.width * 0.25) as f32, (win.height * 0.3) as f32),
        Point::new((win.width * 0.75) as f32, (win.height * 0.7) as f32),
    ];
    for index in 0..SAMPLES {
        let to = destinations[index % destinations.len()];
        let batch = Batch::new().move_to(to, Preset::Instant);
        target.drain();
        let (started, expected) = lupa.submit(win.address, &batch, current)?;
        let ev = wait_first(&target, OP_TIMEOUT, |ev| {
            matches!(ev, Ev::Motion { seat, .. } if seat.as_str() == SEAT)
        })?;
        let ns = event_ns(&ev).ok_or("motion event timestamp missing")?;
        timings.motion.push(latency_ms(ns, started));
        lupa.wait_acks(expected, OP_TIMEOUT)?;
        current = to;
    }
    let text = hands::ascii100();
    let batch = Batch::new().type_text(&text);
    let expected_chars = text.chars().count();
    for _ in 0..TEXT_SAMPLES {
        target.drain();
        let (started, expected) = lupa.submit(win.address, &batch, current)?;
        let (got, last_ns) = collect_text(&target, expected_chars, OP_TIMEOUT)?;
        if got.chars().count() != expected_chars {
            return Err(format!(
                "text mismatch: got {} chars, expected {}",
                got.chars().count(),
                expected_chars
            ));
        }
        timings.text.push(latency_ms(last_ns, started));
        lupa.wait_acks(expected, OP_TIMEOUT)?;
    }
    Ok(timings)
}

static RESULTS: OnceLock<Result<OpTimings, String>> = OnceLock::new();

fn results() -> &'static Result<OpTimings, String> {
    RESULTS.get_or_init(measure)
}

pub struct InputOpToEvent;

impl Bench for InputOpToEvent {
    fn id(&self) -> &'static str {
        "input.op_to_event"
    }

    fn skip_reason(&self) -> Option<String> {
        if let Err(reason) = sandbox_guard(std::env::var(SANDBOX_ENV).ok().as_deref()) {
            return Some(reason.into());
        }
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
            .filter(|value| !value.is_empty())
            .is_none()
        {
            return Some("HYPRLAND_INSTANCE_SIGNATURE not set".into());
        }
        match resolve_socket_path() {
            Ok(_) => None,
            Err(error) => Some(format!("plugin socket missing: {error}")),
        }
    }

    fn run(&self, recorder: &mut Recorder) {
        if let Ok(timings) = results() {
            timings.record(recorder);
        }
    }

    fn run_checked(&self, recorder: &mut Recorder) -> Result<(), String> {
        let timings = results().as_ref().map_err(Clone::clone)?;
        timings.record(recorder);
        Ok(())
    }

    fn details(&self) -> Option<DetailTable> {
        match results() {
            Ok(timings) => Some(timings.detail(&hands::ascii100())),
            Err(error) => Some(DetailTable {
                title: "input.op_to_event".into(),
                headers: vec!["error".into()],
                rows: vec![vec![error.clone()]],
                note: "input.op_to_event did not produce samples".into(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_guard_requires_flag() {
        assert!(sandbox_guard(Some("1")).is_ok());
        assert_eq!(
            sandbox_guard(None),
            Err("needs sandbox (LUPA_BENCH_SANDBOX=1)")
        );
        assert!(sandbox_guard(Some("0")).is_err());
        assert!(sandbox_guard(Some("true")).is_err());
        assert!(sandbox_guard(Some("")).is_err());
    }

    #[test]
    fn latency_subtracts_submit_timestamp() {
        assert!((latency_ms(1_500_000, 1_000_000) - 0.5).abs() < 1e-9);
        assert_eq!(latency_ms(500, 1_000), 0.0);
    }
}
