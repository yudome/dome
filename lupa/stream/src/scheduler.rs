use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::event::{ControlAction, Event, crop_tokens};

pub const BASE_TICK_NS: u64 = 40_000_000;
pub const MACRO_WINDOW_NS: u64 = 1_000_000_000;
pub const AUDIO_TOK_PER_SEC_QWEN: u32 = 25;
pub const AUDIO_TOK_PER_SEC_GEMMA4: u32 = 25;
pub const AUDIO_TOK_PER_SEC_MINICPM: u32 = 10;
pub const DEFAULT_SINK_TOKENS: u32 = 256;
pub const DEFAULT_TEXT_AUDIO_WINDOW_NS: u64 = 60_000_000_000;
pub const DEFAULT_VISION_WINDOW_NS: u64 = 15_000_000_000;
pub const DEFAULT_HARD_CAP_TOKENS: u32 = 8192;
pub const INK_TOKENS: u32 = 1;

#[derive(Clone, Debug, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub fn reset(&self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Modality {
    Audio,
    Text,
    Vision,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenGroupItem {
    pub t_ns: u64,
    pub modality: Modality,
    pub tokens: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamTokens {
    pub audio: u64,
    pub text: u64,
    pub vision: u64,
}

impl StreamTokens {
    pub fn total(&self) -> u64 {
        self.audio + self.text + self.vision
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OmniConfig {
    pub audio_tok_per_sec: u32,
    pub text_chars_per_token: u32,
    pub thumbnail_tokens: u32,
    pub macro_window_ns: u64,
}

impl OmniConfig {
    pub const fn qwen2_5_omni() -> Self {
        Self {
            audio_tok_per_sec: AUDIO_TOK_PER_SEC_QWEN,
            text_chars_per_token: 4,
            thumbnail_tokens: 64,
            macro_window_ns: MACRO_WINDOW_NS,
        }
    }

    pub const fn gemma4() -> Self {
        Self {
            audio_tok_per_sec: AUDIO_TOK_PER_SEC_GEMMA4,
            text_chars_per_token: 4,
            thumbnail_tokens: 64,
            macro_window_ns: MACRO_WINDOW_NS,
        }
    }

    pub const fn minicpm_o() -> Self {
        Self {
            audio_tok_per_sec: AUDIO_TOK_PER_SEC_MINICPM,
            text_chars_per_token: 4,
            thumbnail_tokens: 64,
            macro_window_ns: MACRO_WINDOW_NS,
        }
    }
}

impl Default for OmniConfig {
    fn default() -> Self {
        Self::qwen2_5_omni()
    }
}

pub struct TokenAccountant {
    config: OmniConfig,
    audio_rem: u64,
    audio_rate: u32,
    tokens: StreamTokens,
}

impl TokenAccountant {
    pub fn new(config: OmniConfig) -> Self {
        Self {
            config,
            audio_rem: 0,
            audio_rate: 0,
            tokens: StreamTokens::default(),
        }
    }

    pub fn tokens(&self) -> StreamTokens {
        self.tokens
    }

    pub fn reset(&mut self) {
        self.audio_rem = 0;
        self.audio_rate = 0;
        self.tokens = StreamTokens::default();
    }

    pub fn audio_chunk(&mut self, frames: u32, rate_hz: u32) -> u32 {
        if frames == 0 || rate_hz == 0 {
            return 0;
        }
        if self.audio_rate != rate_hz {
            self.audio_rate = rate_hz;
            self.audio_rem = 0;
        }
        let num = self.config.audio_tok_per_sec as u64 * frames as u64 + self.audio_rem;
        let whole = (num / rate_hz as u64) as u32;
        self.audio_rem = num % rate_hz as u64;
        self.tokens.audio += whole as u64;
        whole
    }

    pub fn text(&mut self, chars: usize) -> u32 {
        if chars == 0 {
            return 0;
        }
        let cpt = self.config.text_chars_per_token.max(1) as usize;
        let tokens = chars.div_ceil(cpt) as u32;
        self.tokens.text += tokens as u64;
        tokens
    }

    pub fn vision(&mut self, tokens: u32) -> u32 {
        self.tokens.vision += tokens as u64;
        tokens
    }

    pub fn credit(&mut self, modality: Modality, tokens: u32) {
        match modality {
            Modality::Audio => self.tokens.audio += tokens as u64,
            Modality::Text => self.tokens.text += tokens as u64,
            Modality::Vision => self.tokens.vision += tokens as u64,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeStatus {
    Working,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeReason {
    Reflex,
    VoiceRequest,
    ProactiveCheck,
}

pub trait OmniModel {
    fn prefill(&mut self, group: &[TokenGroupItem]);
    fn decode(&mut self, cancel: &CancelFlag) -> DecodeStatus;
    fn evict(&mut self, policy: &KvPolicy);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KvPolicy {
    pub sink_tokens: u32,
    pub text_audio_window_ns: u64,
    pub vision_window_ns: u64,
    pub hard_cap_tokens: u32,
}

impl Default for KvPolicy {
    fn default() -> Self {
        Self {
            sink_tokens: DEFAULT_SINK_TOKENS,
            text_audio_window_ns: DEFAULT_TEXT_AUDIO_WINDOW_NS,
            vision_window_ns: DEFAULT_VISION_WINDOW_NS,
            hard_cap_tokens: DEFAULT_HARD_CAP_TOKENS,
        }
    }
}

impl KvPolicy {
    pub fn window_for(&self, modality: Modality) -> u64 {
        match modality {
            Modality::Vision => self.vision_window_ns.min(self.text_audio_window_ns),
            Modality::Audio | Modality::Text => self.text_audio_window_ns,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KvEntry {
    pub t_ns: u64,
    pub modality: Modality,
    pub tokens: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EvictionReport {
    pub evicted: Vec<KvEntry>,
}

impl EvictionReport {
    fn record(&mut self, entry: KvEntry) {
        if entry.tokens == 0 {
            return;
        }
        self.evicted.push(entry);
    }

    pub fn is_empty(&self) -> bool {
        self.evicted.is_empty()
    }

    pub fn total_tokens(&self) -> u64 {
        self.evicted.iter().map(|e| e.tokens as u64).sum()
    }

    pub fn tokens_for(&self, modality: Modality) -> u64 {
        self.evicted
            .iter()
            .filter(|e| e.modality == modality)
            .map(|e| e.tokens as u64)
            .sum()
    }
}

pub trait TextSummaryHook {
    fn summarize(&mut self, evicted: &[KvEntry]) -> u32;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KvCache {
    entries: Vec<KvEntry>,
    total_tokens: u64,
}

impl KvCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_tokens(&self) -> u64 {
        self.total_tokens
    }

    pub fn entries(&self) -> &[KvEntry] {
        &self.entries
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.total_tokens = 0;
    }

    pub fn push(&mut self, entry: KvEntry) {
        if entry.tokens == 0 {
            return;
        }
        self.total_tokens += entry.tokens as u64;
        self.entries.push(entry);
    }

    pub fn evict(&mut self, now_ns: u64, policy: &KvPolicy) -> EvictionReport {
        let mut report = EvictionReport::default();
        if self.entries.is_empty() {
            return report;
        }
        let mut protect = vec![0u32; self.entries.len()];
        let mut sink_rem = policy.sink_tokens;
        for (i, entry) in self.entries.iter().enumerate() {
            let keep = entry.tokens.min(sink_rem);
            protect[i] = keep;
            sink_rem -= keep;
        }
        for pass in 0..2 {
            for i in 0..self.entries.len() {
                let is_vision = self.entries[i].modality == Modality::Vision;
                if (pass == 0 && !is_vision) || (pass == 1 && is_vision) {
                    continue;
                }
                let tokens = self.entries[i].tokens;
                if tokens <= protect[i] {
                    continue;
                }
                let window = policy.window_for(self.entries[i].modality);
                if now_ns.saturating_sub(self.entries[i].t_ns) > window {
                    let evict = tokens - protect[i];
                    self.entries[i].tokens = protect[i];
                    self.total_tokens -= evict as u64;
                    report.record(KvEntry {
                        t_ns: self.entries[i].t_ns,
                        modality: self.entries[i].modality,
                        tokens: evict,
                    });
                }
            }
        }
        while self.total_tokens > policy.hard_cap_tokens as u64 {
            let mut picked = None;
            for i in 0..self.entries.len() {
                if self.entries[i].modality == Modality::Vision
                    && self.entries[i].tokens > protect[i]
                {
                    picked = Some(i);
                    break;
                }
            }
            if picked.is_none() {
                for i in 0..self.entries.len() {
                    if self.entries[i].tokens > protect[i] {
                        picked = Some(i);
                        break;
                    }
                }
            }
            let Some(i) = picked else {
                break;
            };
            let excess = self.total_tokens - policy.hard_cap_tokens as u64;
            let evictable = (self.entries[i].tokens - protect[i]) as u64;
            let evict = evictable.min(excess) as u32;
            if evict == 0 {
                break;
            }
            self.entries[i].tokens -= evict;
            self.total_tokens -= evict as u64;
            report.record(KvEntry {
                t_ns: self.entries[i].t_ns,
                modality: self.entries[i].modality,
                tokens: evict,
            });
        }
        self.entries.retain(|e| e.tokens > 0);
        report
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StepReport {
    pub prefilled: bool,
    pub group_len: usize,
    pub decode_started: bool,
    pub decode_working: bool,
    pub decode_done: bool,
    pub decode_preempted: bool,
    pub evicted_tokens: u64,
}

pub struct OmniScheduler {
    config: OmniConfig,
    policy: KvPolicy,
    kv: KvCache,
    accountant: TokenAccountant,
    cancel: CancelFlag,
    last_macro_ns: u64,
    group: Vec<TokenGroupItem>,
    pending_decode: Option<DecodeReason>,
    decode_active: bool,
    paused: bool,
    summary_hook: Option<Box<dyn TextSummaryHook>>,
}

impl OmniScheduler {
    pub fn new(config: OmniConfig, policy: KvPolicy) -> Self {
        Self {
            config,
            policy,
            kv: KvCache::new(),
            accountant: TokenAccountant::new(config),
            cancel: CancelFlag::new(),
            last_macro_ns: 0,
            group: Vec::new(),
            pending_decode: None,
            decode_active: false,
            paused: false,
            summary_hook: None,
        }
    }

    pub fn with_summary_hook(mut self, hook: Box<dyn TextSummaryHook>) -> Self {
        self.summary_hook = Some(hook);
        self
    }

    pub fn set_summary_hook(&mut self, hook: Option<Box<dyn TextSummaryHook>>) {
        self.summary_hook = hook;
    }

    pub fn config(&self) -> OmniConfig {
        self.config
    }

    pub fn policy(&self) -> KvPolicy {
        self.policy
    }

    pub fn set_policy(&mut self, policy: KvPolicy) {
        self.policy = policy;
    }

    pub fn kv(&self) -> &KvCache {
        &self.kv
    }

    pub fn token_totals(&self) -> StreamTokens {
        self.accountant.tokens()
    }

    pub fn request_decode(&mut self, reason: DecodeReason) {
        self.pending_decode = Some(reason);
    }

    pub fn is_decode_active(&self) -> bool {
        self.decode_active
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn cancel_flag(&self) -> &CancelFlag {
        &self.cancel
    }

    pub fn step(
        &mut self,
        now_ns: u64,
        events: &[Event],
        model: &mut dyn OmniModel,
    ) -> StepReport {
        let mut report = StepReport::default();
        let mut cancel_requested = false;
        let mut pause_control = None;
        for event in events {
            if let Event::Control(control) = event {
                match control.action {
                    ControlAction::Cancel => cancel_requested = true,
                    ControlAction::Pause => pause_control = Some(true),
                    ControlAction::Resume => pause_control = Some(false),
                    ControlAction::Stop => cancel_requested = true,
                    ControlAction::UserTouched(_) => cancel_requested = true,
                }
            }
            if let Some(item) = event_item(event, self.config, &mut self.accountant) {
                self.group.push(item);
            }
        }
        if let Some(paused) = pause_control {
            self.paused = paused;
        }
        if cancel_requested {
            self.cancel.cancel();
        }
        let macro_window = self.config.macro_window_ns.max(1);
        if now_ns >= self.last_macro_ns.saturating_add(macro_window) {
            let elapsed = now_ns - self.last_macro_ns;
            self.last_macro_ns += (elapsed / macro_window) * macro_window;
            self.group.sort_by_key(|item| item.t_ns);
            model.prefill(&self.group);
            report.prefilled = true;
            report.group_len = self.group.len();
            for item in &self.group {
                self.kv.push(KvEntry {
                    t_ns: item.t_ns,
                    modality: item.modality,
                    tokens: item.tokens,
                });
            }
            let eviction = self.kv.evict(now_ns, &self.policy);
            if !eviction.is_empty() {
                report.evicted_tokens = eviction.total_tokens();
                if let Some(hook) = self.summary_hook.as_mut() {
                    let text_evicted: Vec<KvEntry> = eviction
                        .evicted
                        .iter()
                        .copied()
                        .filter(|e| e.modality == Modality::Text)
                        .collect();
                    if !text_evicted.is_empty() {
                        let summary_tokens = hook.summarize(&text_evicted);
                        if summary_tokens > 0 {
                            self.kv.push(KvEntry {
                                t_ns: now_ns,
                                modality: Modality::Text,
                                tokens: summary_tokens,
                            });
                            self.accountant.credit(Modality::Text, summary_tokens);
                        }
                    }
                }
                model.evict(&self.policy);
            }
            self.group.clear();
        }
        if self.decode_active {
            if cancel_requested {
                let _ = model.decode(&self.cancel);
                self.decode_active = false;
                self.pending_decode = None;
                report.decode_preempted = true;
            } else if !self.paused {
                match model.decode(&self.cancel) {
                    DecodeStatus::Working => report.decode_working = true,
                    DecodeStatus::Done => {
                        self.decode_active = false;
                        report.decode_done = true;
                    }
                }
            }
        } else if let Some(_reason) = self.pending_decode.take() {
            if cancel_requested {
                report.decode_preempted = true;
            } else if !self.paused {
                self.cancel.reset();
                report.decode_started = true;
                match model.decode(&self.cancel) {
                    DecodeStatus::Working => {
                        self.decode_active = true;
                        report.decode_working = true;
                    }
                    DecodeStatus::Done => {
                        report.decode_done = true;
                    }
                }
            } else {
                self.pending_decode = Some(_reason);
            }
        }
        if cancel_requested {
            self.pending_decode = None;
            self.cancel.reset();
        }
        report
    }
}

fn event_item(
    event: &Event,
    config: OmniConfig,
    accountant: &mut TokenAccountant,
) -> Option<TokenGroupItem> {
    match event {
        Event::AudioChunk(chunk) => {
            let tokens = accountant.audio_chunk(chunk.frames.frames, chunk.frames.rate_hz);
            Some(TokenGroupItem {
                t_ns: chunk.t0_ns,
                modality: Modality::Audio,
                tokens,
            })
        }
        Event::TranscriptPartial(partial) => {
            let chars = partial.text.as_str().chars().count();
            let tokens = accountant.text(chars);
            Some(TokenGroupItem {
                t_ns: partial.t_ns,
                modality: Modality::Text,
                tokens,
            })
        }
        Event::TranscriptFinal(final_) => {
            let chars = final_.text.as_str().chars().count();
            let tokens = accountant.text(chars);
            Some(TokenGroupItem {
                t_ns: final_.t_ns,
                modality: Modality::Text,
                tokens,
            })
        }
        Event::ScreenDigest(digest) => {
            let tokens = digest.vision_tokens(config.thumbnail_tokens);
            let tokens = accountant.vision(tokens);
            Some(TokenGroupItem {
                t_ns: digest.t_ns,
                modality: Modality::Vision,
                tokens,
            })
        }
        Event::Ink(ink) => {
            let tokens = accountant.vision(INK_TOKENS);
            Some(TokenGroupItem {
                t_ns: ink.t_ns,
                modality: Modality::Vision,
                tokens,
            })
        }
        Event::Intent(intent) => {
            let chars =
                intent.command.as_str().chars().count() + intent.target.as_str().chars().count();
            let tokens = accountant.text(chars);
            Some(TokenGroupItem {
                t_ns: intent.t_ns,
                modality: Modality::Text,
                tokens,
            })
        }
        Event::Control(_) => None,
        Event::MediaFrame(frame) => {
            let tokens = crop_tokens(frame.width, frame.height);
            let tokens = accountant.vision(tokens);
            Some(TokenGroupItem {
                t_ns: frame.pts_ns,
                modality: Modality::Vision,
                tokens,
            })
        }
        Event::MediaAudio(audio) => {
            let tokens = accountant.audio_chunk(audio.frames, audio.rate_hz);
            Some(TokenGroupItem {
                t_ns: audio.pts_ns,
                modality: Modality::Audio,
                tokens,
            })
        }
    }
}
