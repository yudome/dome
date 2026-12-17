use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use lupa_agent::Delegator;
use lupa_core::ids::AgentId;
use lupa_delegate::{
    ClaudeCodeHarness, ClaudeConfig, Event, Harness, OpencodeConfig, OpencodeHarness, Task,
    Visibility,
};

use crate::shared::Shared;

pub struct HarnessDelegator {
    shared: Arc<Shared>,
}

impl HarnessDelegator {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }
}

impl Delegator for HarnessDelegator {
    fn delegate(&self, task: &str, agent: AgentId, _window: u64, _color: u8) {
        let prompt = task.to_owned();
        let shared = self.shared.clone();
        let cwd = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let _ = thread::Builder::new()
            .name(format!("lupa-delegate-{}", agent.0))
            .spawn(move || {
                let mut harness: Box<dyn Harness> =
                    match OpencodeHarness::new(OpencodeConfig::default()) {
                        Ok(harness) => Box::new(harness),
                        Err(_) => Box::new(ClaudeCodeHarness::new(ClaudeConfig::default())),
                    };
                let mut specification = Task::new(prompt, cwd);
                specification.visibility = Visibility::Headless;
                if harness.start(&specification).is_err() {
                    return;
                }
                loop {
                    match harness.next_event(Duration::from_millis(100)) {
                        Ok(Some(Event::Text(_)))
                        | Ok(Some(Event::ToolUse { .. }))
                        | Ok(Some(Event::FileEdit { .. })) => {}
                        Ok(Some(Event::Done)) | Ok(Some(Event::Error(_))) => break,
                        Ok(None) => {
                            if shared.shutdown.is_set() {
                                let _ = harness.cancel();
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                if let Some(engine) = shared.engine() {
                    let _ = engine.speak("delegation finished");
                }
            });
    }
}
