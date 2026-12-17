use std::any::Any;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lupa_app::brain::{FallbackBackend, LocalActive, LocalLauncher};
use lupa_mind::{Backend, Error as MindError, Request, Token, Usage};

struct ScriptBackend {
    calls: Arc<AtomicUsize>,
    output: &'static str,
    fail: Option<fn() -> MindError>,
}

impl Backend for ScriptBackend {
    fn complete(
        &self,
        request: &Request,
        sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if request.cancel.is_cancelled() {
            return Err(MindError::Cancelled);
        }
        if let Some(fail) = self.fail {
            return Err(fail());
        }
        sink(Token(self.output.to_owned()));
        Ok(Usage {
            input_tokens: 1,
            output_tokens: 1,
        })
    }
}

struct ActiveGuard {
    active: Arc<AtomicUsize>,
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::Relaxed);
    }
}

struct FakeLauncher {
    starts: Arc<AtomicUsize>,
    active: Arc<AtomicUsize>,
    local_calls: Arc<AtomicUsize>,
}

impl LocalLauncher for FakeLauncher {
    fn start(&self) -> Result<LocalActive, MindError> {
        self.starts.fetch_add(1, Ordering::Relaxed);
        self.active.fetch_add(1, Ordering::Relaxed);
        Ok(LocalActive {
            backend: Arc::new(ScriptBackend {
                calls: self.local_calls.clone(),
                output: "local",
                fail: None,
            }),
            guard: Some(Box::new(ActiveGuard {
                active: self.active.clone(),
            }) as Box<dyn Any + Send>),
        })
    }
}

fn wait_until(mut predicate: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if predicate() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::yield_now();
    }
}

fn run(backend: &FallbackBackend) -> Result<String, MindError> {
    let request = Request {
        messages: vec![lupa_mind::Message::user("hi")],
        ..Default::default()
    };
    let mut output = String::new();
    let result = backend.complete(&request, &mut |Token(text)| output.push_str(&text));
    result.map(|_| output)
}

#[test]
fn quota_error_falls_back_to_lazy_local_and_idles_out() {
    let primary_calls = Arc::new(AtomicUsize::new(0));
    let starts = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let local_calls = Arc::new(AtomicUsize::new(0));
    let primary: Arc<dyn Backend + Send + Sync> = Arc::new(ScriptBackend {
        calls: primary_calls.clone(),
        output: "remote",
        fail: Some(|| MindError::Status(429, "quota exceeded".to_owned())),
    });
    let launcher = Arc::new(FakeLauncher {
        starts: starts.clone(),
        active: active.clone(),
        local_calls: local_calls.clone(),
    });
    let backend = FallbackBackend::new(
        Some(primary),
        false,
        launcher,
        Duration::from_millis(80),
        std::env::temp_dir(),
    );
    assert_eq!(run(&backend).unwrap(), "local");
    assert_eq!(primary_calls.load(Ordering::Relaxed), 1);
    assert_eq!(starts.load(Ordering::Relaxed), 1);
    assert_eq!(active.load(Ordering::Relaxed), 1);
    assert_eq!(local_calls.load(Ordering::Relaxed), 1);
    assert!(wait_until(
        || active.load(Ordering::Relaxed) == 0,
        Duration::from_secs(2)
    ));
    assert_eq!(run(&backend).unwrap(), "local");
    assert_eq!(primary_calls.load(Ordering::Relaxed), 1);
    assert_eq!(starts.load(Ordering::Relaxed), 2);
    assert_eq!(active.load(Ordering::Relaxed), 1);
}

#[test]
fn force_local_skips_primary_and_missing_primary_uses_local() {
    let primary_calls = Arc::new(AtomicUsize::new(0));
    let starts = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let local_calls = Arc::new(AtomicUsize::new(0));
    let primary: Arc<dyn Backend + Send + Sync> = Arc::new(ScriptBackend {
        calls: primary_calls.clone(),
        output: "remote",
        fail: None,
    });
    let launcher = Arc::new(FakeLauncher {
        starts: starts.clone(),
        active: active.clone(),
        local_calls: local_calls.clone(),
    });
    let backend = FallbackBackend::new(
        Some(primary),
        true,
        launcher.clone(),
        Duration::from_secs(60),
        std::env::temp_dir(),
    );
    assert_eq!(run(&backend).unwrap(), "local");
    assert_eq!(primary_calls.load(Ordering::Relaxed), 0);
    assert_eq!(starts.load(Ordering::Relaxed), 1);
    drop(backend);

    let discovered_none = FallbackBackend::new(
        None,
        false,
        launcher,
        Duration::from_secs(60),
        std::env::temp_dir(),
    );
    assert_eq!(run(&discovered_none).unwrap(), "local");
    assert_eq!(starts.load(Ordering::Relaxed), 2);
}

#[test]
fn protocol_error_does_not_fall_back_and_cancel_skips_local() {
    let primary_calls = Arc::new(AtomicUsize::new(0));
    let starts = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let local_calls = Arc::new(AtomicUsize::new(0));
    let primary: Arc<dyn Backend + Send + Sync> = Arc::new(ScriptBackend {
        calls: primary_calls.clone(),
        output: "remote",
        fail: Some(|| MindError::Json("bad response".to_owned())),
    });
    let launcher = Arc::new(FakeLauncher {
        starts: starts.clone(),
        active,
        local_calls,
    });
    let backend = FallbackBackend::new(
        Some(primary),
        false,
        launcher,
        Duration::from_secs(60),
        std::env::temp_dir(),
    );
    assert!(matches!(run(&backend), Err(MindError::Json(_))));
    assert_eq!(starts.load(Ordering::Relaxed), 0);
    let request = Request {
        cancel: lupa_mind::CancelToken::new(),
        ..Default::default()
    };
    request.cancel.cancel();
    assert_eq!(backend.complete(&request, &mut |_| {}), Err(MindError::Cancelled));
    assert_eq!(starts.load(Ordering::Relaxed), 0);
}
