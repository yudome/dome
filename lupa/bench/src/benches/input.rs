use std::time::{Duration, Instant};

use lupa_core::ids::AgentId;
use lupa_hands::{Batch, Button, Point, PluginClient, Preset, fb, resolve_socket_path};

use crate::recorder::Recorder;
use crate::runner::Bench;

pub const SANDBOX_ENV: &str = "LUPA_BENCH_SANDBOX";
const ITERATIONS: usize = 100;
const ACK_TIMEOUT: Duration = Duration::from_millis(500);

pub fn sandbox_guard(value: Option<&str>) -> Result<(), &'static str> {
    match value {
        Some("1") => Ok(()),
        _ => Err("needs sandbox (LUPA_BENCH_SANDBOX=1)"),
    }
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
        if sandbox_guard(std::env::var(SANDBOX_ENV).ok().as_deref()).is_err() {
            return;
        }
        let Ok(mut client) = PluginClient::connect(AgentId(7), 0x7c1f, Duration::from_secs(2))
        else {
            return;
        };
        let window = std::env::var("LUPA_BENCH_WINDOW")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let batch = Batch::new()
            .move_to(Point::new(320.0, 180.0), Preset::Instant)
            .click(Button::Left);
        let mut ops = Vec::new();
        batch.encode(AgentId(7), window, &mut ops);
        let expected_acks = ops.len();
        for _ in 0..ITERATIONS {
            let started = Instant::now();
            if client.submit(&batch, window, Point::new(320.0, 180.0)).is_err() {
                return;
            }
            let deadline = started + ACK_TIMEOUT;
            let mut acks = 0;
            loop {
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    return;
                };
                match client.wait_feedback(remaining) {
                    Ok(Some(feedback)) if feedback.kind == fb::ACK => {
                        acks += 1;
                        if acks == expected_acks {
                            recorder.record(started.elapsed().as_secs_f64() * 1e3);
                            break;
                        }
                    }
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => return,
                }
            }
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
}
