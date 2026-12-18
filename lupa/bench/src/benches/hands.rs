use lupa_hands::resolve_socket_path;

use crate::benches::input::{SANDBOX_ENV, sandbox_guard};
use crate::hands::{clicks_results, wpm_results};
use crate::recorder::Recorder;
use crate::runner::{Bench, DetailTable};

fn skip_reason() -> Option<String> {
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

pub struct HandsWpm;

impl Bench for HandsWpm {
    fn id(&self) -> &'static str {
        "hands.wpm"
    }

    fn skip_reason(&self) -> Option<String> {
        skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(wpm_results().lupa_max_wpm());
    }

    fn details(&self) -> Option<DetailTable> {
        Some(wpm_results().detail())
    }
}

pub struct HandsWpmAccuracy;

impl Bench for HandsWpmAccuracy {
    fn id(&self) -> &'static str {
        "hands.wpm.accuracy"
    }

    fn skip_reason(&self) -> Option<String> {
        skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(wpm_results().lupa_min_accuracy());
    }
}

pub struct HandsClicksPerMin;

impl Bench for HandsClicksPerMin {
    fn id(&self) -> &'static str {
        "hands.clicks_per_min"
    }

    fn skip_reason(&self) -> Option<String> {
        skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(clicks_results().lupa_max_clicks());
    }

    fn details(&self) -> Option<DetailTable> {
        Some(clicks_results().detail())
    }
}

pub struct HandsClicksAccuracy;

impl Bench for HandsClicksAccuracy {
    fn id(&self) -> &'static str {
        "hands.clicks_per_min.accuracy"
    }

    fn skip_reason(&self) -> Option<String> {
        skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(clicks_results().lupa_min_accuracy());
    }
}
