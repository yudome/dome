use std::time::{Duration, Instant};

use lupa_stream::{CancelFlag, DecodeStatus, KvCache, KvEntry, KvPolicy, Modality, TokenGroupItem};

use crate::backend::{Backend, Part};

pub const SYSTEM_PROMPT: &str = "You are Lupa, a live desktop and audio observer. You receive a timeline of ticks with timestamps: audio clips, screen captures and text notes. Use the screen image for labels and button positions and the audio to know what was said. Answer questions about the whole timeline accurately and concisely.";

pub const SUMMARY_PROMPT: &str = "You maintain the rolling memory of a live desktop session. Update the memory from the previous memory and the new timeline items. First list every transcript line from user and assistant speech verbatim with its timestamp, truncated only if needed to fit; then list screen events, dialogs, and button positions with approximate times. Preserve earlier transcript lines and important earlier facts from the previous memory. Output only the updated memory, concise plain text.";

pub const DEFAULT_SUMMARY_MAX_TOKENS: u32 = 512;
pub const DEFAULT_SUMMARY_INTERVAL_NS: u64 = 60_000_000_000;
pub const DEFAULT_COMPACT_SOFT_FRACTION: f32 = 0.70;
pub const DEFAULT_COMPACT_HARD_FRACTION: f32 = 0.90;
pub const DEFAULT_COMPACT_QUIET_NS: u64 = 5_000_000_000;
pub const DEFAULT_COMPACT_RETAIN_NS: u64 = 60_000_000_000;
const SUMMARY_PENDING_TOKENS: usize = 1024;
const SUMMARY_INPUT_CHAR_BUDGET: usize = 6000;

#[derive(Clone, Debug, PartialEq)]
pub enum StagedPayload {
    Audio { pcm: Vec<f32>, rate_hz: u32 },
    Image { rgba: Vec<u8>, w: u32, h: u32 },
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Staged {
    pub t_ns: u64,
    pub payload: StagedPayload,
}

#[derive(Clone)]
pub struct CoreConfig {
    pub system_prompt: String,
    pub max_new_tokens: u32,
    pub decode_tokens_per_call: u32,
    pub summary_max_tokens: u32,
    pub summary_interval_ns: u64,
    pub compact_soft_fraction: f32,
    pub compact_hard_fraction: f32,
    pub compact_quiet_ns: u64,
    pub compact_retain_ns: u64,
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self {
            system_prompt: SYSTEM_PROMPT.to_string(),
            max_new_tokens: 64,
            decode_tokens_per_call: 1,
            summary_max_tokens: DEFAULT_SUMMARY_MAX_TOKENS,
            summary_interval_ns: DEFAULT_SUMMARY_INTERVAL_NS,
            compact_soft_fraction: DEFAULT_COMPACT_SOFT_FRACTION,
            compact_hard_fraction: DEFAULT_COMPACT_HARD_FRACTION,
            compact_quiet_ns: DEFAULT_COMPACT_QUIET_NS,
            compact_retain_ns: DEFAULT_COMPACT_RETAIN_NS,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompactionReport {
    pub at_ns: u64,
    pub position_before: i32,
    pub position_after: i32,
    pub retained_items: usize,
    pub summary_chars: usize,
    pub elapsed_ms: f64,
    pub slices: u32,
}

struct CompactionState {
    at_ns: u64,
    cutoff: u64,
    initialized: bool,
    position_before: i32,
    retained: Vec<HistoryRecord>,
    next: usize,
    retained_items: usize,
    work: Duration,
    slices: u32,
}

#[derive(Clone, Debug)]
struct HistoryRecord {
    t_ns: u64,
    text: String,
    summarized: bool,
}

#[derive(Clone, Debug)]
struct SummaryRecord {
    text: String,
    first_t_ns: u64,
    last_t_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub t_ns: u64,
    pub modality: Modality,
    pub lo: i32,
    pub hi: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AskUsage {
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskResult {
    pub text: String,
    pub usage: AskUsage,
    pub rollback_ok: bool,
}

struct GenState {
    base: i32,
    snap: Option<Vec<u8>>,
    remaining: u32,
}

struct LastPrefill {
    ops: Vec<(u64, Modality, Vec<Part>)>,
}

pub struct Core<B: Backend> {
    pub(crate) backend: B,
    config: CoreConfig,
    prefix_evaluated: bool,
    last_prefill: Option<LastPrefill>,
    pub(crate) segments: Vec<Segment>,
    pub(crate) kv: KvCache,
    now_ns: u64,
    generation: Option<GenState>,
    pending: Vec<Vec<u8>>,
    last_error: Option<String>,
    history: Vec<HistoryRecord>,
    pending_summary: Vec<(u64, String)>,
    latest_summary: Option<SummaryRecord>,
    transcripts: Vec<(u64, String)>,
    screen_events: Vec<(u64, String)>,
    last_screen_key: Option<String>,
    memory_dirty: bool,
    compactions: Vec<CompactionReport>,
    compaction: Option<CompactionState>,
    last_user_transcript_ns: u64,
}

impl<B: Backend> Core<B> {
    pub fn new(backend: B, config: CoreConfig) -> Self {
        Self {
            backend,
            config,
            prefix_evaluated: false,
            last_prefill: None,
            segments: Vec::new(),
            kv: KvCache::new(),
            now_ns: 0,
            generation: None,
            pending: Vec::new(),
            last_error: None,
            history: Vec::new(),
            pending_summary: Vec::new(),
            latest_summary: None,
            transcripts: Vec::new(),
            screen_events: Vec::new(),
            last_screen_key: None,
            memory_dirty: false,
            compactions: Vec::new(),
            compaction: None,
            last_user_transcript_ns: 0,
        }
    }

    pub fn stats(&self) -> crate::OmniStats {
        crate::OmniStats {
            n_past: self.backend.n_past(),
            n_ctx: self.backend.n_ctx(),
            history_items: self.history.len(),
            pending_summary_items: self.pending_summary.len(),
            summary_chars: self
                .latest_summary
                .as_ref()
                .map_or(0, |s| s.text.chars().count()),
            compacting: self.compaction.is_some(),
            last_image_tokens: self.backend.last_image_tokens(),
        }
    }

    pub fn compaction_pending(&self) -> bool {
        self.compaction.is_some()
    }

    pub fn take_compactions(&mut self) -> Vec<CompactionReport> {
        std::mem::take(&mut self.compactions)
    }

    pub fn compactions(&self) -> &[CompactionReport] {
        &self.compactions
    }

    pub fn latest_summary_text(&self) -> Option<String> {
        self.latest_summary.as_ref().map(|s| s.text.clone())
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    pub fn now_ns(&self) -> u64 {
        self.now_ns
    }

    pub fn take_tokens(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.pending)
    }

    pub fn take_error(&mut self) -> Option<String> {
        self.last_error.take()
    }

    fn ensure_prefix(&mut self) -> Result<(), String> {
        if self.prefix_evaluated {
            return Ok(());
        }
        let text = format!(
            "<|turn>system\n{}<turn|>\n<|turn>user\n",
            self.config.system_prompt
        );
        self.backend.eval_parts(&[Part::Text(text)], true, false)?;
        self.prefix_evaluated = true;
        Ok(())
    }

    fn take_last_prefill(&mut self) -> Option<LastPrefill> {
        self.last_prefill.take()
    }

    fn reset_context(&mut self) -> Result<(), String> {
        if self.generation.is_some() {
            self.finish_gen();
        }
        self.backend.clear();
        self.prefix_evaluated = false;
        self.last_prefill = None;
        self.segments.clear();
        self.kv = KvCache::new();
        self.now_ns = 0;
        self.pending.clear();
        self.last_error = None;
        self.history.clear();
        self.pending_summary.clear();
        self.latest_summary = None;
        self.transcripts.clear();
        self.screen_events.clear();
        self.last_screen_key = None;
        self.memory_dirty = false;
        self.compactions.clear();
        self.compaction = None;
        self.last_user_transcript_ns = 0;
        Ok(())
    }

    pub fn prefill(&mut self, items: &[TokenGroupItem], staged: Vec<Staged>) -> Result<(), String> {
        if items.is_empty() && staged.is_empty() {
            return Ok(());
        }
        if let Some(t) = items
            .iter()
            .map(|i| i.t_ns)
            .chain(staged.iter().map(|s| s.t_ns))
            .max()
        {
            self.now_ns = self.now_ns.max(t);
        }
        self.ensure_prefix()?;
        let group_start = self.backend.n_past();

        let mut sorted_items = items.to_vec();
        sorted_items.sort_by_key(|i| i.t_ns);

        let rate = self.backend.audio_rate();
        let mut audios: Vec<(u64, Vec<f32>)> = Vec::new();
        let mut images: Vec<(u64, Vec<u8>, u32, u32)> = Vec::new();
        let mut texts: Vec<(u64, String)> = Vec::new();
        for s in staged {
            self.now_ns = self.now_ns.max(s.t_ns);
            match s.payload {
                StagedPayload::Audio { pcm, rate_hz } => {
                    if rate_hz == 0 || pcm.is_empty() {
                        continue;
                    }
                    let resampled = resample_linear(&pcm, rate_hz, rate);
                    if !resampled.is_empty() {
                        audios.push((s.t_ns, resampled));
                    }
                }
                StagedPayload::Image { rgba, w, h } => {
                    images.push((s.t_ns, rgba, w, h));
                }
                StagedPayload::Text(text) => {
                    if !text.is_empty() {
                        texts.push((s.t_ns, text));
                    }
                }
            }
        }
        audios.sort_by_key(|a| a.0);
        images.sort_by_key(|i| i.0);
        texts.sort_by_key(|t| t.0);

        if let Some(last) = sorted_items.last() {
            self.now_ns = self.now_ns.max(last.t_ns);
        }
        for (t, text) in &texts {
            if is_user_transcript(text) {
                self.last_user_transcript_ns = self.last_user_transcript_ns.max(*t);
            }
        }
        self.maybe_start_compaction();

        let first_item = |m: Modality| {
            sorted_items
                .iter()
                .find(|i| i.modality == m)
                .map(|i| i.t_ns)
        };

        let mut ops: Vec<(u64, Modality, Vec<Part>)> = Vec::new();
        if !audios.is_empty() {
            let t = audios[0].0;
            let mut pcm = Vec::new();
            for (_, a) in &audios {
                pcm.extend_from_slice(a);
            }
            ops.push((
                t,
                Modality::Audio,
                vec![
                    Part::Text(format!("\n[sec {:.3}] [audio] ", secs(t))),
                    Part::Audio(pcm),
                ],
            ));
        } else if let Some(t) = first_item(Modality::Audio) {
            ops.push((
                t,
                Modality::Audio,
                vec![Part::Text(format!("\n[sec {:.3}] [audio]", secs(t)))],
            ));
        }

        if !images.is_empty() {
            for (t, rgba, w, h) in images {
                ops.push((
                    t,
                    Modality::Vision,
                    vec![
                        Part::Text(format!("\n[sec {:.3}] [screen] ", secs(t))),
                        Part::Image { rgba, w, h },
                    ],
                ));
            }
        } else if let Some(t) = first_item(Modality::Vision) {
            ops.push((
                t,
                Modality::Vision,
                vec![Part::Text(format!("\n[sec {:.3}] [screen]", secs(t)))],
            ));
        }

        if !texts.is_empty() {
            for (t, text) in &texts {
                ops.push((
                    *t,
                    Modality::Text,
                    vec![Part::Text(format!("\n[sec {:.3}] {}", secs(*t), text))],
                ));
            }
        } else if let Some(t) = first_item(Modality::Text) {
            ops.push((
                t,
                Modality::Text,
                vec![Part::Text(format!("\n[sec {:.3}] [text]", secs(t)))],
            ));
        }

        ops.sort_by_key(|(t, m, _)| (*t, modality_order(*m)));

        let mut new_segments = Vec::new();
        for (t, modality, parts) in &ops {
            match self.backend.eval_parts(parts, false, false) {
                Ok(range) => {
                    if range.end > range.start {
                        new_segments.push(Segment {
                            t_ns: *t,
                            modality: *modality,
                            lo: range.start,
                            hi: range.end,
                        });
                    }
                }
                Err(e) => {
                    let _ = self.rollback_to(group_start, None);
                    return Err(e);
                }
            }
        }
        self.segments.extend(new_segments);
        self.segments.sort_by_key(|s| s.lo);
        for item in &sorted_items {
            self.kv.push(KvEntry {
                t_ns: item.t_ns,
                modality: item.modality,
                tokens: item.tokens,
            });
        }
        for (t, text) in &texts {
            self.history.push(HistoryRecord {
                t_ns: *t,
                text: text.clone(),
                summarized: false,
            });
            if is_transcript(text) {
                self.transcripts.push((*t, text.clone()));
                if is_user_transcript(text) {
                    self.last_user_transcript_ns = self.last_user_transcript_ns.max(*t);
                }
                self.memory_dirty = true;
            } else {
                let key = normalize_screen(text);
                if self.last_screen_key.as_deref() != Some(key.as_str()) {
                    self.screen_events.push((*t, text.clone()));
                    self.last_screen_key = Some(key);
                    self.memory_dirty = true;
                }
            }
        }
        if self.transcripts.len() > 512 {
            let excess = self.transcripts.len() - 512;
            self.transcripts.drain(..excess);
        }
        if self.screen_events.len() > 512 {
            let excess = self.screen_events.len() - 512;
            self.screen_events.drain(..excess);
        }
        if !ops.is_empty() {
            self.last_prefill = Some(LastPrefill { ops });
        }
        Ok(())
    }

    pub fn evict(&mut self, policy: &KvPolicy) -> Result<(), String> {
        self.evict_at(self.now_ns, policy)
    }

    pub fn evict_at(&mut self, now_ns: u64, policy: &KvPolicy) -> Result<(), String> {
        let report = self.kv.evict(now_ns, policy);
        if !report.is_empty() {
            self.last_prefill = None;
            let mut evicted_text: Vec<u64> = report
                .evicted
                .iter()
                .filter(|e| e.modality == Modality::Text)
                .map(|e| e.t_ns)
                .collect();
            evicted_text.sort_unstable();
            for ev in &report.evicted {
                let fully = !self
                    .kv
                    .entries()
                    .iter()
                    .any(|e| e.t_ns == ev.t_ns && e.modality == ev.modality);
                let mut quota = if fully { i32::MAX } else { ev.tokens as i32 };
                while quota > 0 {
                    let Some(idx) = self.pick_segment(ev.t_ns, ev.modality, fully) else {
                        break;
                    };
                    let seg = self.segments[idx];
                    let take = if fully {
                        seg.hi - seg.lo
                    } else {
                        (seg.hi - seg.lo).min(quota)
                    };
                    if take <= 0 {
                        self.segments.remove(idx);
                        continue;
                    }
                    let a = seg.lo;
                    let b = seg.lo + take;
                    if !self.backend.seq_rm(a, b) {
                        return Err(format!("seq_rm [{a},{b}) failed"));
                    }
                    if self.backend.can_shift() {
                        self.backend.seq_add(b, -1, -take);
                        let new_past = self.backend.n_past() - take;
                        self.backend.set_n_past(new_past);
                        self.apply_shifted_remove(a, b);
                    } else {
                        self.segments[idx].lo = b;
                        if self.segments[idx].lo >= self.segments[idx].hi {
                            self.segments.remove(idx);
                        }
                    }
                    quota -= take;
                }
            }
            if !evicted_text.is_empty() {
                let mut newly = Vec::new();
                for rec in self.history.iter_mut() {
                    if !rec.summarized && evicted_text.binary_search(&rec.t_ns).is_ok() {
                        rec.summarized = true;
                        newly.push((rec.t_ns, rec.text.clone()));
                    }
                }
                self.pending_summary.extend(newly);
            }
            self.sync_n_past_to_tail();
        }
        self.maybe_flush_summary()?;
        self.maybe_start_compaction();
        Ok(())
    }

    fn sync_n_past_to_tail(&mut self) {
        let tail_next = self.backend.seq_pos_max().saturating_add(1);
        if tail_next < self.backend.n_past() {
            self.backend.set_n_past(tail_next);
        }
    }

    fn maybe_start_compaction(&mut self) {
        if self.compaction.is_some() {
            return;
        }
        let n_ctx = self.backend.n_ctx();
        if n_ctx == 0 {
            return;
        }
        let hard = self.config.compact_hard_fraction.clamp(0.1, 0.99);
        let soft = self.config.compact_soft_fraction.clamp(0.1, hard);
        let fraction = self.backend.n_past() as f32 / n_ctx as f32;
        let idle = self.generation.is_none()
            && self.now_ns.saturating_sub(self.last_user_transcript_ns)
                >= self.config.compact_quiet_ns;
        if fraction >= hard || (fraction >= soft && idle) {
            let at_ns = self.now_ns;
            let cutoff = at_ns.saturating_sub(self.config.compact_retain_ns);
            self.compaction = Some(CompactionState {
                at_ns,
                cutoff,
                initialized: false,
                position_before: self.backend.n_past(),
                retained: Vec::new(),
                next: 0,
                retained_items: 0,
                work: Duration::ZERO,
                slices: 0,
            });
        }
    }

    pub fn compaction_slice(&mut self, budget: Duration) -> Result<(), String> {
        let Some(initialized) = self.compaction.as_ref().map(|s| s.initialized) else {
            return Ok(());
        };
        if !initialized {
            let slice_start = Instant::now();
            if self.generation.is_some() {
                self.finish_gen();
            }
            self.refresh_summary(false, false)?;
            let position_before = self.backend.n_past();
            let cutoff = self
                .compaction
                .as_ref()
                .map(|s| s.cutoff)
                .unwrap_or(self.now_ns);
            let retained: Vec<HistoryRecord> = self
                .history
                .iter()
                .filter(|r| r.t_ns >= cutoff)
                .cloned()
                .collect();
            self.backend.clear();
            self.segments.clear();
            self.kv = KvCache::new();
            self.prefix_evaluated = false;
            self.last_prefill = None;
            self.ensure_prefix()?;
            if let Some(summary) = self.latest_summary.clone() {
                let rendered = render_summary(&summary);
                self.backend
                    .eval_parts(&[Part::Text(rendered)], false, false)?;
            }
            let state = self.compaction.as_mut().expect("compaction state");
            state.initialized = true;
            state.position_before = position_before;
            state.retained = retained;
            state.work += slice_start.elapsed();
            state.slices += 1;
            return Ok(());
        }
        let mut state = self.compaction.take().expect("compaction state");
        let slice_start = Instant::now();
        let start_next = state.next;
        while state.next < state.retained.len() {
            let rec = state.retained[state.next].clone();
            let text = format!("\n[sec {:.3}] {}", secs(rec.t_ns), rec.text);
            match self.backend.eval_parts(&[Part::Text(text)], false, false) {
                Ok(_) => {
                    state.next += 1;
                    state.retained_items += 1;
                }
                Err(e) => {
                    state.work += slice_start.elapsed();
                    state.slices += 1;
                    self.last_error = Some(e.clone());
                    return Err(e);
                }
            }
            if state.next > start_next && slice_start.elapsed() >= budget {
                break;
            }
        }
        state.work += slice_start.elapsed();
        state.slices += 1;
        if state.next >= state.retained.len() {
            self.segments.sort_by_key(|s| s.lo);
            let cutoff = state.cutoff;
            self.history.retain(|r| r.t_ns >= cutoff);
            let position_after = self.backend.n_past();
            let summary_chars = self
                .latest_summary
                .as_ref()
                .map_or(0, |s| s.text.chars().count());
            self.compactions.push(CompactionReport {
                at_ns: state.at_ns,
                position_before: state.position_before,
                position_after,
                retained_items: state.retained_items,
                summary_chars,
                elapsed_ms: state.work.as_secs_f64() * 1000.0,
                slices: state.slices,
            });
        } else {
            self.compaction = Some(state);
        }
        Ok(())
    }

    fn maybe_flush_summary(&mut self) -> Result<(), String> {
        if self.pending_summary.is_empty() {
            return Ok(());
        }
        let min_t = self.pending_summary.iter().map(|p| p.0).min().unwrap_or(0);
        let max_t = self.pending_summary.iter().map(|p| p.0).max().unwrap_or(0);
        let chars: usize = self.pending_summary.iter().map(|p| p.1.len()).sum();
        let due = max_t.saturating_sub(min_t) >= self.config.summary_interval_ns
            || chars.div_ceil(4) >= SUMMARY_PENDING_TOKENS
            || self.config.summary_interval_ns == 0;
        if due {
            self.refresh_summary(true, true)?;
        }
        Ok(())
    }

    fn refresh_summary(&mut self, inject_kv: bool, allow_model: bool) -> Result<(), String> {
        let max_chars = (self.config.summary_max_tokens.max(64) as usize) * 4;
        let transcript_budget = max_chars.saturating_mul(2) / 3;
        let transcript_block = build_transcript_block(&self.transcripts, transcript_budget);
        let mut screen_budget = max_chars.saturating_sub(transcript_block.chars().count());
        if !transcript_block.is_empty() {
            screen_budget = screen_budget.saturating_sub(32);
        }
        let (fit_block, overflow, full_screen) =
            build_screen_block(&self.screen_events, screen_budget);
        let screen_block = if overflow {
            if allow_model {
                self.condense_screen_events(&transcript_block, &full_screen, screen_budget)
            } else {
                truncate_chars_keep_tail(&full_screen, screen_budget)
            }
        } else {
            fit_block
        };
        let mut summary_text = String::new();
        if !transcript_block.is_empty() {
            summary_text.push_str("[Transcripts]\n");
            summary_text.push_str(&transcript_block);
        }
        if !screen_block.is_empty() {
            if !summary_text.is_empty() {
                summary_text.push('\n');
            }
            summary_text.push_str("[Screen events]\n");
            summary_text.push_str(&screen_block);
        }
        if summary_text.is_empty() {
            self.pending_summary.clear();
            self.memory_dirty = false;
            return Ok(());
        }
        let timestamps = self
            .transcripts
            .iter()
            .chain(self.screen_events.iter())
            .map(|p| p.0);
        let first_t_ns = timestamps.clone().min().unwrap_or(0);
        let last_t_ns = timestamps.max().unwrap_or(self.now_ns);
        let record = SummaryRecord {
            text: summary_text,
            first_t_ns,
            last_t_ns,
        };
        if inject_kv {
            let rendered = render_summary(&record);
            if let Err(e) = self
                .backend
                .eval_parts(&[Part::Text(rendered)], false, false)
            {
                self.memory_dirty = true;
                return Err(e);
            }
        }
        self.latest_summary = Some(record);
        self.pending_summary.clear();
        self.memory_dirty = false;
        Ok(())
    }

    fn condense_screen_events(
        &mut self,
        transcript_block: &str,
        full_screen: &str,
        budget: usize,
    ) -> String {
        if budget == 0 {
            return String::new();
        }
        let prev = self
            .latest_summary
            .as_ref()
            .map(|s| s.text.clone())
            .unwrap_or_default();
        let question = format!(
            "{SUMMARY_PROMPT}\n\nTranscript lines:\n{}\n\nPrevious memory:\n{}\n\nScreen events:\n{}",
            truncate_chars(transcript_block, SUMMARY_INPUT_CHAR_BUDGET / 2),
            truncate_chars_keep_tail(&prev, SUMMARY_INPUT_CHAR_BUDGET / 4),
            truncate_chars_keep_tail(full_screen, SUMMARY_INPUT_CHAR_BUDGET),
        );
        match self.ask_raw(&question, self.config.summary_max_tokens, None, None) {
            Ok(answer) => {
                let condensed = truncate_chars(answer.text.trim(), budget);
                if condensed.is_empty() {
                    truncate_chars_keep_tail(full_screen, budget)
                } else {
                    condensed
                }
            }
            Err(_) => truncate_chars_keep_tail(full_screen, budget),
        }
    }

    fn pick_segment(&self, t_ns: u64, modality: Modality, exact_only: bool) -> Option<usize> {
        self.segments
            .iter()
            .position(|s| s.modality == modality && s.t_ns == t_ns)
            .or_else(|| {
                if exact_only {
                    None
                } else {
                    self.segments.iter().position(|s| s.modality == modality)
                }
            })
    }

    fn apply_shifted_remove(&mut self, a: i32, b: i32) {
        let len = b - a;
        let mut next = Vec::with_capacity(self.segments.len());
        for s in &self.segments {
            if s.hi <= a {
                next.push(*s);
            } else if s.lo >= b {
                next.push(Segment {
                    lo: s.lo - len,
                    hi: s.hi - len,
                    ..*s
                });
            } else if s.lo <= a && s.hi >= b {
                let lo = s.lo;
                let hi = s.hi - len;
                if hi > lo {
                    next.push(Segment { lo, hi, ..*s });
                }
            } else if s.lo < a {
                let lo = s.lo;
                let hi = a;
                if hi > lo {
                    next.push(Segment { lo, hi, ..*s });
                }
            } else if s.hi > b {
                let lo = a;
                let hi = s.hi - len;
                if hi > lo {
                    next.push(Segment { lo, hi, ..*s });
                }
            }
        }
        self.segments = next;
    }

    fn snapshot(&mut self) -> Option<Vec<u8>> {
        if self.backend.is_recurrent() {
            Some(self.backend.state_save())
        } else {
            None
        }
    }

    fn rollback_to(&mut self, base: i32, snap: Option<Vec<u8>>) -> bool {
        let ok = if let Some(data) = snap {
            self.backend.state_load(&data)
        } else {
            self.backend.seq_rm(base, -1)
        };
        self.backend.set_n_past(base);
        self.segments.retain(|s| s.lo < base);
        ok
    }

    fn start_decode(&mut self) -> Result<(), String> {
        self.ensure_prefix()?;
        let base = self.backend.n_past();
        let snap = self.snapshot();
        let parts = [Part::Text("<turn|>\n<|turn>model\n".to_string())];
        if let Err(e) = self.backend.eval_parts(&parts, false, true) {
            let _ = self.rollback_to(base, snap);
            return Err(e);
        }
        self.generation = Some(GenState {
            base,
            snap,
            remaining: self.config.max_new_tokens,
        });
        Ok(())
    }

    fn finish_gen(&mut self) {
        if let Some(g) = self.generation.take()
            && !self.rollback_to(g.base, g.snap)
        {
            self.last_error
                .get_or_insert_with(|| "rollback failed".to_string());
        }
    }

    pub fn decode_step(&mut self, cancel: &CancelFlag) -> DecodeStatus {
        if self.generation.is_none()
            && let Err(e) = self.start_decode()
        {
            self.last_error = Some(e);
            return DecodeStatus::Done;
        }
        let per_call = self.config.decode_tokens_per_call.max(1);
        let mut generated = 0;
        while generated < per_call {
            if cancel.is_cancelled() {
                self.finish_gen();
                return DecodeStatus::Done;
            }
            let remaining = match self.generation.as_ref() {
                Some(g) => g.remaining,
                None => return DecodeStatus::Done,
            };
            if remaining == 0 {
                self.finish_gen();
                return DecodeStatus::Done;
            }
            let tok = match self.backend.sample() {
                Ok(t) => t,
                Err(e) => {
                    self.last_error = Some(e);
                    self.finish_gen();
                    return DecodeStatus::Done;
                }
            };
            if self.backend.is_eog(tok) {
                self.finish_gen();
                return DecodeStatus::Done;
            }
            let piece = self.backend.token_piece(tok);
            if is_stop_piece(&piece) {
                self.finish_gen();
                return DecodeStatus::Done;
            }
            if let Some(g) = self.generation.as_mut() {
                g.remaining -= 1;
            }
            self.pending.push(piece);
            if let Err(e) = self.backend.decode_token(tok) {
                self.last_error = Some(e);
                self.finish_gen();
                return DecodeStatus::Done;
            }
            generated += 1;
            if self.generation.as_ref().is_some_and(|g| g.remaining == 0) {
                self.finish_gen();
                return DecodeStatus::Done;
            }
        }
        DecodeStatus::Working
    }

    pub fn ask(
        &mut self,
        question: &str,
        max_new: u32,
        cancel: Option<&CancelFlag>,
    ) -> Result<AskResult, String> {
        self.ask_with(question, max_new, cancel, None)
    }

    pub fn ask_with(
        &mut self,
        question: &str,
        max_new: u32,
        cancel: Option<&CancelFlag>,
        grammar: Option<&str>,
    ) -> Result<AskResult, String> {
        if !self.pending_summary.is_empty() || self.memory_dirty {
            self.refresh_summary(true, true)?;
        }
        self.ask_raw(question, max_new, cancel, grammar)
    }

    pub fn ask_prompt(
        &mut self,
        parts: &[Part],
        max_new: u32,
        cancel: Option<&CancelFlag>,
        grammar: Option<&str>,
        lora_scale: f32,
    ) -> Result<AskResult, String> {
        if self.generation.is_some() {
            self.finish_gen();
        }
        self.reset_context()?;
        self.backend.set_lora_scale(lora_scale)?;
        let range = self.backend.eval_parts(parts, true, true)?;
        let input_tokens = u64::try_from(range.end.saturating_sub(range.start).max(0)).unwrap_or(0);
        if let Some(grammar) = grammar
            && let Err(e) = self.backend.set_grammar(Some(grammar))
        {
            let _ = self.backend.set_grammar(None);
            return Err(e);
        }
        let mut raw: Vec<u8> = Vec::new();
        let mut output_tokens = 0u64;
        let mut err: Option<String> = None;
        for _ in 0..max_new {
            if cancel.is_some_and(|c| c.is_cancelled()) {
                break;
            }
            let tok = match self.backend.sample() {
                Ok(t) => t,
                Err(e) => {
                    err = Some(e);
                    break;
                }
            };
            if self.backend.is_eog(tok) {
                break;
            }
            let piece = self.backend.token_piece(tok);
            if is_stop_piece(&piece) {
                break;
            }
            raw.extend_from_slice(&piece);
            output_tokens += 1;
            if let Err(e) = self.backend.decode_token(tok) {
                err = Some(e);
                break;
            }
        }
        if grammar.is_some()
            && let Err(e) = self.backend.set_grammar(None)
            && err.is_none()
        {
            err = Some(e);
        }
        if let Some(e) = err {
            return Err(e);
        }
        let text = clean_answer(&String::from_utf8_lossy(&raw));
        Ok(AskResult {
            text,
            usage: AskUsage {
                input_tokens,
                cached_tokens: 0,
                output_tokens,
            },
            rollback_ok: true,
        })
    }

    fn ask_raw(
        &mut self,
        question: &str,
        max_new: u32,
        cancel: Option<&CancelFlag>,
        grammar: Option<&str>,
    ) -> Result<AskResult, String> {
        if self.generation.is_some() {
            self.finish_gen();
        }
        let had_prefix = self.prefix_evaluated;
        self.ensure_prefix()?;
        let base = self.backend.n_past();
        let snap = self.snapshot();
        let prompt = format!(
            "<turn|>\n<|turn>user\n{}<turn|>\n<|turn>model\n",
            question.trim()
        );
        let range = match self.backend.eval_parts(&[Part::Text(prompt)], false, true) {
            Ok(range) => range,
            Err(e) => {
                let _ = self.rollback_to(base, snap);
                return Err(e);
            }
        };
        let total_prompt = u64::try_from(range.end.max(0)).unwrap_or(0);
        let cached_tokens = if had_prefix {
            u64::try_from(base.max(0)).unwrap_or(0)
        } else {
            0
        };
        let input_tokens = total_prompt.saturating_sub(cached_tokens);
        if let Some(grammar) = grammar
            && let Err(e) = self.backend.set_grammar(Some(grammar))
        {
            let _ = self.rollback_to(base, snap);
            return Err(e);
        }
        let mut raw: Vec<u8> = Vec::new();
        let mut output_tokens = 0u64;
        let mut err: Option<String> = None;
        for _ in 0..max_new {
            if cancel.is_some_and(|c| c.is_cancelled()) {
                break;
            }
            let tok = match self.backend.sample() {
                Ok(t) => t,
                Err(e) => {
                    err = Some(e);
                    break;
                }
            };
            if self.backend.is_eog(tok) {
                break;
            }
            let piece = self.backend.token_piece(tok);
            if is_stop_piece(&piece) {
                break;
            }
            raw.extend_from_slice(&piece);
            output_tokens += 1;
            if let Err(e) = self.backend.decode_token(tok) {
                err = Some(e);
                break;
            }
        }
        if grammar.is_some()
            && let Err(e) = self.backend.set_grammar(None)
            && err.is_none()
        {
            err = Some(e);
        }
        let rollback_ok = self.rollback_to(base, snap);
        if let Some(e) = err {
            return Err(e);
        }
        let text = clean_answer(&String::from_utf8_lossy(&raw));
        Ok(AskResult {
            text,
            usage: AskUsage {
                input_tokens,
                cached_tokens,
                output_tokens,
            },
            rollback_ok,
        })
    }
}

pub struct Cores<B: Backend> {
    pub(crate) main: Core<B>,
    pub(crate) grounding: Core<B>,
}

impl<B: Backend> Cores<B> {
    pub fn new(main_backend: B, grounding_backend: B, config: CoreConfig) -> Self {
        Self {
            main: Core::new(main_backend, config.clone()),
            grounding: Core::new(grounding_backend, config),
        }
    }

    pub fn prefill(
        &mut self,
        items: &[TokenGroupItem],
        staged: Vec<Staged>,
    ) -> Result<(), String> {
        self.main.prefill(items, staged)
    }

    pub fn evict(&mut self, policy: &KvPolicy) -> Result<(), String> {
        self.main.evict(policy)
    }

    pub fn decode_step(&mut self, cancel: &CancelFlag) -> DecodeStatus {
        self.main.decode_step(cancel)
    }

    pub fn compaction_pending(&self) -> bool {
        self.main.compaction_pending()
    }

    pub fn compaction_slice(&mut self, budget: Duration) -> Result<(), String> {
        self.main.compaction_slice(budget)
    }

    pub fn take_compactions(&mut self) -> Vec<CompactionReport> {
        self.main.take_compactions()
    }

    pub fn take_tokens(&mut self) -> Vec<Vec<u8>> {
        self.main.take_tokens()
    }

    pub fn take_error(&mut self) -> Option<String> {
        self.main.take_error()
    }

    pub fn stats(&self) -> crate::OmniStats {
        self.main.stats()
    }

    pub fn latest_summary_text(&self) -> Option<String> {
        self.main.latest_summary_text()
    }

    pub fn set_grammar(&mut self, grammar: Option<&str>) -> Result<(), String> {
        self.main.backend_mut().set_grammar(grammar)?;
        self.grounding.backend_mut().set_grammar(grammar)
    }

    pub fn ask_with(
        &mut self,
        question: &str,
        max_new: u32,
        cancel: Option<&CancelFlag>,
        grammar: Option<&str>,
    ) -> Result<AskResult, String> {
        self.main.ask_with(question, max_new, cancel, grammar)
    }

    pub fn ask_grounding(
        &mut self,
        question: &str,
        max_new: u32,
        cancel: Option<&CancelFlag>,
        grammar: Option<&str>,
        lora_scale: f32,
        staged: Vec<Staged>,
    ) -> Result<AskResult, String> {
        let mut parts = vec![Part::Text("<|turn>user\n".to_string())];
        let mut images: Vec<(Vec<u8>, u32, u32)> = Vec::new();
        if !staged.is_empty() {
            for staged in staged {
                if let StagedPayload::Image { rgba, w, h } = staged.payload {
                    images.push((rgba, w, h));
                }
            }
        } else if let Some(last) = self.main.take_last_prefill() {
            for (_, modality, ops) in last.ops {
                if modality == Modality::Vision {
                    for part in ops {
                        if let Part::Image { rgba, w, h } = part {
                            images.push((rgba, w, h));
                        }
                    }
                }
            }
        }
        for (rgba, w, h) in images {
            parts.push(Part::Image { rgba, w, h });
        }
        parts.push(Part::Text(format!(
            "{}<turn|>\n<|turn>model\n",
            question.trim()
        )));
        self.grounding
            .ask_prompt(&parts, max_new, cancel, grammar, lora_scale)
    }
}

fn secs(t_ns: u64) -> f64 {
    t_ns as f64 / 1_000_000_000.0
}

fn is_transcript(text: &str) -> bool {
    let lower = text.trim_start().to_ascii_lowercase();
    ["user:", "lupa:", "assistant:", "voice:", "[voice]"]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

fn is_user_transcript(text: &str) -> bool {
    text.trim_start().to_ascii_lowercase().starts_with("user:")
}

fn render_summary(summary: &SummaryRecord) -> String {
    format!(
        "\n[SUMMARY sec {:.0}-{:.0}] {}\n",
        secs(summary.first_t_ns),
        secs(summary.last_t_ns),
        summary.text
    )
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    text.chars().take(max_chars).collect()
}

fn truncate_chars_keep_tail(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let skip = count - max_chars;
    text.chars().skip(skip).collect()
}

fn build_transcript_block(lines: &[(u64, String)], max_chars: usize) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut total = 0usize;
    for (t, line) in lines.iter().rev() {
        let trimmed = truncate_chars(line.trim(), 240);
        let entry = format!("[sec {:.1}] {trimmed}", secs(*t));
        let add = entry.chars().count() + 1;
        if total + add > max_chars {
            break;
        }
        total += add;
        kept.push(entry);
    }
    kept.reverse();
    kept.join("\n")
}

fn normalize_screen(text: &str) -> String {
    let trimmed = text.trim_start();
    let rest = if let Some(stripped) = trimmed.strip_prefix('[') {
        match stripped.find(']') {
            Some(end) if end <= 24 => {
                let tag = &stripped[..end];
                let timestamp_like = !tag.is_empty()
                    && tag.chars().all(|c| {
                        c.is_ascii_digit()
                            || matches!(c, 't' | '=' | 's' | 'e' | 'c' | '.' | ':' | '-' | ' ')
                    });
                if timestamp_like {
                    stripped[end + 1..].trim_start()
                } else {
                    trimmed
                }
            }
            _ => trimmed,
        }
    } else {
        trimmed
    };
    let rest = if let Some(tail) = rest.strip_prefix('t') {
        let digits = tail.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 {
            tail[digits..].trim_start()
        } else {
            rest
        }
    } else {
        rest
    };
    rest.to_ascii_lowercase()
}

fn build_screen_block(events: &[(u64, String)], max_chars: usize) -> (String, bool, String) {
    let mut total = 0usize;
    let mut full = String::new();
    for (i, (t, text)) in events.iter().enumerate() {
        let trimmed = truncate_chars(text.trim(), 240);
        let entry = format!("[sec {:.1}] {trimmed}", secs(*t));
        let add = entry.chars().count() + if i == 0 { 0 } else { 1 };
        total += add;
        if i > 0 {
            full.push('\n');
        }
        full.push_str(&entry);
    }
    if total <= max_chars {
        (full.clone(), false, full)
    } else {
        (String::new(), true, full)
    }
}

fn modality_order(m: Modality) -> u8 {
    match m {
        Modality::Audio => 0,
        Modality::Vision => 1,
        Modality::Text => 2,
    }
}

fn is_stop_piece(piece: &[u8]) -> bool {
    const STOPS: [&[u8]; 3] = [b"<turn|>", b"<end_of_turn>", b"<|im_end|>"];
    STOPS.iter().any(|needle| contains(piece, needle))
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack.windows(needle.len()).any(|w| w == needle)
}

fn clean_answer(raw: &str) -> String {
    let mut s = raw;
    if let Some(start) = s.find("<|channel>thought")
        && let Some(rel) = s[start..].find("<channel|>")
    {
        let end = start + rel + "<channel|>".len();
        s = &s[end..];
    }
    s.trim().to_string()
}

pub(crate) fn resample_linear(input: &[f32], from_hz: u32, to_hz: u32) -> Vec<f32> {
    if input.is_empty() || from_hz == 0 || to_hz == 0 {
        return Vec::new();
    }
    if from_hz == to_hz {
        return input.to_vec();
    }
    let n_out = (input.len() as u64 * to_hz as u64 / from_hz as u64) as usize;
    let mut out = Vec::with_capacity(n_out.max(1));
    let ratio = from_hz as f64 / to_hz as f64;
    for i in 0..n_out {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = input.get(idx).copied().unwrap_or(0.0);
        let b = input.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::PosRange;
    use lupa_stream::Modality;

    struct FakeBackend {
        pos: i32,
        n_ctx: u32,
        clears: usize,
        shift: bool,
        recurrent: bool,
        kv: Vec<i32>,
        evals: Vec<(Vec<Part>, bool, bool)>,
        rms: Vec<(i32, i32)>,
        adds: Vec<(i32, i32, i32)>,
        saves: usize,
        loads: usize,
        tokens: Vec<u32>,
        pieces: std::collections::HashMap<u32, Vec<u8>>,
        gen_idx: usize,
        decoded: Vec<u32>,
        snapshot_mem: Vec<i32>,
        grammars: Vec<Option<String>>,
        lora_scales: Vec<f32>,
        last_image_tokens: u32,
    }

    impl FakeBackend {
        fn new() -> Self {
            let mut pieces = std::collections::HashMap::new();
            pieces.insert(1, b"hello ".to_vec());
            pieces.insert(2, b"world".to_vec());
            pieces.insert(3, b"thinking".to_vec());
            Self {
                pos: 0,
                n_ctx: 4096,
                clears: 0,
                shift: false,
                recurrent: false,
                kv: Vec::new(),
                evals: Vec::new(),
                rms: Vec::new(),
                adds: Vec::new(),
                saves: 0,
                loads: 0,
                tokens: vec![1, 2, 0],
                pieces,
                gen_idx: 0,
                decoded: Vec::new(),
                snapshot_mem: Vec::new(),
                grammars: Vec::new(),
                lora_scales: Vec::new(),
                last_image_tokens: 0,
            }
        }

        fn last_eval_text(&self) -> String {
            self.evals
                .last()
                .map(|(parts, _, _)| {
                    parts
                        .iter()
                        .filter_map(|p| match p {
                            Part::Text(t) => Some(t.clone()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join("")
                })
                .unwrap_or_default()
        }
    }

    impl Backend for FakeBackend {
        fn audio_rate(&self) -> u32 {
            16000
        }
        fn n_ctx(&self) -> u32 {
            self.n_ctx
        }
        fn last_image_tokens(&self) -> u32 {
            self.last_image_tokens
        }
        fn can_shift(&self) -> bool {
            self.shift
        }
        fn is_recurrent(&self) -> bool {
            self.recurrent
        }
        fn eval_parts(
            &mut self,
            parts: &[Part],
            add_special: bool,
            logits_last: bool,
        ) -> Result<PosRange, String> {
            self.evals.push((parts.to_vec(), add_special, logits_last));
            if self.pos > 0 && !self.kv.is_empty() {
                let last = *self.kv.iter().max().expect("kv max");
                assert_eq!(
                    last,
                    self.pos - 1,
                    "non-consecutive kv tail: last={last} pos={}",
                    self.pos
                );
            }
            if logits_last {
                self.gen_idx = 0;
            }
            let start = self.pos;
            let mut count = if add_special { 1 } else { 0 };
            for p in parts {
                count += match p {
                    Part::Text(t) => t.len().div_ceil(4).max(1) as i32,
                    Part::Audio(pcm) => (pcm.len() / 640) as i32,
                    Part::Image { w, h, .. } => {
                        let tokens = (w.div_ceil(14) * h.div_ceil(14)) as i32;
                        self.last_image_tokens = tokens as u32;
                        tokens
                    }
                };
            }
            for _ in 0..count {
                self.kv.push(self.pos);
                self.pos += 1;
            }
            Ok(PosRange {
                start,
                end: self.pos,
            })
        }
        fn sample(&mut self) -> Result<u32, String> {
            let tok = self.tokens.get(self.gen_idx).copied().unwrap_or(0);
            self.gen_idx += 1;
            Ok(tok)
        }
        fn set_grammar(&mut self, grammar: Option<&str>) -> Result<(), String> {
            self.grammars.push(grammar.map(str::to_string));
            Ok(())
        }
        fn set_lora_scale(&mut self, scale: f32) -> Result<(), String> {
            self.lora_scales.push(scale);
            Ok(())
        }
        fn token_piece(&self, tok: u32) -> Vec<u8> {
            self.pieces.get(&tok).cloned().unwrap_or_default()
        }
        fn is_eog(&self, tok: u32) -> bool {
            tok == 0
        }
        fn decode_token(&mut self, tok: u32) -> Result<(), String> {
            self.decoded.push(tok);
            self.kv.push(self.pos);
            self.pos += 1;
            Ok(())
        }
        fn seq_rm(&mut self, start: i32, end: i32) -> bool {
            self.rms.push((start, end));
            let end = if end < 0 { i32::MAX } else { end };
            self.kv.retain(|p| !(*p >= start && *p < end));
            true
        }
        fn seq_add(&mut self, start: i32, end: i32, delta: i32) {
            self.adds.push((start, end, delta));
            let end = if end < 0 { i32::MAX } else { end };
            for p in self.kv.iter_mut() {
                if *p >= start && *p < end {
                    *p += delta;
                }
            }
        }
        fn n_past(&self) -> i32 {
            self.pos
        }
        fn set_n_past(&mut self, pos: i32) {
            self.pos = pos;
        }
        fn seq_pos_max(&self) -> i32 {
            self.kv.iter().max().copied().unwrap_or(-1)
        }
        fn state_save(&mut self) -> Vec<u8> {
            self.saves += 1;
            self.snapshot_mem = self.kv.clone();
            self.snapshot_mem
                .iter()
                .flat_map(|p| p.to_le_bytes())
                .collect()
        }
        fn state_load(&mut self, data: &[u8]) -> bool {
            self.loads += 1;
            self.kv = data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| i32::from_le_bytes(*c))
                .collect();
            true
        }
        fn clear(&mut self) {
            self.clears += 1;
            self.kv.clear();
            self.pos = 0;
        }
    }

    fn item(t_ns: u64, modality: Modality, tokens: u32) -> TokenGroupItem {
        TokenGroupItem {
            t_ns,
            modality,
            tokens,
        }
    }

    fn staged(t_ns: u64, payload: StagedPayload) -> Staged {
        Staged { t_ns, payload }
    }

    fn cancel_flag() -> CancelFlag {
        CancelFlag::new()
    }

    #[test]
    fn prefill_orders_parts_by_timestamp_and_tracks_spans() {
        let mut core = Core::new(FakeBackend::new(), CoreConfig::default());
        let items = vec![
            item(500_000_000, Modality::Text, 2),
            item(0, Modality::Audio, 25),
            item(200_000_000, Modality::Vision, 4),
        ];
        let staged = vec![
            staged(
                500_000_000,
                StagedPayload::Text("screen shows Save button".to_string()),
            ),
            staged(
                200_000_000,
                StagedPayload::Image {
                    rgba: vec![255; 4 * 4 * 4],
                    w: 4,
                    h: 4,
                },
            ),
            staged(
                0,
                StagedPayload::Audio {
                    pcm: vec![0.5; 8000],
                    rate_hz: 8000,
                },
            ),
        ];
        core.prefill(&items, staged).unwrap();
        let evals = &core.backend().evals;
        assert_eq!(evals.len(), 4);
        assert!(evals[0].1);
        assert!(
            evals[0].0[0]
                == Part::Text(format!(
                    "<|turn>system\n{}<turn|>\n<|turn>user\n",
                    SYSTEM_PROMPT
                ))
        );
        assert!(!evals[1].1);
        assert_eq!(
            evals[1].0[0],
            Part::Text("\n[sec 0.000] [audio] ".to_string())
        );
        match &evals[1].0[1] {
            Part::Audio(pcm) => assert_eq!(pcm.len(), 16000),
            other => panic!("expected audio, got {other:?}"),
        }
        assert_eq!(
            evals[2].0[0],
            Part::Text("\n[sec 0.200] [screen] ".to_string())
        );
        assert_eq!(
            evals[3].0[0],
            Part::Text("\n[sec 0.500] screen shows Save button".to_string())
        );
        assert_eq!(core.segments().len(), 3);
        let prefix_text = format!("<|turn>system\n{}<turn|>\n<|turn>user\n", SYSTEM_PROMPT);
        let prefix_tokens = prefix_text.len().div_ceil(4) as i32 + 1;
        let first = core.segments()[0];
        assert_eq!(first.modality, Modality::Audio);
        assert_eq!(first.t_ns, 0);
        assert_eq!(first.lo, prefix_tokens);
        for pair in core.segments().windows(2) {
            assert_eq!(pair[0].hi, pair[1].lo);
        }
        assert_eq!(core.kv.total_tokens(), 31);
        assert_eq!(core.kv.len(), 3);
    }

    #[test]
    fn placeholders_when_payload_missing() {
        let mut core = Core::new(FakeBackend::new(), CoreConfig::default());
        let items = vec![
            item(0, Modality::Audio, 25),
            item(1_000_000_000, Modality::Vision, 10),
            item(2_000_000_000, Modality::Text, 1),
        ];
        core.prefill(&items, Vec::new()).unwrap();
        let texts: Vec<String> = core
            .backend()
            .evals
            .iter()
            .skip(1)
            .map(|(p, _, _)| match &p[0] {
                Part::Text(t) => t.clone(),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(texts[0], "\n[sec 0.000] [audio]");
        assert_eq!(texts[1], "\n[sec 1.000] [screen]");
        assert_eq!(texts[2], "\n[sec 2.000] [text]");
    }

    #[test]
    fn evict_sparse_positions_without_shift() {
        let mut core = Core::new(FakeBackend::new(), CoreConfig::default());
        core.prefill(
            &[item(0, Modality::Audio, 25)],
            vec![staged(
                0,
                StagedPayload::Audio {
                    pcm: vec![0.1; 16000],
                    rate_hz: 16000,
                },
            )],
        )
        .unwrap();
        let old_seg = core.segments()[0];
        core.prefill(
            &[item(2_000_000_000, Modality::Audio, 25)],
            vec![staged(
                2_000_000_000,
                StagedPayload::Audio {
                    pcm: vec![0.2; 16000],
                    rate_hz: 16000,
                },
            )],
        )
        .unwrap();
        let new_seg = core.segments()[1];
        let before_past = core.backend().n_past();
        let policy = KvPolicy {
            sink_tokens: 0,
            text_audio_window_ns: 1_000_000_000,
            vision_window_ns: 1_000_000_000,
            hard_cap_tokens: 10_000,
        };
        core.evict_at(3_000_000_000, &policy).unwrap();
        let backend = core.backend();
        assert_eq!(backend.rms.len(), 1);
        assert_eq!(backend.rms[0], (old_seg.lo, old_seg.hi));
        assert!(backend.adds.is_empty());
        assert_eq!(backend.n_past(), before_past);
        assert_eq!(core.segments().len(), 1);
        assert_eq!(core.segments()[0].lo, new_seg.lo);
        assert_eq!(core.segments()[0].hi, new_seg.hi);
        assert_eq!(core.kv.total_tokens(), 25);
    }

    #[test]
    fn evict_shifts_positions_when_can_shift() {
        let mut core = Core::new(FakeBackend::new(), CoreConfig::default());
        core.backend_mut().shift = true;
        core.prefill(
            &[item(0, Modality::Audio, 25)],
            vec![staged(
                0,
                StagedPayload::Audio {
                    pcm: vec![0.1; 16000],
                    rate_hz: 16000,
                },
            )],
        )
        .unwrap();
        let old_seg = core.segments()[0];
        core.prefill(
            &[item(2_000_000_000, Modality::Audio, 25)],
            vec![staged(
                2_000_000_000,
                StagedPayload::Audio {
                    pcm: vec![0.2; 16000],
                    rate_hz: 16000,
                },
            )],
        )
        .unwrap();
        let new_seg = core.segments()[1];
        let before_past = core.backend().n_past();
        let policy = KvPolicy {
            sink_tokens: 0,
            text_audio_window_ns: 1_000_000_000,
            vision_window_ns: 1_000_000_000,
            hard_cap_tokens: 10_000,
        };
        core.evict_at(3_000_000_000, &policy).unwrap();
        let len = old_seg.hi - old_seg.lo;
        assert_eq!(core.backend().rms, vec![(old_seg.lo, old_seg.hi)]);
        assert_eq!(core.backend().adds, vec![(old_seg.hi, -1, -len)]);
        assert_eq!(core.backend().n_past(), before_past - len);
        assert_eq!(core.segments().len(), 1);
        assert_eq!(core.segments()[0].lo, new_seg.lo - len);
        assert_eq!(core.segments()[0].hi, new_seg.hi - len);
    }

    #[test]
    fn ask_rolls_back_and_repeats() {
        let mut core = Core::new(FakeBackend::new(), CoreConfig::default());
        core.prefill(
            &[item(1_000_000_000, Modality::Text, 5)],
            vec![staged(
                1_000_000_000,
                StagedPayload::Text("hello".to_string()),
            )],
        )
        .unwrap();
        core.refresh_summary(true, true).unwrap();
        let base = core.backend().n_past();
        let segs_before = core.segments().to_vec();
        let a = core.ask("where is the Save button?", 8, None).unwrap();
        assert_eq!(a.text, "hello world");
        assert_eq!(a.usage.output_tokens, 2);
        assert!(a.rollback_ok);
        assert_eq!(core.backend().n_past(), base);
        assert_eq!(core.segments(), segs_before.as_slice());
        assert_eq!(
            core.backend().last_eval_text(),
            "<turn|>\n<|turn>user\nwhere is the Save button?<turn|>\n<|turn>model\n"
        );
        let rms = core.backend().rms.clone();
        assert_eq!(rms.last().copied(), Some((base, -1)));
        let b = core.ask("where is the Save button?", 8, None).unwrap();
        assert_eq!(b.text, "hello world");
        assert_eq!(core.backend().n_past(), base);
        assert_eq!(core.backend().rms.len(), 2);
        assert_eq!(core.backend().rms[1], (base, -1));
    }

    #[test]
    fn ask_usage_counts_full_prompt_and_cached_prefix() {
        let mut core = Core::new(FakeBackend::new(), CoreConfig::default());
        let question = "click Save";
        let prefix = format!(
            "<|turn>system\n{}<turn|>\n<|turn>user\n",
            SYSTEM_PROMPT
        );
        let prompt = format!(
            "<turn|>\n<|turn>user\n{}<turn|>\n<|turn>model\n",
            question.trim()
        );
        let prefix_tokens = prefix.len().div_ceil(4) as u64 + 1;
        let prompt_tokens = prompt.len().div_ceil(4) as u64;
        let total = prefix_tokens + prompt_tokens;
        let first = core.ask(question, 8, None).unwrap();
        assert_eq!(first.usage.cached_tokens, 0);
        assert_eq!(first.usage.input_tokens + first.usage.cached_tokens, total);
        assert_eq!(first.usage.output_tokens, 2);
        let second = core.ask(question, 8, None).unwrap();
        assert_eq!(second.usage.cached_tokens, prefix_tokens);
        assert_eq!(second.usage.input_tokens, prompt_tokens);
        assert_eq!(second.usage.input_tokens + second.usage.cached_tokens, total);
        assert_eq!(second.usage.output_tokens, 2);
    }

    #[cfg(all(feature = "llama", lupa_has_llama))]
    #[test]
    #[ignore]
    fn real_ask_usage_matches_tokenized_prompt() {
        use crate::Config;
        use crate::llama::LlamaBackend;
        let config = Config {
            n_gpu_layers: 0,
            n_ctx: 512,
            threads: 4,
            ..Config::default()
        };
        let backend = LlamaBackend::load(&config).expect("load llama");
        let mut core = Core::new(backend, CoreConfig::default());
        let question = "Reply with one word: ok";
        let prefix = format!("<|turn>system\n{}<turn|>\n<|turn>user\n", SYSTEM_PROMPT);
        let prompt = format!(
            "<turn|>\n<|turn>user\n{}<turn|>\n<|turn>model\n",
            question.trim()
        );
        let full = format!("{prefix}{prompt}");
        let tokenized = core.backend().count_tokens(&full, true) as u64;
        let first = core.ask(question, 4, None).unwrap();
        assert_eq!(
            first.usage.input_tokens + first.usage.cached_tokens,
            tokenized
        );
        assert_eq!(first.usage.cached_tokens, 0);
        let second = core.ask(question, 4, None).unwrap();
        assert_eq!(
            second.usage.input_tokens + second.usage.cached_tokens,
            tokenized
        );
        assert!(second.usage.cached_tokens > 0);
    }

    #[test]
    fn scale_zero_identity_main_only() {
        let items = [item(0, Modality::Text, 3)];
        let staged = || vec![staged(0, StagedPayload::Text("tick".to_string()))];
        let mut single = Core::new(FakeBackend::new(), CoreConfig::default());
        single.prefill(&items, staged()).unwrap();
        let expected = single.ask_with("hello", 4, None, None).unwrap();
        let mut cores = Cores::new(
            FakeBackend::new(),
            FakeBackend::new(),
            CoreConfig::default(),
        );
        cores.prefill(&items, staged()).unwrap();
        let result = cores.ask_with("hello", 4, None, None).unwrap();
        assert_eq!(result, expected);
        assert_eq!(cores.main.backend().evals, single.backend().evals);
        assert!(cores.main.backend().lora_scales.is_empty());
        assert!(cores.grounding.backend().evals.is_empty());
        assert_eq!(cores.grounding.backend().clears, 0);
    }

    #[test]
    fn grounding_uses_second_context_and_leaves_main_untouched() {
        let mut cores = Cores::new(
            FakeBackend::new(),
            FakeBackend::new(),
            CoreConfig::default(),
        );
        cores
            .prefill(
                &[item(0, Modality::Vision, 1)],
                vec![staged(
                    0,
                    StagedPayload::Image {
                        rgba: vec![255; 4 * 4 * 4],
                        w: 4,
                        h: 4,
                    },
                )],
            )
            .unwrap();
        let main_evals = cores.main.backend().evals.len();
        let main_past = cores.main.backend().n_past();
        let main_clears = cores.main.backend().clears;
        let result = cores
            .ask_grounding("hello", 4, None, None, 1.0, Vec::new())
            .unwrap();
        assert_eq!(result.text, "hello world");
        assert_eq!(cores.main.backend().evals.len(), main_evals);
        assert_eq!(cores.main.backend().n_past(), main_past);
        assert_eq!(cores.main.backend().clears, main_clears);
        assert!(cores.main.backend().lora_scales.is_empty());
        assert_eq!(cores.grounding.backend().clears, 1);
        assert_eq!(cores.grounding.backend().lora_scales, vec![1.0]);
        let (parts, add_special, logits_last) = cores.grounding.backend().evals.last().unwrap();
        assert!(*add_special);
        assert!(*logits_last);
        assert_eq!(parts[0], Part::Text("<|turn>user\n".to_string()));
        assert!(matches!(parts[1], Part::Image { .. }));
        assert_eq!(
            parts[2],
            Part::Text("hello<turn|>\n<|turn|model\n".to_string())
        );
    }

    #[test]
    fn ask_uses_state_snapshot_for_recurrent_model() {
        let mut core = Core::new(FakeBackend::new(), CoreConfig::default());
        core.backend_mut().recurrent = true;
        core.prefill(
            &[item(1_000_000_000, Modality::Text, 5)],
            vec![staged(
                1_000_000_000,
                StagedPayload::Text("hello".to_string()),
            )],
        )
        .unwrap();
        core.refresh_summary(true, true).unwrap();
        let base = core.backend().n_past();
        let kv_before = core.backend().kv.clone();
        let a = core.ask("question", 8, None).unwrap();
        assert_eq!(a.text, "hello world");
        assert!(a.rollback_ok);
        assert_eq!(core.backend().saves, 1);
        assert_eq!(core.backend().loads, 1);
        assert_eq!(core.backend().n_past(), base);
        assert_eq!(core.backend().kv, kv_before);
        assert!(core.backend().rms.is_empty());
    }

    #[test]
    fn ask_with_grammar_sets_clears_and_disables_thinking() {
        let grammar = r#"root ::= "done""#;
        let mut core = Core::new(FakeBackend::new(), CoreConfig::default());
        let result = core.ask_with("press save", 4, None, Some(grammar)).unwrap();
        assert_eq!(result.text, "hello world");
        assert!(result.rollback_ok);
        let backend = core.backend();
        assert_eq!(backend.grammars, vec![Some(grammar.to_string()), None]);
        let prompt = backend.last_eval_text();
        assert!(prompt.contains("<|turn>model\n"));
        assert!(!prompt.contains("<|think|>"));
        assert!(!prompt.contains("<|channel>thought"));
        let plain = core.ask("plain", 4, None).unwrap();
        assert_eq!(plain.text, "hello world");
        assert_eq!(core.backend().grammars.len(), 2);
    }

    #[test]
    fn decode_streams_tokens_and_cancel_rolls_back() {
        let mut core = Core::new(FakeBackend::new(), CoreConfig::default());
        core.prefill(
            &[item(0, Modality::Text, 3)],
            vec![staged(0, StagedPayload::Text("tick".to_string()))],
        )
        .unwrap();
        let base = core.backend().n_past();
        let cancel = cancel_flag();
        assert_eq!(core.decode_step(&cancel), DecodeStatus::Working);
        let t1 = core.take_tokens();
        assert_eq!(t1, vec![b"hello ".to_vec()]);
        assert_eq!(core.decode_step(&cancel), DecodeStatus::Working);
        let t2 = core.take_tokens();
        assert_eq!(t2, vec![b"world".to_vec()]);
        assert_eq!(core.decode_step(&cancel), DecodeStatus::Done);
        assert!(core.take_tokens().is_empty());
        assert_eq!(core.backend().n_past(), base);
        assert_eq!(core.backend().rms.last().copied(), Some((base, -1)));
    }

    #[test]
    fn decode_cancel_checked_between_tokens() {
        let mut core = Core::new(FakeBackend::new(), CoreConfig::default());
        core.prefill(
            &[item(0, Modality::Text, 3)],
            vec![staged(0, StagedPayload::Text("tick".to_string()))],
        )
        .unwrap();
        let base = core.backend().n_past();
        let cancel = cancel_flag();
        assert_eq!(core.decode_step(&cancel), DecodeStatus::Working);
        assert_eq!(core.take_tokens().len(), 1);
        cancel.cancel();
        assert_eq!(core.decode_step(&cancel), DecodeStatus::Done);
        assert!(core.take_tokens().is_empty());
        assert_eq!(core.backend().n_past(), base);
        assert_eq!(core.backend().decoded.len(), 1);
        cancel.reset();
        assert_eq!(core.decode_step(&cancel), DecodeStatus::Working);
        assert_eq!(core.take_tokens(), vec![b"hello ".to_vec()]);
    }

    #[test]
    fn resample_linear_halves_length() {
        let out = resample_linear(&[0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0], 16000, 8000);
        assert_eq!(out.len(), 4);
        assert!(out[0].abs() < 1e-6);
    }

    #[test]
    fn summaries_include_transcripts_then_screen_events() {
        let config = CoreConfig {
            summary_interval_ns: 1_000_000_000,
            ..CoreConfig::default()
        };
        let mut core = Core::new(FakeBackend::new(), config);
        core.prefill(
            &[item(0, Modality::Text, 5)],
            vec![staged(
                0,
                StagedPayload::Text("user: Project Phoenix".to_string()),
            )],
        )
        .unwrap();
        core.prefill(
            &[item(1_000_000_000, Modality::Text, 5)],
            vec![staged(
                1_000_000_000,
                StagedPayload::Text("[t=1] screen: Save button bottom right".to_string()),
            )],
        )
        .unwrap();
        let policy = KvPolicy {
            sink_tokens: 0,
            text_audio_window_ns: 1_000_000_000,
            vision_window_ns: 1_000_000_000,
            hard_cap_tokens: 100_000,
        };
        core.evict_at(10_000_000_000, &policy).unwrap();
        let summary = core
            .latest_summary
            .as_ref()
            .expect("summary generated on eviction");
        let tpos = summary
            .text
            .find("[Transcripts]")
            .expect("transcript section");
        let spos = summary
            .text
            .find("[Screen events]")
            .expect("screen section");
        assert!(tpos < spos, "transcripts must precede screen events");
        assert!(summary.text.contains("user: Project Phoenix"));
        assert!(
            summary
                .text
                .contains("[sec 1.0] [t=1] screen: Save button bottom right")
        );
        assert!(
            core.transcripts
                .iter()
                .any(|(_, t)| t == "user: Project Phoenix")
        );
        let injected = core
            .backend()
            .evals
            .iter()
            .any(|(parts, _, _)| match parts.first() {
                Some(Part::Text(t)) => {
                    t.contains("[SUMMARY sec 0-1]")
                        && t.contains("Project Phoenix")
                        && t.contains("Save button bottom right")
                }
                _ => false,
            });
        assert!(injected, "summary text was not injected into KV");
    }

    #[test]
    fn summary_overflow_uses_prompt_and_keeps_transcripts_verbatim() {
        let config = CoreConfig {
            summary_max_tokens: 64,
            ..CoreConfig::default()
        };
        let mut core = Core::new(FakeBackend::new(), config);
        core.prefill(
            &[item(0, Modality::Text, 5)],
            vec![staged(
                0,
                StagedPayload::Text("user: keep this transcript".to_string()),
            )],
        )
        .unwrap();
        for i in 0..6u64 {
            let t_ns = (i + 1) * 1_000_000_000;
            let text = format!(
                "[t={}] screen changed event number {i} with enough words to overflow",
                i + 1
            );
            core.prefill(
                &[item(t_ns, Modality::Text, 5)],
                vec![staged(t_ns, StagedPayload::Text(text))],
            )
            .unwrap();
        }
        core.refresh_summary(true, true).unwrap();
        let prompt = core
            .backend()
            .evals
            .iter()
            .filter_map(|(parts, _, logits)| {
                if *logits
                    && let Some(Part::Text(t)) = parts.first()
                    && t.contains("rolling memory")
                {
                    return Some(t.clone());
                }
                None
            })
            .find(|t| t.contains("Screen events:"))
            .expect("overflow prompt");
        assert!(prompt.contains("verbatim"));
        assert!(prompt.contains("user: keep this transcript"));
        assert!(prompt.contains("screen changed event number"));
        let summary = core.latest_summary.as_ref().expect("summary");
        assert!(summary.text.contains("user: keep this transcript"));
        assert!(summary.text.contains("hello world"));
        assert!(summary.text.find("[Transcripts]") < summary.text.find("[Screen events]"));
    }

    #[test]
    fn compaction_triggers_and_preserves_summary_and_recent_items() {
        let config = CoreConfig {
            compact_soft_fraction: 0.5,
            compact_hard_fraction: 0.99,
            compact_quiet_ns: 0,
            compact_retain_ns: 5_000_000_000,
            summary_interval_ns: 3_600_000_000_000,
            ..CoreConfig::default()
        };
        let mut backend = FakeBackend::new();
        backend.n_ctx = 1200;
        let mut core = Core::new(backend, config);
        let mut trigger_tick = None;
        for t in 0..160u64 {
            let t_ns = t * 1_000_000_000;
            let text = format!("user: tick {t}");
            core.prefill(
                &[item(t_ns, Modality::Text, 5)],
                vec![staged(t_ns, StagedPayload::Text(text))],
            )
            .unwrap();
            if core.compaction_pending() {
                core.compaction_slice(Duration::ZERO).unwrap();
                assert!(core.compaction_pending());
                let mid = core.ask("mid compaction", 4, None).unwrap();
                assert_eq!(mid.text, "hello world");
                while core.compaction_pending() {
                    core.compaction_slice(Duration::ZERO).unwrap();
                }
                trigger_tick = Some(t);
                break;
            }
        }
        let trigger = trigger_tick.expect("compaction triggered");
        let report = core.compactions()[0].clone();
        assert!(report.position_before >= 600);
        assert!(report.position_after < report.position_before);
        assert_eq!(report.retained_items, 6);
        assert!(report.slices > 1);
        assert!(report.summary_chars > 0);
        assert!(report.elapsed_ms >= 0.0);
        assert_eq!(core.backend().clears, 1);
        let summary = core.latest_summary.as_ref().expect("summary");
        assert!(summary.text.contains(&format!("user: tick {trigger}")));
        assert_eq!(core.history.len(), 6);
        assert!(
            core.history
                .iter()
                .all(|r| r.t_ns >= (trigger - 5) * 1_000_000_000)
        );
        let prefix_idx = core
            .backend()
            .evals
            .iter()
            .rposition(|(_, add_special, _)| *add_special)
            .expect("prefix re-prefill");
        let after_prefix = &core.backend().evals[prefix_idx + 1..];
        assert!(
            matches!(after_prefix[0].0.first(), Some(Part::Text(t)) if t.contains("[SUMMARY") && t.contains(&format!("user: tick {trigger}")))
        );
        for kept in (trigger - 5)..=trigger {
            let needle = format!("[sec {}.000] user: tick {kept}", kept);
            assert!(
                after_prefix.iter().any(|(parts, _, _)| {
                    matches!(parts.first(), Some(Part::Text(t)) if t.contains(&needle))
                }),
                "missing retained item {needle}"
            );
        }
        assert!(core.backend().n_past() < 600);
    }

    #[test]
    fn eviction_during_sliced_compaction_keeps_tail_consecutive() {
        let config = CoreConfig {
            compact_soft_fraction: 0.3,
            compact_hard_fraction: 0.99,
            compact_quiet_ns: 0,
            compact_retain_ns: 2_000_000_000,
            summary_interval_ns: 3_600_000_000_000,
            ..CoreConfig::default()
        };
        let mut backend = FakeBackend::new();
        backend.n_ctx = 400;
        let mut core = Core::new(backend, config);
        let policy = KvPolicy {
            sink_tokens: 0,
            text_audio_window_ns: 1_000_000_000,
            vision_window_ns: 1_000_000_000,
            hard_cap_tokens: 100_000,
        };
        let mut t = 0u64;
        while !core.compaction_pending() && t < 100 {
            let t_ns = t * 1_000_000_000;
            let text = format!("screen tick {t}");
            core.prefill(
                &[item(t_ns, Modality::Text, 5)],
                vec![staged(t_ns, StagedPayload::Text(text))],
            )
            .unwrap();
            t += 1;
        }
        assert!(core.compaction_pending());
        core.compaction_slice(Duration::ZERO).unwrap();
        let mut saw_pending_after_slice = false;
        while core.compaction_pending() && t < 200 {
            let t_ns = t * 1_000_000_000;
            let text = format!("new tick {t}");
            core.prefill(
                &[item(t_ns, Modality::Text, 5)],
                vec![staged(t_ns, StagedPayload::Text(text))],
            )
            .unwrap();
            core.evict_at(t_ns, &policy).unwrap();
            core.compaction_slice(Duration::ZERO).unwrap();
            if core.compaction_pending() {
                saw_pending_after_slice = true;
            }
            t += 1;
        }
        assert!(saw_pending_after_slice);
        assert!(!core.compactions().is_empty());
    }

    #[test]
    fn soft_compaction_waits_for_idle_and_hard_trigger_ignores_it() {
        let config = CoreConfig {
            compact_soft_fraction: 0.3,
            compact_hard_fraction: 0.9,
            compact_quiet_ns: 5_000_000_000,
            compact_retain_ns: 10_000_000_000,
            ..CoreConfig::default()
        };
        let mut backend = FakeBackend::new();
        backend.n_ctx = 400;
        let mut core = Core::new(backend, config);
        let mut saw_soft_blocked = false;
        let mut triggered_at = None;
        for t in 0..80u64 {
            let t_ns = t * 1_000_000_000;
            let text = format!("user: recent {t}");
            core.prefill(
                &[item(t_ns, Modality::Text, 5)],
                vec![staged(t_ns, StagedPayload::Text(text))],
            )
            .unwrap();
            let pos = core.stats().n_past;
            if core.compaction_pending() {
                triggered_at = Some((t, pos));
                break;
            }
            if (120..360).contains(&pos) {
                saw_soft_blocked = true;
            }
        }
        let (t, pos) = triggered_at.expect("hard trigger");
        assert!(saw_soft_blocked);
        assert!(pos >= 360, "hard trigger at {pos} on tick {t}");
    }

    #[test]
    fn soft_compaction_waits_for_decode_idle() {
        let config = CoreConfig {
            compact_soft_fraction: 0.3,
            compact_hard_fraction: 0.99,
            compact_quiet_ns: 0,
            compact_retain_ns: 10_000_000_000,
            ..CoreConfig::default()
        };
        let mut backend = FakeBackend::new();
        backend.n_ctx = 400;
        let mut core = Core::new(backend, config);
        for t in 0..60u64 {
            let t_ns = t * 1_000_000_000;
            let text = format!("screen state {t}");
            core.prefill(
                &[item(t_ns, Modality::Text, 5)],
                vec![staged(t_ns, StagedPayload::Text(text))],
            )
            .unwrap();
            let pos = core.stats().n_past;
            if pos >= 120 {
                core.generation = Some(GenState {
                    base: pos,
                    snap: None,
                    remaining: 4,
                });
                core.prefill(
                    &[item(t_ns + 1_000_000_000, Modality::Text, 5)],
                    vec![staged(
                        t_ns + 1_000_000_000,
                        StagedPayload::Text("screen busy".to_string()),
                    )],
                )
                .unwrap();
                assert!(!core.compaction_pending());
                core.generation = None;
                core.prefill(
                    &[item(t_ns + 2_000_000_000, Modality::Text, 5)],
                    vec![staged(
                        t_ns + 2_000_000_000,
                        StagedPayload::Text("screen idle".to_string()),
                    )],
                )
                .unwrap();
                assert!(core.compaction_pending());
                break;
            }
        }
        assert!(core.compaction_pending());
    }
}
