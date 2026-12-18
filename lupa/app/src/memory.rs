use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use lupa_memory::{
    Embedder, Extracted, ExtractedKind, Extractor, ListFilter, Memory, MemoryItem, MemoryRecord,
    TaskText, default_embedder, format_prompt,
};
use lupa_mind::{Backend, Grammar, Message, Request, Token};
use serde_json::{Value, json};

use crate::shared::Shared;

pub const RETRIEVE_K: usize = 5;
pub const PROMPT_BUDGET: usize = 400;
pub const MAX_EXTRACT_ITEMS: usize = 12;
pub const RECENT_ITEMS: usize = 50;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

const EXTRACT_SYSTEM_PROMPT: &str = "Extract durable facts and preferences from the finished task. Reply with only a JSON array of at most 12 objects like {\"kind\":\"fact\",\"text\":\"...\"} or {\"kind\":\"preference\",\"text\":\"...\"}. Each text must be one short standalone sentence. Do not quote the task text.";

const EXTRACT_GRAMMAR: &str = r#"root ::= "[" ws items ws "]"
items ::= item (ws "," ws item)*
item ::= "{" ws "\"kind\"" ws ":" ws kind ws "," ws "\"text\"" ws ":" ws string ws "}"
kind ::= "\"fact\"" | "\"preference\"" | "\"note\""
string ::= "\"" char* "\""
char ::= [^"\\\x00-\x1F] | "\\" ["\\nrt]
ws ::= (" " | "\n" | "\t")*
"#;

struct Store {
    memory: Arc<Memory>,
    embedder: Arc<dyn Embedder + Send + Sync>,
}

type Logger = Arc<dyn Fn(&str) + Send + Sync>;

pub struct MemoryService {
    shared: Weak<Shared>,
    log: Logger,
    backend: Arc<dyn Backend + Send + Sync>,
    timeout: Duration,
    store: Option<Store>,
    paused: Arc<AtomicBool>,
}

impl MemoryService {
    pub fn open(
        shared: &Arc<Shared>,
        backend: Arc<dyn Backend + Send + Sync>,
        path: Option<PathBuf>,
        embedder: Option<Arc<dyn Embedder + Send + Sync>>,
        timeout: Duration,
    ) -> Arc<Self> {
        let weak = Arc::downgrade(shared);
        let log_weak = weak.clone();
        Self::build(
            weak,
            Arc::new(move |message: &str| {
                if let Some(shared) = log_weak.upgrade() {
                    shared.log_app(message);
                }
            }),
            backend,
            path,
            embedder,
            timeout,
        )
    }

    fn build(
        shared: Weak<Shared>,
        log: Logger,
        backend: Arc<dyn Backend + Send + Sync>,
        path: Option<PathBuf>,
        embedder: Option<Arc<dyn Embedder + Send + Sync>>,
        timeout: Duration,
    ) -> Arc<Self> {
        let path = path.unwrap_or_else(lupa_core::paths::memory);
        let embedder = embedder.unwrap_or_else(|| Arc::from(default_embedder()));
        let (store, paused) = match Memory::open(&path, embedder.dim()) {
            Ok(memory) => {
                let paused = memory.learning_paused();
                (
                    Some(Store {
                        memory: Arc::new(memory),
                        embedder,
                    }),
                    paused,
                )
            }
            Err(error) => {
                log(&format!(
                    "memory: open {} failed: {error}",
                    path.display()
                ));
                (None, false)
            }
        };
        Arc::new(Self {
            shared,
            log,
            backend,
            timeout,
            store,
            paused: Arc::new(AtomicBool::new(paused)),
        })
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn count(&self) -> usize {
        self.store.as_ref().map_or(0, |store| store.memory.count())
    }

    pub fn list(&self) -> Vec<MemoryRecord> {
        let Some(store) = &self.store else {
            return Vec::new();
        };
        match store.memory.list(&ListFilter {
            limit: 0,
            ..Default::default()
        }) {
            Ok(records) => records,
            Err(error) => {
                self.log(&format!("memory list: {error}"));
                Vec::new()
            }
        }
    }

    pub fn items(&self, limit: usize) -> Vec<MemoryItem> {
        let Some(store) = &self.store else {
            return Vec::new();
        };
        match store.memory.recent(limit) {
            Ok(items) => items,
            Err(error) => {
                self.log(&format!("memory recent: {error}"));
                Vec::new()
            }
        }
    }

    pub fn items_json(&self) -> Vec<Value> {
        self.items(RECENT_ITEMS)
            .into_iter()
            .map(item_json)
            .collect()
    }

    pub fn forget(&self, id: u64) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        match store.memory.forget(id) {
            Ok(()) => {
                self.log(&format!("memory forget: {id}"));
                self.refresh_state();
                true
            }
            Err(error) => {
                self.log(&format!("memory forget {id}: {error}"));
                false
            }
        }
    }

    pub fn forget_all(&self) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        match store.memory.forget_all() {
            Ok(()) => {
                let paused = store.memory.learning_paused();
                self.paused.store(paused, Ordering::Release);
                self.log("memory forget_all");
                self.refresh_state();
                true
            }
            Err(error) => {
                self.log(&format!("memory forget_all: {error}"));
                false
            }
        }
    }

    pub fn pause(&self) -> bool {
        self.set_paused(true)
    }

    pub fn resume(&self) -> bool {
        self.set_paused(false)
    }

    fn set_paused(&self, paused: bool) -> bool {
        if let Some(store) = &self.store
            && let Err(error) = store.memory.set_learning_paused(paused)
        {
            self.log(&format!("memory pause={paused}: {error}"));
            return false;
        }
        self.paused.store(paused, Ordering::Release);
        self.refresh_state();
        true
    }

    pub fn export(&self, path: &Path) -> usize {
        let Some(store) = &self.store else {
            return 0;
        };
        match store.memory.export_md(path, false) {
            Ok(count) => {
                self.log(&format!("memory export {}: {count}", path.display()));
                count
            }
            Err(error) => {
                self.log(&format!("memory export {}: {error}", path.display()));
                0
            }
        }
    }

    pub fn refresh_state(&self) {
        if let Some(shared) = self.shared.upgrade() {
            let count = self.count();
            let paused = self.paused();
            let items = self.items_json();
            shared.update_state(|state| {
                state.memory_count = count;
                state.memory_paused = paused;
                state.memory_items = items;
            });
        }
    }

    fn log(&self, message: &str) {
        (self.log)(message);
    }

    pub fn retrieve_block(&self, request: &str) -> String {
        let query = request.trim();
        if query.is_empty() {
            return String::new();
        }
        let Some(store) = &self.store else {
            return String::new();
        };
        match store.memory.retrieve(
            query,
            store.embedder.as_ref(),
            RETRIEVE_K,
            &lupa_memory::RetrieveOpts::default(),
        ) {
            Ok(hits) => format_prompt(&hits, PROMPT_BUDGET),
            Err(error) => {
                self.log(&format!("memory retrieve: {error}"));
                String::new()
            }
        }
    }

    pub fn finished(&self, request: &str, outcome: &str) {
        if self.paused() {
            return;
        }
        let Some(store) = &self.store else {
            return;
        };
        let request = request.to_owned();
        let outcome = outcome.to_owned();
        let memory = store.memory.clone();
        let embedder = store.embedder.clone();
        let backend = self.backend.clone();
        let timeout = self.timeout;
        let paused = self.paused.clone();
        let shared = self.shared.clone();
        let log = self.log.clone();
        let _ = thread::Builder::new()
            .name("lupa-memory-learn".to_owned())
            .spawn(move || {
                if paused.load(Ordering::Acquire) {
                    return;
                }
                let task = match TaskText::finished(&request, &outcome) {
                    Ok(task) => task,
                    Err(error) => {
                        log(&format!("memory learn: task rejected: {error}"));
                        return;
                    }
                };
                let extractor = BackendExtractor { backend, timeout };
                match memory.learn_task(&task, &extractor, embedder.as_ref(), None) {
                    Ok(report) => {
                        log(&format!(
                            "memory learn: learned={} duplicates={} rejected={} paused={}",
                            report.learned.len(),
                            report.duplicates,
                            report.rejected,
                            report.paused
                        ));
                    }
                    Err(error) => log(&format!("memory learn: {error}")),
                }
                if let Some(shared) = shared.upgrade() {
                    let count = memory.count();
                    let items: Vec<Value> = memory
                        .recent(RECENT_ITEMS)
                        .map(|rows| rows.into_iter().map(item_json).collect())
                        .unwrap_or_default();
                    let paused = paused.load(Ordering::Acquire);
                    shared.update_state(|state| {
                        state.memory_count = count;
                        state.memory_paused = paused;
                        state.memory_items = items;
                    });
                }
            });
    }
}

fn item_json(item: MemoryItem) -> Value {
    json!({
        "id": item.id,
        "kind": item.kind.as_str(),
        "text": item.text,
        "created": item.created,
    })
}

struct BackendExtractor {
    backend: Arc<dyn Backend + Send + Sync>,
    timeout: Duration,
}

impl Extractor for BackendExtractor {
    fn extract(&self, task: &TaskText) -> lupa_memory::Result<Vec<Extracted>> {
        let cancel = lupa_mind::CancelToken::new();
        let request = Request {
            system: EXTRACT_SYSTEM_PROMPT.to_owned(),
            messages: vec![Message::user(format!(
                "Task request:\n{}\n\nOutcome:\n{}",
                task.request(),
                task.outcome()
            ))],
            image: None,
            grammar: Some(Grammar(EXTRACT_GRAMMAR.to_owned())),
            max_tokens: Some(600),
            stop: Vec::new(),
            cancel: cancel.clone(),
        };
        let (tx, rx) = mpsc::channel();
        let backend = self.backend.clone();
        thread::Builder::new()
            .name("lupa-memory-extract".to_owned())
            .spawn(move || {
                let mut output = String::new();
                let result = backend.complete(&request, &mut |Token(chunk)| output.push_str(&chunk));
                let _ = tx.send((result, output));
            })
            .map_err(|error| lupa_memory::Error::Model(format!("extract spawn: {error}")))?;
        match rx.recv_timeout(self.timeout) {
            Ok((Ok(_), output)) => parse_extracted(&output),
            Ok((Err(error), _)) => Err(lupa_memory::Error::Model(format!("extract: {error}"))),
            Err(RecvTimeoutError::Timeout) => {
                cancel.cancel();
                Err(lupa_memory::Error::Model("extract timed out".into()))
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err(lupa_memory::Error::Model("extract exited".into()))
            }
        }
    }
}

fn parse_extracted(output: &str) -> lupa_memory::Result<Vec<Extracted>> {
    let text = output.trim();
    let start = text
        .find('[')
        .ok_or_else(|| lupa_memory::Error::Invalid("extract: no JSON array".into()))?;
    let end = text
        .rfind(']')
        .filter(|end| *end >= start)
        .ok_or_else(|| lupa_memory::Error::Invalid("extract: no JSON array".into()))?;
    let value: Value = serde_json::from_str(&text[start..=end])
        .map_err(|error| lupa_memory::Error::Invalid(format!("extract json: {error}")))?;
    let items = value
        .as_array()
        .or_else(|| value.get("items").and_then(Value::as_array))
        .ok_or_else(|| lupa_memory::Error::Invalid("extract: expected array".into()))?;
    let mut out = Vec::new();
    for item in items.iter().take(MAX_EXTRACT_ITEMS) {
        let kind = match item.get("kind").and_then(Value::as_str) {
            Some("fact") => ExtractedKind::Fact,
            Some("preference") => ExtractedKind::Preference,
            Some("note") => ExtractedKind::Note,
            _ => continue,
        };
        let Some(text) = item
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        else {
            continue;
        };
        out.push(Extracted::new(kind, text));
    }
    Ok(out)
}

pub fn handle_command(shared: &Shared, object: &serde_json::Map<String, Value>) -> bool {
    let memory_command = object
        .keys()
        .any(|key| key == "memory" || key.starts_with("memory."));
    if !memory_command {
        return false;
    }
    let Some(service) = shared.memory() else {
        return true;
    };
    if let Some(value) = object.get("memory") {
        if let Some(name) = value.as_str() {
            match name {
                "list" => {
                    let count = service.list().len();
                    service.log(&format!("memory list: {count}"));
                    service.refresh_state();
                }
                "forget_all" => {
                    service.forget_all();
                }
                "pause" => {
                    service.pause();
                }
                "resume" => {
                    service.resume();
                }
                _ => {}
            }
        } else if let Some(map) = value.as_object() {
            let name = map.get("cmd").and_then(Value::as_str).or_else(|| {
                map.keys()
                    .find(|key| key.starts_with("memory."))
                    .map(String::as_str)
            });
            match name {
                Some("list") => {
                    let count = service.list().len();
                    service.log(&format!("memory list: {count}"));
                    service.refresh_state();
                }
                Some("forget") => {
                    if let Some(id) = map.get("id").and_then(Value::as_u64) {
                        service.forget(id);
                    }
                }
                Some("forget_all") => {
                    service.forget_all();
                }
                Some("pause") => {
                    service.pause();
                }
                Some("resume") => {
                    service.resume();
                }
                Some("export") => {
                    if let Some(path) = map.get("path").and_then(Value::as_str) {
                        service.export(Path::new(path));
                    }
                }
                _ => {}
            }
        }
    }
    if object.contains_key("memory.list") {
        let count = service.list().len();
        service.log(&format!("memory list: {count}"));
        service.refresh_state();
    }
    if let Some(value) = object.get("memory.forget") {
        let id = value
            .as_u64()
            .or_else(|| value.get("id").and_then(Value::as_u64));
        if let Some(id) = id {
            service.forget(id);
        }
    }
    if object.contains_key("memory.forget_all") {
        service.forget_all();
    }
    if object.contains_key("memory.pause") {
        service.pause();
    }
    if object.contains_key("memory.resume") {
        service.resume();
    }
    if let Some(value) = object.get("memory.export") {
        let path = value
            .as_str()
            .map(PathBuf::from)
            .or_else(|| value.get("path").and_then(Value::as_str).map(PathBuf::from));
        if let Some(path) = path {
            service.export(&path);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, AtomicUsize};

    use lupa_agent::{Config as AgentConfig, Orchestrator, StateSink};
    use lupa_core::proto::InputOp;
    use lupa_memory::HashingEmbedder;
    use lupa_mind::{Error as MindError, Usage};

    use super::*;

    static NEXT: AtomicU64 = AtomicU64::new(1);

    struct FakeBrain {
        extract_calls: AtomicUsize,
        extract_messages: Mutex<Vec<String>>,
        plan_prompts: Mutex<Vec<String>>,
        extract_response: Mutex<String>,
    }

    impl FakeBrain {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                extract_calls: AtomicUsize::new(0),
                extract_messages: Mutex::new(Vec::new()),
                plan_prompts: Mutex::new(Vec::new()),
                extract_response: Mutex::new(
                    r#"[{"kind":"fact","text":"User prefers green tea"},{"kind":"preference","text":"User likes quiet rooms"}]"#
                        .to_owned(),
                ),
            })
        }
    }

    impl Backend for FakeBrain {
        fn complete(
            &self,
            request: &Request,
            sink: &mut dyn FnMut(Token),
        ) -> Result<Usage, MindError> {
            if request.system == EXTRACT_SYSTEM_PROMPT {
                self.extract_calls.fetch_add(1, Ordering::SeqCst);
                let message = request
                    .messages
                    .iter()
                    .map(|message| message.content.clone())
                    .collect::<Vec<_>>()
                    .join("\n");
                self.extract_messages.lock().unwrap().push(message);
                if request.cancel.is_cancelled() {
                    return Err(MindError::Cancelled);
                }
                let response = self.extract_response.lock().unwrap().clone();
                sink(Token(response));
                return Ok(Usage::default());
            }
            if request.system.starts_with(lupa_agent::PLAN_SYSTEM_PROMPT) {
                let content = request
                    .messages
                    .iter()
                    .map(|message| message.content.clone())
                    .collect::<Vec<_>>()
                    .join("\n");
                self.plan_prompts.lock().unwrap().push(content);
                sink(Token("worker 1 do the task".to_owned()));
                return Ok(Usage::default());
            }
            sink(Token("done".to_owned()));
            Ok(Usage::default())
        }
    }

    struct NoInput;

    impl lupa_agent::InputOpSink for NoInput {
        fn emit(&self, _op: InputOp) {}
    }

    struct NoState;

    impl StateSink for NoState {
        fn publish(&self, _state: &lupa_agent::LupaState) {}
    }

    fn temp_path(name: &str) -> (PathBuf, PathBuf) {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lupa-app-memory-{}-{name}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("memory.redb");
        (dir, path)
    }

    fn test_service(
        brain: &Arc<FakeBrain>,
        path: &Path,
    ) -> (Arc<MemoryService>, Arc<Mutex<Vec<String>>>) {
        let logs = Arc::new(Mutex::new(Vec::new()));
        let sink = logs.clone();
        let backend: Arc<dyn Backend + Send + Sync> = brain.clone();
        let service = MemoryService::build(
            Weak::new(),
            Arc::new(move |message: &str| sink.lock().unwrap().push(message.to_owned())),
            backend,
            Some(path.to_path_buf()),
            Some(Arc::new(HashingEmbedder::new(64))),
            Duration::from_secs(2),
        );
        (service, logs)
    }

    fn wait_until(mut check: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            if check() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting");
    }

    #[test]
    fn learns_on_finished_and_injects_retrieval() {
        let (dir, path) = temp_path("learn");
        let brain = FakeBrain::new();
        let (service, _logs) = test_service(&brain, &path);

        service.finished(
            "prepare a tea break",
            "Done: saved the tea menu\nActions: clicked Save; said \"saved the tea menu\"",
        );
        wait_until(|| service.count() == 2);
        assert_eq!(brain.extract_calls.load(Ordering::SeqCst), 1);
        {
            let messages = brain.extract_messages.lock().unwrap();
            assert!(messages[0].contains("prepare a tea break"), "{}", messages[0]);
            assert!(
                messages[0].contains("Done: saved the tea menu"),
                "{}",
                messages[0]
            );
            assert!(messages[0].contains("clicked Save"), "{}", messages[0]);
        }
        let records = service.list();
        assert!(records.iter().any(|record| record.text == "User prefers green tea"));
        assert!(records.iter().any(|record| record.text == "User likes quiet rooms"));
        let items = service.items_json();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|item| item.get("created").is_some()));
        assert!(items.iter().any(|item| item["kind"] == "fact"));

        let context = service.retrieve_block("green tea preference");
        assert!(context.contains("User prefers green tea"));
        let backend: Arc<dyn Backend + Send + Sync> = brain.clone();
        let orch = Orchestrator::new(
            backend,
            Arc::new(NoInput),
            Arc::new(NoState),
            AgentConfig::default(),
        );
        let plan = orch.plan_with_memory("green tea preference", &[1], Some(&context));
        assert_eq!(plan.workers.len(), 1);
        {
            let prompts = brain.plan_prompts.lock().unwrap();
            let last = prompts.last().unwrap();
            assert!(last.contains(lupa_agent::MEMORY_CONTEXT_MARKER), "{last}");
            assert!(last.contains("User prefers green tea"), "{last}");
        }

        let id = service
            .list()
            .into_iter()
            .find(|record| record.text == "User prefers green tea")
            .unwrap()
            .id;
        assert!(service.forget(id));
        assert_eq!(service.count(), 1);
        assert!(!service.retrieve_block("green tea preference").contains("green tea"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_learning_while_paused() {
        let (dir, path) = temp_path("paused");
        let brain = FakeBrain::new();
        let (service, _logs) = test_service(&brain, &path);

        assert!(service.pause());
        assert!(service.paused());
        service.finished("plan a quiet afternoon", "Done: done");
        thread::sleep(Duration::from_millis(150));
        assert_eq!(service.count(), 0);
        assert_eq!(brain.extract_calls.load(Ordering::SeqCst), 0);

        assert!(service.resume());
        assert!(!service.paused());
        service.finished("plan a tea break", "Done: done");
        wait_until(|| service.count() == 2);
        assert_eq!(brain.extract_calls.load(Ordering::SeqCst), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_open_failure_degrades_gracefully() {
        let (dir, _path) = temp_path("broken");
        fs::create_dir_all(&dir).unwrap();
        let blocker = dir.join("blocker");
        fs::write(&blocker, b"x").unwrap();
        let bad_path = blocker.join("memory.redb");
        let brain = FakeBrain::new();
        let (service, logs) = test_service(&brain, &bad_path);
        assert_eq!(service.count(), 0);
        assert!(!service.paused());
        assert!(service.list().is_empty());
        assert!(service.items_json().is_empty());
        assert_eq!(service.retrieve_block("green tea"), "");
        assert!(
            logs.lock()
                .unwrap()
                .iter()
                .any(|line| line.contains("memory: open") && line.contains("failed"))
        );
        service.finished("still works without memory", "Done: done");
        assert_eq!(brain.extract_calls.load(Ordering::SeqCst), 0);
        assert!(!service.forget(1));
        assert!(service.pause());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_grammar_is_valid() {
        lupa_mind::validate_grammar(EXTRACT_GRAMMAR).unwrap();
    }
}
