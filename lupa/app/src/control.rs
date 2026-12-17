use std::sync::Arc;

use lupa_agent::Orchestrator;
use lupa_core::ids::ElementId;
use lupa_hands::Batch;
use lupa_mcp::{
    Ack, AgentHandle, Control, ControlError, Elements, WaitCondition, WaitOutcome, WindowInfo,
};

use crate::shared::Shared;

#[derive(Clone)]
pub struct ControlImpl {
    shared: Arc<Shared>,
    orchestrator: Arc<Orchestrator>,
}

impl ControlImpl {
    pub fn new(shared: Arc<Shared>, orchestrator: Arc<Orchestrator>) -> Self {
        Self {
            shared,
            orchestrator,
        }
    }
}

impl Control for ControlImpl {
    fn register_agent(&self, name: &str) -> AgentHandle {
        self.shared.register_external(&self.orchestrator, name)
    }

    fn release_agent(&self, agent: AgentHandle) {
        self.shared.release_external(&self.orchestrator, agent);
    }

    fn submit(&self, agent: AgentHandle, batch: Batch, window: u64) -> Result<Ack, ControlError> {
        self.shared.submit_batch(agent, batch, window)
    }

    fn elements(&self, window: u64) -> Result<Elements, ControlError> {
        Ok(self.shared.elements_for(window))
    }

    fn find(&self, window: u64, query: &str) -> Result<Vec<ElementId>, ControlError> {
        Ok(self.shared.find_in(window, query))
    }

    fn wait_for(
        &self,
        window: u64,
        condition: WaitCondition,
        timeout_ms: u32,
    ) -> Result<WaitOutcome, ControlError> {
        Ok(self.shared.wait_condition(window, condition, timeout_ms))
    }

    fn windows(&self) -> Vec<WindowInfo> {
        self.shared.windows_info()
    }

    fn say(&self, text: &str) -> Result<(), ControlError> {
        match self.shared.engine() {
            Some(engine) => engine.speak(text).map_err(ControlError::new),
            None => Err(ControlError::new("engine unavailable")),
        }
    }

    fn stop(&self, agent: AgentHandle) -> Result<(), ControlError> {
        self.shared.stop_external(agent);
        Ok(())
    }
}
