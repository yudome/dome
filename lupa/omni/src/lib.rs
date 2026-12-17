mod backend;
mod core;
#[cfg(all(feature = "llama", lupa_has_llama))]
mod ffi;
mod llama;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use lupa_stream::{CancelFlag, DecodeStatus, KvPolicy, OmniModel, TokenGroupItem};

pub use backend::{Backend, Part, PosRange};
pub use core::{
    AskResult, CompactionReport, Core, CoreConfig, DEFAULT_COMPACT_FRACTION,
    DEFAULT_COMPACT_RETAIN_NS, DEFAULT_SUMMARY_INTERVAL_NS, DEFAULT_SUMMARY_MAX_TOKENS,
    SUMMARY_PROMPT, SYSTEM_PROMPT, Segment, Staged, StagedPayload,
};

use crate::llama::LlamaBackend;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OmniStats {
    pub n_past: i32,
    pub n_ctx: u32,
    pub history_items: usize,
    pub pending_summary_items: usize,
    pub summary_chars: usize,
}

fn gpu_available() -> bool {
    let Ok(output) = std::process::Command::new("nvidia-smi")
        .args(["--query-compute-apps=pid", "--format=csv,noheader"])
        .output()
    else {
        return false;
    };
    output.status.success() && output.stdout.iter().all(|b| b.is_ascii_whitespace())
}

#[derive(Clone, Debug)]
pub struct Config {
    pub model_path: PathBuf,
    pub mmproj_path: PathBuf,
    pub n_ctx: u32,
    pub n_batch: u32,
    pub n_ubatch: u32,
    pub threads: i32,
    pub n_gpu_layers: i32,
    pub warmup: bool,
    pub max_new_tokens: u32,
    pub decode_tokens_per_call: u32,
    pub summary_max_tokens: u32,
    pub summary_interval_ns: u64,
    pub compact_fraction: f32,
    pub compact_retain_ns: u64,
    pub system_prompt: String,
}

impl Default for Config {
    fn default() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let dir = home.join(".local/share/lupa/models/omni");
        let model_path = std::env::var_os("LUPA_OMNI_MODEL")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.join("gemma-4-E2B-it-Q4_0.gguf"));
        let mmproj_path = std::env::var_os("LUPA_OMNI_MMPROJ")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.join("mmproj-gemma-4-E2B-it-Q8_0.gguf"));
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().min(4))
            .unwrap_or(4) as i32;
        Self {
            model_path,
            mmproj_path,
            n_ctx: 12288,
            n_batch: 256,
            n_ubatch: 256,
            threads,
            n_gpu_layers: if gpu_available() { 999 } else { 0 },
            warmup: false,
            max_new_tokens: 64,
            decode_tokens_per_call: 1,
            summary_max_tokens: DEFAULT_SUMMARY_MAX_TOKENS,
            summary_interval_ns: DEFAULT_SUMMARY_INTERVAL_NS,
            compact_fraction: DEFAULT_COMPACT_FRACTION,
            compact_retain_ns: DEFAULT_COMPACT_RETAIN_NS,
            system_prompt: SYSTEM_PROMPT.to_string(),
        }
    }
}

pub type TokenSink = Box<dyn FnMut(&[u8]) + Send>;

enum Command {
    Prefill {
        items: Vec<TokenGroupItem>,
        staged: Vec<Staged>,
        reply: mpsc::SyncSender<Result<(), String>>,
    },
    Decode {
        cancel: CancelFlag,
        reply: mpsc::SyncSender<DecodeStatus>,
    },
    Evict {
        policy: KvPolicy,
        reply: mpsc::SyncSender<Result<(), String>>,
    },
    Ask {
        question: String,
        max_new: u32,
        reply: mpsc::SyncSender<Result<String, String>>,
    },
    Stats {
        reply: mpsc::SyncSender<OmniStats>,
    },
    Summary {
        reply: mpsc::SyncSender<Option<String>>,
    },
    Shutdown {
        reply: mpsc::SyncSender<()>,
    },
}

pub struct LlamaOmni {
    tx: Mutex<Sender<Command>>,
    staged: Arc<Mutex<Vec<Staged>>>,
    sink: Arc<Mutex<Option<TokenSink>>>,
    errors: Arc<Mutex<Vec<String>>>,
    compactions: Arc<Mutex<Vec<CompactionReport>>>,
    join: Option<JoinHandle<()>>,
    max_new_tokens: u32,
}

impl LlamaOmni {
    pub fn new(config: Config) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let staged = Arc::new(Mutex::new(Vec::new()));
        let sink: Arc<Mutex<Option<TokenSink>>> = Arc::new(Mutex::new(None));
        let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let compactions: Arc<Mutex<Vec<CompactionReport>>> = Arc::new(Mutex::new(Vec::new()));
        let join = spawn_worker(
            config.clone(),
            rx,
            Arc::clone(&sink),
            Arc::clone(&errors),
            Arc::clone(&compactions),
        )?;
        Ok(Self {
            tx: Mutex::new(tx),
            staged,
            sink,
            errors,
            compactions,
            join: Some(join),
            max_new_tokens: config.max_new_tokens,
        })
    }

    pub fn set_token_sink(&self, sink: Option<TokenSink>) {
        *self.sink.lock().unwrap() = sink;
    }

    pub fn take_errors(&self) -> Vec<String> {
        std::mem::take(&mut *self.errors.lock().unwrap())
    }

    pub fn take_compactions(&self) -> Vec<CompactionReport> {
        std::mem::take(&mut *self.compactions.lock().unwrap())
    }

    pub fn stats(&self) -> Result<OmniStats, String> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.send(Command::Stats { reply })?;
        rx.recv().map_err(|_| "omni worker stopped".to_string())
    }

    pub fn latest_summary(&self) -> Result<Option<String>, String> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.send(Command::Summary { reply })?;
        rx.recv().map_err(|_| "omni worker stopped".to_string())
    }

    pub fn push_audio(&self, t_ns: u64, samples: &[f32], rate_hz: u32) -> Result<(), String> {
        if samples.is_empty() {
            return Ok(());
        }
        if rate_hz == 0 {
            return Err("audio sample rate must be non-zero".to_string());
        }
        self.staged.lock().unwrap().push(Staged {
            t_ns,
            payload: StagedPayload::Audio {
                pcm: samples.to_vec(),
                rate_hz,
            },
        });
        Ok(())
    }

    pub fn push_image(
        &self,
        t_ns: u64,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        let need = (width as usize)
            .checked_mul(height as usize)
            .and_then(|v| v.checked_mul(4))
            .ok_or_else(|| "image dimensions overflow".to_string())?;
        if width == 0 || height == 0 || rgba.len() != need {
            return Err(format!(
                "image rgba length {} does not match {}x{}x4",
                rgba.len(),
                width,
                height
            ));
        }
        self.staged.lock().unwrap().push(Staged {
            t_ns,
            payload: StagedPayload::Image {
                rgba: rgba.to_vec(),
                w: width,
                h: height,
            },
        });
        Ok(())
    }

    pub fn push_text(&self, t_ns: u64, text: &str) -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        self.staged.lock().unwrap().push(Staged {
            t_ns,
            payload: StagedPayload::Text(text.to_string()),
        });
        Ok(())
    }

    pub fn ask(&self, question: &str) -> Result<String, String> {
        self.ask_max(question, self.max_new_tokens)
    }

    pub fn ask_max(&self, question: &str, max_new: u32) -> Result<String, String> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.send(Command::Ask {
            question: question.to_string(),
            max_new,
            reply,
        })?;
        rx.recv().map_err(|_| "omni worker stopped".to_string())?
    }

    fn send(&self, cmd: Command) -> Result<(), String> {
        self.tx
            .lock()
            .unwrap()
            .send(cmd)
            .map_err(|_| "omni worker stopped".to_string())
    }

    fn record_error(&self, msg: &str) {
        self.errors.lock().unwrap().push(msg.to_string());
    }

    fn drain_for(&self, items: &[TokenGroupItem]) -> Vec<Staged> {
        let Some(max_t) = items.iter().map(|i| i.t_ns).max() else {
            return Vec::new();
        };
        drain_staged(&self.staged, max_t)
    }
}

fn drain_staged(staged: &Mutex<Vec<Staged>>, max_t: u64) -> Vec<Staged> {
    let mut guard = staged.lock().unwrap();
    let mut taken = Vec::new();
    let mut keep = Vec::new();
    for s in guard.drain(..) {
        if s.t_ns <= max_t {
            taken.push(s);
        } else {
            keep.push(s);
        }
    }
    *guard = keep;
    taken.sort_by_key(|s| s.t_ns);
    taken
}

impl Drop for LlamaOmni {
    fn drop(&mut self) {
        let (reply, rx) = mpsc::sync_channel(1);
        if self
            .tx
            .lock()
            .unwrap()
            .send(Command::Shutdown { reply })
            .is_ok()
        {
            let _ = rx.recv();
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl OmniModel for LlamaOmni {
    fn prefill(&mut self, group: &[TokenGroupItem]) {
        let staged = self.drain_for(group);
        if group.is_empty() && staged.is_empty() {
            return;
        }
        let (reply, rx) = mpsc::sync_channel(1);
        if let Err(e) = self.send(Command::Prefill {
            items: group.to_vec(),
            staged,
            reply,
        }) {
            self.record_error(&e);
            return;
        }
        match rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => self.record_error(&e),
            Err(_) => self.record_error("omni worker stopped"),
        }
    }

    fn decode(&mut self, cancel: &CancelFlag) -> DecodeStatus {
        let (reply, rx) = mpsc::sync_channel(1);
        if let Err(e) = self.send(Command::Decode {
            cancel: cancel.clone(),
            reply,
        }) {
            self.record_error(&e);
            return DecodeStatus::Done;
        }
        rx.recv().unwrap_or(DecodeStatus::Done)
    }

    fn evict(&mut self, policy: &KvPolicy) {
        let (reply, rx) = mpsc::sync_channel(1);
        if let Err(e) = self.send(Command::Evict {
            policy: *policy,
            reply,
        }) {
            self.record_error(&e);
            return;
        }
        if let Ok(Err(e)) = rx.recv() {
            self.record_error(&e);
        }
    }
}

fn flush_compactions<B: Backend>(core: &mut Core<B>, sink: &Mutex<Vec<CompactionReport>>) {
    let reports = core.take_compactions();
    if !reports.is_empty() {
        sink.lock().unwrap().extend(reports);
    }
}

fn spawn_worker(
    config: Config,
    rx: Receiver<Command>,
    sink: Arc<Mutex<Option<TokenSink>>>,
    errors: Arc<Mutex<Vec<String>>>,
    compactions: Arc<Mutex<Vec<CompactionReport>>>,
) -> Result<JoinHandle<()>, String> {
    let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let join = std::thread::Builder::new()
        .name("lupa-omni".to_string())
        .spawn(move || {
            let backend = match LlamaBackend::load(&config) {
                Ok(b) => b,
                Err(e) => {
                    let _ = init_tx.send(Err(e));
                    return;
                }
            };
            let mut core = Core::new(
                backend,
                CoreConfig {
                    system_prompt: config.system_prompt.clone(),
                    max_new_tokens: config.max_new_tokens,
                    decode_tokens_per_call: config.decode_tokens_per_call,
                    summary_max_tokens: config.summary_max_tokens,
                    summary_interval_ns: config.summary_interval_ns,
                    compact_fraction: config.compact_fraction,
                    compact_retain_ns: config.compact_retain_ns,
                },
            );
            let _ = init_tx.send(Ok(()));
            while let Ok(cmd) = rx.recv() {
                match cmd {
                    Command::Prefill {
                        items,
                        staged,
                        reply,
                    } => {
                        let res = core.prefill(&items, staged);
                        if let Err(e) = &res {
                            errors.lock().unwrap().push(e.clone());
                        }
                        flush_compactions(&mut core, &compactions);
                        let _ = reply.send(res);
                    }
                    Command::Decode { cancel, reply } => {
                        let status = core.decode_step(&cancel);
                        let toks = core.take_tokens();
                        if !toks.is_empty() {
                            let mut guard = sink.lock().unwrap();
                            if let Some(cb) = guard.as_mut() {
                                for t in &toks {
                                    cb(t);
                                }
                            }
                        }
                        if let Some(e) = core.take_error() {
                            errors.lock().unwrap().push(e);
                        }
                        flush_compactions(&mut core, &compactions);
                        let _ = reply.send(status);
                    }
                    Command::Evict { policy, reply } => {
                        let res = core.evict(&policy);
                        if let Err(e) = &res {
                            errors.lock().unwrap().push(e.clone());
                        }
                        flush_compactions(&mut core, &compactions);
                        let _ = reply.send(res);
                    }
                    Command::Ask {
                        question,
                        max_new,
                        reply,
                    } => {
                        let max_new = if max_new == 0 {
                            config.max_new_tokens
                        } else {
                            max_new
                        };
                        let res = core.ask(&question, max_new, None).map(|a| a.text);
                        if let Err(e) = &res {
                            errors.lock().unwrap().push(e.clone());
                        }
                        flush_compactions(&mut core, &compactions);
                        let _ = reply.send(res);
                    }
                    Command::Stats { reply } => {
                        let stats = core.stats();
                        flush_compactions(&mut core, &compactions);
                        let _ = reply.send(stats);
                    }
                    Command::Summary { reply } => {
                        let summary = core.latest_summary_text();
                        flush_compactions(&mut core, &compactions);
                        let _ = reply.send(summary);
                    }
                    Command::Shutdown { reply } => {
                        let _ = reply.send(());
                        break;
                    }
                }
            }
        })
        .map_err(|e| format!("failed to spawn omni worker: {e}"))?;
    match init_rx.recv() {
        Ok(Ok(())) => Ok(join),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(e)
        }
        Err(_) => {
            let _ = join.join();
            Err("omni worker exited during init".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(feature = "llama", lupa_has_llama))]
    #[test]
    fn ffi_layout_sizes() {
        use std::mem::size_of;
        assert_eq!(size_of::<crate::ffi::llama_model_params>(), 80);
        assert_eq!(size_of::<crate::ffi::llama_context_params>(), 176);
        assert_eq!(size_of::<crate::ffi::mtmd_context_params>(), 96);
        assert_eq!(size_of::<crate::ffi::mtmd_input_text>(), 24);
        assert_eq!(size_of::<crate::ffi::mtmd_input_part>(), 16);
        assert_eq!(size_of::<crate::ffi::llama_sampler_chain_params>(), 1);
    }

    #[test]
    fn drain_staged_takes_due_entries_only() {
        let staged = Mutex::new(vec![
            Staged {
                t_ns: 20,
                payload: StagedPayload::Text("c".to_string()),
            },
            Staged {
                t_ns: 5,
                payload: StagedPayload::Text("a".to_string()),
            },
            Staged {
                t_ns: 10,
                payload: StagedPayload::Text("b".to_string()),
            },
        ]);
        let taken = drain_staged(&staged, 10);
        let ts: Vec<u64> = taken.iter().map(|s| s.t_ns).collect();
        assert_eq!(ts, vec![5, 10]);
        let left = staged.lock().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].t_ns, 20);
    }
}
