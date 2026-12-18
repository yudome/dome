use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use lupa_agent::{Orchestrator, Plan, WorkerPlan};
use lupa_mind::{Action, Backend, Error as MindError, Request, Token, Usage};

struct PendingDirect {
    marker: String,
    action: Option<String>,
}

pub struct DirectActions {
    entries: Mutex<Vec<PendingDirect>>,
    next: AtomicU64,
}

impl Default for DirectActions {
    fn default() -> Self {
        Self::new()
    }
}

impl DirectActions {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
            next: AtomicU64::new(1),
        }
    }

    pub fn submit(
        &self,
        orchestrator: &Orchestrator,
        action: String,
        window: u64,
        request: &str,
    ) {
        let marker = format!(
            "omni-action-{}",
            self.next.fetch_add(1, Ordering::Relaxed)
        );
        {
            let mut entries = self.entries.lock().unwrap();
            if entries.len() >= 32 {
                entries.retain(|entry| entry.action.is_some());
            }
            entries.push(PendingDirect {
                marker: marker.clone(),
                action: Some(action),
            });
        }
        orchestrator.start_plan(Plan {
            workers: vec![WorkerPlan {
                request: format!("{marker} {request}"),
                window,
            }],
        });
    }

    fn response_for(&self, request: &Request) -> Option<String> {
        let mut entries = self.entries.lock().unwrap();
        let index = entries.iter().position(|entry| {
            request
                .messages
                .iter()
                .any(|message| message.content.contains(&entry.marker))
        })?;
        if let Some(action) = entries[index].action.take() {
            return Some(action);
        }
        entries.remove(index);
        Some("done".to_owned())
    }
}

pub struct DirectActionBackend {
    inner: Arc<dyn Backend + Send + Sync>,
    direct: Arc<DirectActions>,
    say: Arc<dyn Fn(&str) + Send + Sync>,
}

impl DirectActionBackend {
    pub fn new(
        inner: Arc<dyn Backend + Send + Sync>,
        direct: Arc<DirectActions>,
        say: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> Self {
        Self {
            inner,
            direct,
            say,
        }
    }

    fn say_action(&self, output: &str) {
        if let Ok(Action::Say { text }) = Action::parse(output)
            && !text.trim().is_empty()
        {
            (self.say)(&text);
        }
    }
}

impl Backend for DirectActionBackend {
    fn complete(
        &self,
        request: &Request,
        sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        if std::env::var_os("LUPA_DUMP_REQUEST").is_some() {
            let mut text = format!(
                "image={} bytes={}\nsystem={}\n",
                request.image.is_some(),
                request.image.as_ref().map_or(0, |image| image.data.len()),
                request.system
            );
            for message in &request.messages {
                text.push_str(&message.content);
                text.push('\n');
            }
            let _ = std::fs::write("/tmp/lupa-request.txt", text);
        }
        if let Some(response) = self.direct.response_for(request) {
            if !request.cancel.is_cancelled() {
                self.say_action(&response);
            }
            sink(Token(response));
            return Ok(Usage {
                input_tokens: 0,
                output_tokens: 0,
                cached_tokens: 0,
            });
        }
        if request.system == lupa_agent::PLAN_SYSTEM_PROMPT {
            return self.inner.complete(request, sink);
        }
        let mut output = String::new();
        let result = self.inner.complete(request, &mut |Token(chunk)| {
            output.push_str(&chunk);
            sink(Token(chunk));
        });
        if result.is_ok() && !request.cancel.is_cancelled() {
            self.say_action(&output);
        }
        result
    }

    fn accepts_images(&self) -> bool {
        self.inner.accepts_images()
    }

    fn end_session(&self) {
        self.inner.end_session();
    }
}
