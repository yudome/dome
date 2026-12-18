use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use lupa_core::clock::now_ns;
use lupa_stream::{
    BASE_TICK_NS, ControlAction, ControlEvent, DecodeReason, DecodeStatus, Event, KvPolicy,
    MACRO_WINDOW_NS, MediaAudio, MediaFrame, OmniConfig, OmniModel, OmniScheduler, StepReport,
    Text, TokenGroupItem, TranscriptFinal,
};
use rustix::event::{PollFd, PollFlags};

use crate::backends::{OmniBackend, OmniSink};
use crate::protocol::{AUDIO_RATE, AudioFrame, FeedbackEvent, OmniUsage, Placements};
use crate::server::{Activity, CommandQueue, EventEmitter, poll_retry};

pub(crate) enum OmniCmd {
    Load(
        Placements,
        std::sync::mpsc::SyncSender<Result<Placements, String>>,
    ),
    Unload(std::sync::mpsc::SyncSender<()>),
    Audio(Box<AudioFrame>),
    Image {
        t_ns: u64,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    },
    Text {
        t_ns: u64,
        text: String,
    },
    Ask {
        id: u64,
        question: String,
        grammar: Option<String>,
        lora_scale: f32,
        grounding: bool,
    },
    Decode(DecodeReason),
    Cancel,
    Shutdown,
}

#[derive(Clone)]
pub(crate) struct OmniBridge {
    queue: Arc<CommandQueue<OmniCmd>>,
    loaded: Arc<AtomicBool>,
    activity: Arc<Activity>,
}

impl OmniBridge {
    pub(crate) fn new(
        queue: Arc<CommandQueue<OmniCmd>>,
        loaded: Arc<AtomicBool>,
        activity: Arc<Activity>,
    ) -> Self {
        Self {
            queue,
            loaded,
            activity,
        }
    }

    pub(crate) fn is_loaded(&self) -> bool {
        self.loaded.load(Ordering::Acquire)
    }

    pub(crate) fn push_audio(&self, frame: AudioFrame) {
        if self.is_loaded() {
            self.queue.push(OmniCmd::Audio(Box::new(frame)));
        }
    }

    pub(crate) fn push_image(&self, t_ns: u64, rgba: Vec<u8>, width: u32, height: u32) {
        if self.is_loaded() {
            self.activity.touch_omni();
            self.queue.push(OmniCmd::Image {
                t_ns,
                rgba,
                width,
                height,
            });
        }
    }
}

struct Adapter<'a> {
    inner: &'a mut dyn OmniBackend,
}

impl OmniModel for Adapter<'_> {
    fn prefill(&mut self, group: &[TokenGroupItem]) {
        self.inner.prefill(group);
    }

    fn decode(&mut self, cancel: &lupa_stream::CancelFlag) -> DecodeStatus {
        self.inner.decode(cancel)
    }

    fn evict(&mut self, policy: &KvPolicy) {
        self.inner.evict(policy);
    }
}

fn token_sink(emitter: Arc<EventEmitter>) -> OmniSink {
    let mut pending: Vec<u8> = Vec::new();
    Box::new(move |bytes| {
        pending.extend_from_slice(bytes);
        loop {
            match std::str::from_utf8(&pending) {
                Ok(text) => {
                    if !text.is_empty() {
                        let text = text.to_string();
                        emitter.emit(FeedbackEvent::omni_token(&text, now_ns()));
                    }
                    pending.clear();
                    break;
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    if valid > 0 {
                        let text = std::str::from_utf8(&pending[..valid])
                            .unwrap_or("")
                            .to_string();
                        emitter.emit(FeedbackEvent::omni_token(&text, now_ns()));
                        pending.drain(..valid);
                    }
                    if error.error_len().is_some() {
                        pending.clear();
                    } else {
                        break;
                    }
                }
            }
        }
    })
}

struct OmniWorker {
    backend: Box<dyn OmniBackend>,
    emitter: Arc<EventEmitter>,
    activity: Arc<Activity>,
    loaded_flag: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    scheduler: Option<OmniScheduler>,
    sched_now: u64,
    audio_buf: Vec<f32>,
    audio_start: Option<u64>,
    next_audio_tick: Option<u64>,
    pending_events: Vec<Event>,
    wall_deadline: Option<u64>,
    decode_tick_at: Option<u64>,
    decode_requested: bool,
    asking: bool,
    placements: Placements,
}

impl OmniWorker {
    fn new(
        backend: Box<dyn OmniBackend>,
        emitter: Arc<EventEmitter>,
        activity: Arc<Activity>,
        loaded_flag: Arc<AtomicBool>,
        busy: Arc<AtomicBool>,
    ) -> Self {
        Self {
            backend,
            emitter,
            activity,
            loaded_flag,
            busy,
            scheduler: None,
            sched_now: 0,
            audio_buf: Vec::new(),
            audio_start: None,
            next_audio_tick: None,
            pending_events: Vec::new(),
            wall_deadline: None,
            decode_tick_at: None,
            decode_requested: false,
            asking: false,
            placements: Placements::default(),
        }
    }

    fn update_busy(&self) {
        let active = self.decode_requested
            || self.asking
            || self
                .scheduler
                .as_ref()
                .is_some_and(|scheduler| scheduler.is_decode_active());
        self.busy.store(active, Ordering::Release);
    }

    fn reset_group(&mut self) {
        self.audio_buf.clear();
        self.audio_start = None;
        self.next_audio_tick = None;
        self.pending_events.clear();
        self.wall_deadline = None;
    }

    fn has_group(&self) -> bool {
        !self.pending_events.is_empty() || !self.audio_buf.is_empty() || self.audio_start.is_some()
    }

    fn note_wall(&mut self, now_wall: u64) {
        if self.wall_deadline.is_none() {
            self.wall_deadline = Some(now_wall.saturating_add(MACRO_WINDOW_NS));
        }
    }

    fn load(&mut self, plan: &Placements) -> Result<Placements, String> {
        if self.scheduler.is_some() {
            return Ok(self.placements);
        }
        let placements = self.backend.load(plan)?;
        self.backend
            .set_token_sink(Some(token_sink(self.emitter.clone())));
        self.scheduler = Some(OmniScheduler::new(
            OmniConfig::gemma4(),
            KvPolicy::default(),
        ));
        self.sched_now = 0;
        self.decode_tick_at = None;
        self.decode_requested = false;
        self.asking = false;
        self.reset_group();
        self.loaded_flag.store(true, Ordering::Release);
        self.update_busy();
        self.placements = placements;
        Ok(placements)
    }

    fn unload(&mut self) {
        if self.scheduler.is_some() {
            if self.decode_requested
                || self
                    .scheduler
                    .as_ref()
                    .is_some_and(|scheduler| scheduler.is_decode_active())
            {
                self.emitter.emit(FeedbackEvent::omni_done(true, now_ns()));
            }
            self.backend.set_token_sink(None);
            self.backend.unload();
            self.scheduler = None;
        }
        self.loaded_flag.store(false, Ordering::Release);
        self.placements = Placements::default();
        self.decode_tick_at = None;
        self.decode_requested = false;
        self.asking = false;
        self.reset_group();
        self.sched_now = 0;
        self.update_busy();
    }

    fn handle_audio(&mut self, frame: AudioFrame, now_wall: u64) {
        if self.scheduler.is_none() {
            return;
        }
        let t_ns = frame.t_ns;
        if self.audio_start.is_none() {
            self.audio_start = Some(t_ns);
            self.next_audio_tick = Some(t_ns.saturating_add(MACRO_WINDOW_NS));
            self.note_wall(now_wall);
        }
        if let Some(boundary) = self.next_audio_tick
            && t_ns >= boundary
        {
            let report = self.flush_group(Some(boundary), now_wall);
            if let Some(report) = report {
                self.apply_report(report, now_wall);
            }
            self.audio_start = Some(t_ns);
            self.next_audio_tick = Some(t_ns.saturating_add(MACRO_WINDOW_NS));
            self.wall_deadline = Some(now_wall.saturating_add(MACRO_WINDOW_NS));
        }
        self.audio_buf.extend_from_slice(&frame.samples);
        let max = AUDIO_RATE as usize;
        if self.audio_buf.len() > max {
            let excess = self.audio_buf.len() - max;
            self.audio_buf.drain(..excess);
        }
    }

    fn flush_group(&mut self, desired_now: Option<u64>, now_wall: u64) -> Option<StepReport> {
        if self.scheduler.is_none() {
            self.reset_group();
            return None;
        }
        let mut events = std::mem::take(&mut self.pending_events);
        if !self.audio_buf.is_empty() {
            let pcm = std::mem::take(&mut self.audio_buf);
            let start = self.audio_start.take().unwrap_or(self.sched_now);
            let _ = self.backend.push_audio(start, &pcm, AUDIO_RATE);
            events.push(Event::MediaAudio(MediaAudio {
                pts_ns: start,
                slot: 0,
                frames: pcm.len() as u32,
                rate_hz: AUDIO_RATE,
            }));
        }
        self.audio_start = None;
        self.next_audio_tick = None;
        self.wall_deadline = None;
        if events.is_empty() {
            return None;
        }
        let step_now = desired_now
            .unwrap_or(now_wall)
            .max(self.sched_now.saturating_add(MACRO_WINDOW_NS));
        let report = {
            let scheduler = self.scheduler.as_mut()?;
            let mut adapter = Adapter {
                inner: self.backend.as_mut(),
            };
            scheduler.step(step_now, &events, &mut adapter)
        };
        self.sched_now = step_now;
        let _ = self.backend.take_errors();
        Some(report)
    }

    fn handle_text(&mut self, t_ns: u64, text: &str, now_wall: u64) {
        if self.scheduler.is_none() {
            return;
        }
        if self.backend.push_text(t_ns, text).is_err() {
            return;
        }
        let event = Event::TranscriptFinal(TranscriptFinal {
            t_ns,
            text: Text::from_str(text),
            confidence: 1.0,
        });
        self.pending_events.push(event);
        self.note_wall(now_wall);
    }

    fn handle_image(&mut self, t_ns: u64, rgba: &[u8], width: u32, height: u32, now_wall: u64) {
        if self.scheduler.is_none() {
            return;
        }
        if self.backend.push_image(t_ns, rgba, width, height).is_err() {
            return;
        }
        let event = Event::MediaFrame(MediaFrame {
            pts_ns: t_ns,
            slot: 0,
            width: width.min(u16::MAX as u32) as u16,
            height: height.min(u16::MAX as u32) as u16,
        });
        self.pending_events.push(event);
        self.note_wall(now_wall);
    }

    fn apply_report(&mut self, report: StepReport, now_wall: u64) {
        if report.decode_preempted {
            self.decode_requested = false;
            self.decode_tick_at = None;
            self.activity.touch_omni();
            self.emitter.emit(FeedbackEvent::omni_done(true, now_ns()));
        } else if report.decode_done {
            self.decode_requested = false;
            self.decode_tick_at = None;
            self.activity.touch_omni();
            self.emitter.emit(FeedbackEvent::omni_done(false, now_ns()));
        } else if report.decode_working || report.decode_started {
            self.decode_tick_at = Some(now_wall.saturating_add(BASE_TICK_NS));
        }
        self.update_busy();
    }

    fn handle_decode(&mut self, reason: DecodeReason) {
        let Some(scheduler) = self.scheduler.as_mut() else {
            return;
        };
        if self.decode_requested || scheduler.is_decode_active() {
            return;
        }
        scheduler.request_decode(reason);
        self.decode_requested = true;
        self.update_busy();
        self.step_decode(now_ns());
    }

    fn step_decode(&mut self, now_wall: u64) {
        if self.scheduler.is_none() {
            return;
        }
        let active = self.decode_requested
            || self
                .scheduler
                .as_ref()
                .is_some_and(|scheduler| scheduler.is_decode_active());
        if !active {
            self.decode_tick_at = None;
            self.update_busy();
            return;
        }
        let report = {
            let scheduler = self.scheduler.as_mut().unwrap();
            let mut adapter = Adapter {
                inner: self.backend.as_mut(),
            };
            scheduler.step(self.sched_now, &[], &mut adapter)
        };
        self.decode_tick_at = None;
        self.apply_report(report, now_wall);
    }

    fn handle_cancel(&mut self, now_wall: u64) {
        let Some(scheduler) = self.scheduler.as_mut() else {
            return;
        };
        if !self.decode_requested && !scheduler.is_decode_active() {
            return;
        }
        scheduler.cancel_flag().cancel();
        let report = {
            let scheduler = self.scheduler.as_mut().unwrap();
            let event = Event::Control(ControlEvent {
                t_ns: self.sched_now,
                action: ControlAction::Cancel,
            });
            let mut adapter = Adapter {
                inner: self.backend.as_mut(),
            };
            scheduler.step(self.sched_now, &[event], &mut adapter)
        };
        self.decode_tick_at = None;
        self.apply_report(report, now_wall);
    }

    fn handle_ask(
        &mut self,
        id: u64,
        question: &str,
        grammar: Option<&str>,
        lora_scale: f32,
        grounding: bool,
    ) {
        if self.scheduler.is_none() {
            return;
        }
        if self.decode_requested
            || self
                .scheduler
                .as_ref()
                .is_some_and(|scheduler| scheduler.is_decode_active())
        {
            self.handle_cancel(now_ns());
        }
        if !grounding && lora_scale == 0.0 && self.has_group() {
            let forced = self.sched_now.saturating_add(MACRO_WINDOW_NS);
            let report = self.flush_group(Some(forced), now_ns());
            if let Some(report) = report {
                self.apply_report(report, now_ns());
            }
        }
        self.asking = true;
        self.update_busy();
        let (answer, usage) = self
            .backend
            .ask_with(question, grammar, lora_scale, grounding)
            .unwrap_or_default();
        let usage = OmniUsage {
            input_tokens: usage.input_tokens,
            cached_tokens: usage.cached_tokens,
            output_tokens: usage.output_tokens,
        };
        let _ = self.backend.take_errors();
        self.asking = false;
        self.update_busy();
        self.activity.touch_omni();
        self.emitter
            .emit(FeedbackEvent::omni_answer_with_usage(id, &answer, usage, now_ns()));
    }

    fn next_timeout(&self, now: u64) -> Option<Duration> {
        let mut deadline: Option<u64> = None;
        if let Some(wall) = self.wall_deadline {
            deadline = Some(wall);
        }
        if let Some(decode) = self.decode_tick_at {
            deadline = Some(deadline.map_or(decode, |current| current.min(decode)));
        }
        deadline.map(|value| Duration::from_nanos(value.saturating_sub(now).max(1)))
    }
}

pub(crate) fn run_omni(
    backend: Box<dyn OmniBackend>,
    queue: Arc<CommandQueue<OmniCmd>>,
    emitter: Arc<EventEmitter>,
    activity: Arc<Activity>,
    loaded_flag: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
) {
    let mut worker = OmniWorker::new(backend, emitter, activity, loaded_flag, busy);
    loop {
        let now = now_ns();
        if let Some(deadline) = worker.wall_deadline
            && now >= deadline
        {
            if worker.has_group() {
                let report = worker.flush_group(None, now);
                if let Some(report) = report {
                    worker.apply_report(report, now);
                }
            } else {
                worker.wall_deadline = None;
            }
        }
        let now = now_ns();
        if let Some(deadline) = worker.decode_tick_at
            && now >= deadline
        {
            worker.step_decode(now);
        }
        let timeout = worker.next_timeout(now_ns());
        let queue_fd = queue.fd();
        let mut fds = [PollFd::new(&queue_fd, PollFlags::IN)];
        if poll_retry(&mut fds, timeout).is_err() {
            break;
        }
        if fds[0].revents().is_empty() {
            continue;
        }
        let commands = queue.drain();
        let mut shutdown = false;
        for command in commands {
            let now = now_ns();
            match command {
                OmniCmd::Load(plan, ack) => {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        worker.load(&plan)
                    }))
                    .unwrap_or_else(|_| Err("omni load panicked".to_string()));
                    let _ = ack.send(result);
                }
                OmniCmd::Unload(ack) => {
                    worker.unload();
                    let _ = ack.send(());
                }
                OmniCmd::Audio(frame) => worker.handle_audio(*frame, now),
                OmniCmd::Image {
                    t_ns,
                    rgba,
                    width,
                    height,
                } => worker.handle_image(t_ns, &rgba, width, height, now),
                OmniCmd::Text { t_ns, text } => worker.handle_text(t_ns, &text, now),
                OmniCmd::Ask {
                    id,
                    question,
                    grammar,
                    lora_scale,
                    grounding,
                } => worker.handle_ask(
                    id,
                    &question,
                    grammar.as_deref(),
                    lora_scale,
                    grounding,
                ),
                OmniCmd::Decode(reason) => worker.handle_decode(reason),
                OmniCmd::Cancel => worker.handle_cancel(now),
                OmniCmd::Shutdown => {
                    shutdown = true;
                    break;
                }
            }
        }
        if shutdown {
            break;
        }
    }
    worker.unload();
}
