use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lupa_core::pool::SlotPool;
use lupa_core::proto::{MediaDesc, media};
use lupa_core::ring::{Consumer, Producer, Ring};
use lupa_eyes::{Rect, Rgba};

use crate::protocol::{
    AUDIO_CAPACITY, AUDIO_CHUNK, AUDIO_RATE, AudioFrame, Command, Control, EmbedVectors,
    EngineEvent, EngineStatus, FEEDBACK_CAPACITY, FeedbackEvent, Listen, MEDIA_FLAG_OMNI,
    POOL_SLOT_BYTES, POOL_SLOTS, PROTO_VERSION, Residency, Response, SCREEN_CAPACITY, send_hello,
};
use crate::{Error, Result};

#[derive(Clone)]
pub struct Events {
    inner: Arc<EventsInner>,
}

struct EventsInner {
    consumer: Mutex<Consumer<FeedbackEvent>>,
}

impl Events {
    fn new(consumer: Consumer<FeedbackEvent>) -> Self {
        Self {
            inner: Arc::new(EventsInner {
                consumer: Mutex::new(consumer),
            }),
        }
    }

    pub fn try_recv(&self) -> Option<EngineEvent> {
        let mut consumer = self.inner.consumer.lock().unwrap();
        loop {
            let raw = consumer.pop()?;
            if let Some(event) = raw.decode() {
                return Some(event);
            }
        }
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Option<EngineEvent> {
        let deadline = Instant::now() + timeout;
        let mut consumer = self.inner.consumer.lock().unwrap();
        loop {
            while let Some(raw) = consumer.pop() {
                if let Some(event) = raw.decode() {
                    return Some(event);
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let remaining = deadline - now;
            match consumer.wait(Some(remaining)) {
                Ok(true) => {}
                _ => return None,
            }
        }
    }

    pub fn next(&self) -> Option<EngineEvent> {
        let mut consumer = self.inner.consumer.lock().unwrap();
        loop {
            while let Some(raw) = consumer.pop() {
                if let Some(event) = raw.decode() {
                    return Some(event);
                }
            }
            if consumer.wait(None).is_err() {
                return None;
            }
        }
    }

    pub fn drain(&self) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        while let Some(event) = self.try_recv() {
            events.push(event);
        }
        events
    }
}

pub struct EngineClient {
    control: Mutex<Control>,
    audio: Mutex<Producer<AudioFrame>>,
    screen: Mutex<Producer<MediaDesc>>,
    pool: Mutex<SlotPool>,
    events: Events,
    next_frame: AtomicU64,
}

impl EngineClient {
    pub fn connect() -> Result<Self> {
        Self::connect_to(crate::server::EngineConfig::default_socket_path())
    }

    pub fn connect_to(path: impl AsRef<Path>) -> Result<Self> {
        let stream = UnixStream::connect(path)?;
        let audio = Ring::<AudioFrame>::create(AUDIO_CAPACITY)?;
        let feedback = Ring::<FeedbackEvent>::create(FEEDBACK_CAPACITY)?;
        let screen = Ring::<MediaDesc>::create(SCREEN_CAPACITY)?;
        let pool = SlotPool::create(POOL_SLOTS, POOL_SLOT_BYTES)?;
        {
            let fds = [
                audio.shm_fd(),
                audio.event_fd(),
                feedback.shm_fd(),
                feedback.event_fd(),
                screen.shm_fd(),
                screen.event_fd(),
                pool.fd(),
            ];
            send_hello(&stream, &fds)?;
        }
        let mut control = Control::new(stream, &[]);
        let response = control.read_response()?;
        if !response.ok {
            return Err(Error::new(
                response
                    .error
                    .unwrap_or_else(|| "engine rejected handshake".to_string()),
            ));
        }
        if response.proto != Some(PROTO_VERSION) {
            return Err(Error::new("engine protocol mismatch"));
        }
        Ok(Self {
            control: Mutex::new(control),
            audio: Mutex::new(audio.into_producer()),
            screen: Mutex::new(screen.into_producer()),
            pool: Mutex::new(pool),
            events: Events::new(feedback.into_consumer()),
            next_frame: AtomicU64::new(1),
        })
    }

    fn request(&self, command: &Command) -> Result<Response> {
        let mut control = self.control.lock().unwrap();
        control.write_line(command)?;
        let response = control.read_response()?;
        if response.ok {
            Ok(response)
        } else {
            Err(Error::new(
                response.error.unwrap_or_else(|| "engine error".to_string()),
            ))
        }
    }

    pub fn warm(&self, ears: bool, eyes: bool) -> Result<Residency> {
        self.warm_with(ears, eyes, false)
    }

    pub fn warm_with(&self, ears: bool, eyes: bool, omni: bool) -> Result<Residency> {
        let response = self.request(&Command::Warm { ears, eyes, omni })?;
        response
            .residency
            .ok_or_else(|| Error::new("missing residency"))
    }

    pub fn warm_omni(&self, omni: bool) -> Result<Residency> {
        self.warm_with(false, false, omni)
    }

    pub fn unload(&self) -> Result<Residency> {
        let response = self.request(&Command::Unload)?;
        response
            .residency
            .ok_or_else(|| Error::new("missing residency"))
    }

    pub fn listen(&self, mode: Listen) -> Result<()> {
        let (mode, down) = mode.parts();
        self.request(&Command::Listen {
            mode: mode.to_string(),
            down,
        })?;
        Ok(())
    }

    pub fn omni_cancel(&self) -> Result<()> {
        self.request(&Command::OmniCancel)?;
        Ok(())
    }

    pub fn ocr(&self, window: u64) -> Result<usize> {
        let response = self.request(&Command::Ocr {
            window,
            rects: Vec::new(),
        })?;
        response.count.ok_or_else(|| Error::new("missing count"))
    }

    pub fn ocr_rects(&self, window: u64, rects: &[Rect]) -> Result<usize> {
        let response = self.request(&Command::Ocr {
            window,
            rects: rects.iter().map(|r| [r.x, r.y, r.w, r.h]).collect(),
        })?;
        response.count.ok_or_else(|| Error::new("missing count"))
    }

    pub fn embed(&self, window: u64, rects: &[Rect], texts: &[String]) -> Result<EmbedVectors> {
        let response = self.request(&Command::Embed {
            window,
            rects: rects.iter().map(|r| [r.x, r.y, r.w, r.h]).collect(),
            texts: texts.to_vec(),
        })?;
        response
            .vectors
            .ok_or_else(|| Error::new("missing vectors"))
    }

    pub fn omni_text(&self, t_ns: u64, text: &str) -> Result<()> {
        self.request(&Command::OmniText {
            t_ns,
            text: text.to_string(),
        })?;
        Ok(())
    }

    pub fn omni_ask(&self, id: u64, question: &str) -> Result<()> {
        self.omni_ask_with(id, question, None, 0.0, false)
    }

    pub fn omni_ask_with(
        &self,
        id: u64,
        question: &str,
        grammar: Option<&str>,
        lora_scale: f32,
        grounding: bool,
    ) -> Result<()> {
        self.request(&Command::OmniAsk {
            id,
            question: question.to_string(),
            grammar: grammar.map(str::to_string),
            lora_scale,
            grounding,
        })?;
        Ok(())
    }

    pub fn omni_decode(&self, reason: &str) -> Result<()> {
        self.request(&Command::OmniDecode {
            reason: reason.to_string(),
        })?;
        Ok(())
    }

    pub fn status(&self) -> Result<EngineStatus> {
        let response = self.request(&Command::Status)?;
        Ok(EngineStatus {
            residency: response
                .residency
                .ok_or_else(|| Error::new("missing residency"))?,
            listening: response.listening.unwrap_or(false),
            vram: response.vram.unwrap_or_default(),
        })
    }

    pub fn events(&self) -> Events {
        self.events.clone()
    }

    pub fn push_audio(&self, t_ns: u64, samples: &[f32]) -> Result<()> {
        let mut producer = self.audio.lock().unwrap();
        let mut offset = 0usize;
        while offset < samples.len() {
            let n = (samples.len() - offset).min(AUDIO_CHUNK);
            let mut frame = AudioFrame {
                t_ns: t_ns + (offset as u64) * 1_000_000_000 / u64::from(AUDIO_RATE),
                samples: [0.0; AUDIO_CHUNK],
            };
            frame.samples[..n].copy_from_slice(&samples[offset..offset + n]);
            if !producer.push(frame) {
                return Err(Error::new("audio ring full"));
            }
            producer.notify();
            offset += n;
        }
        Ok(())
    }

    pub fn send_frame(&self, window: u64, frame: &Rgba) -> Result<u64> {
        let stream_id = u32::try_from(window).map_err(|_| Error::new("window id out of range"))?;
        self.push_screen_frame(
            stream_id,
            lupa_core::clock::now_ns(),
            media::flags::FULL | media::flags::LAST,
            frame,
        )
    }

    pub fn send_frame_rects(&self, window: u64, frame: &Rgba, rects: &[Rect]) -> Result<u64> {
        let full = Rect::new(0, 0, frame.width as i32, frame.height as i32);
        let mut clipped = Vec::with_capacity(rects.len());
        for &rect in rects {
            let x0 = rect.x.clamp(0, frame.width as i32);
            let y0 = rect.y.clamp(0, frame.height as i32);
            let x1 = rect.right().clamp(0, frame.width as i32);
            let y1 = rect.bottom().clamp(0, frame.height as i32);
            if x1 > x0 && y1 > y0 {
                clipped.push(Rect::new(x0, y0, x1 - x0, y1 - y0));
            }
        }
        if clipped.is_empty() || (clipped.len() == 1 && clipped[0] == full) {
            return self.send_frame(window, frame);
        }
        let bytes: usize = clipped
            .iter()
            .map(|r| r.w as usize * r.h as usize * 4)
            .sum();
        let mut packed = Vec::with_capacity(bytes);
        for rect in &clipped {
            for y in rect.y..rect.bottom() {
                let start = (y as usize * frame.width as usize + rect.x as usize) * 4;
                let row = rect.w as usize * 4;
                packed.extend_from_slice(&frame.data[start..start + row]);
            }
        }
        let stream_id = u32::try_from(window).map_err(|_| Error::new("window id out of range"))?;
        self.push_screen_bytes(
            stream_id,
            lupa_core::clock::now_ns(),
            media::flags::LAST,
            frame.width,
            frame.height,
            &packed,
        )
    }

    pub fn send_omni_frame(&self, t_ns: u64, frame: &Rgba) -> Result<u64> {
        self.push_screen_frame(0, t_ns, media::flags::THUMBNAIL | MEDIA_FLAG_OMNI, frame)
    }

    fn push_screen_frame(
        &self,
        stream_id: u32,
        pts_ns: u64,
        flags: u32,
        frame: &Rgba,
    ) -> Result<u64> {
        self.push_screen_bytes(
            stream_id,
            pts_ns,
            flags,
            frame.width,
            frame.height,
            &frame.data,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn push_screen_bytes(
        &self,
        stream_id: u32,
        pts_ns: u64,
        flags: u32,
        width: u32,
        height: u32,
        bytes: &[u8],
    ) -> Result<u64> {
        let seq = self.next_frame.fetch_add(1, Ordering::Relaxed);
        let slot = {
            let mut pool = self.pool.lock().unwrap();
            pool.write(seq, bytes)
                .ok_or_else(|| Error::new("screen pool full"))?
        };
        let desc = MediaDesc {
            kind: media::kind::SCREEN_TILE,
            stream_id,
            pts_ns,
            width,
            height,
            stride: width * 4,
            format: media::FORMAT_VIDEO_RGBA8,
            channels: 0,
            sample_rate: 0,
            slot,
            byte_len: bytes.len() as u32,
            frames: 1,
            flags,
            seq,
        };
        let pushed = {
            let mut screen = self.screen.lock().unwrap();
            let ok = screen.push(desc);
            if ok {
                screen.notify();
            }
            ok
        };
        if !pushed {
            if let Ok(mut pool) = self.pool.lock() {
                pool.cancel(slot);
            }
            return Err(Error::new("screen ring full"));
        }
        Ok(seq)
    }
}
