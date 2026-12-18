use std::io::{self, IoSlice, IoSliceMut, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;

use lupa_core::proto::MediaDesc;
use lupa_eyes::{ElementKind, Rect};
use serde::{Deserialize, Serialize};

pub const PROTO_VERSION: u32 = 4;
pub const AUDIO_CHUNK: usize = 640;
pub const AUDIO_RATE: u32 = 16_000;
pub const FEEDBACK_CAPACITY: usize = 128;
pub const AUDIO_CAPACITY: usize = 128;
pub const SCREEN_CAPACITY: usize = 64;
pub const POOL_SLOTS: u32 = 8;
pub const POOL_SLOT_BYTES: u32 = 16 * 1024 * 1024;
pub const EVENT_TEXT_MAX: usize = 1024;
pub const HAND_FDS: usize = 7;

pub const EVENT_PARTIAL: u32 = 1;
pub const EVENT_FINAL: u32 = 2;
pub const EVENT_WAKE: u32 = 4;
pub const EVENT_EOT_PROB: u32 = 5;
pub const EVENT_LEVELS: u32 = 6;
pub const EVENT_DETECTIONS: u32 = 9;
const EVENT_ICON_LABEL: u32 = 1 << 8;
pub const EVENT_OMNI_ANSWER: u32 = 10;
pub const EVENT_OMNI_TOKEN: u32 = 11;
pub const EVENT_OMNI_DONE: u32 = 12;
pub const MEDIA_FLAG_OMNI: u32 = 1 << 8;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioFrame {
    pub t_ns: u64,
    pub samples: [f32; AUDIO_CHUNK],
}

const _: () = assert!(std::mem::size_of::<AudioFrame>() == 8 + AUDIO_CHUNK * 4);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OmniUsage {
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub output_tokens: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FeedbackEvent {
    pub kind: u32,
    pub flags: u32,
    pub t_ns: u64,
    pub seq: u64,
    pub vals: [f32; 5],
    pub rect: [i32; 4],
    pub text_len: u32,
    pub reserved: u32,
    pub usage: [u64; 3],
    pub text: [u8; EVENT_TEXT_MAX],
}

impl FeedbackEvent {
    fn base(kind: u32, t_ns: u64) -> Self {
        Self {
            kind,
            flags: 0,
            t_ns,
            seq: 0,
            vals: [0.0; 5],
            rect: [0; 4],
            text_len: 0,
            reserved: 0,
            usage: [0; 3],
            text: [0; EVENT_TEXT_MAX],
        }
    }

    fn put_text(mut self, text: &str) -> Self {
        let bytes = text.as_bytes();
        let mut end = bytes.len().min(EVENT_TEXT_MAX);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        self.text[..end].copy_from_slice(&bytes[..end]);
        self.text_len = end as u32;
        self
    }

    fn get_text(&self) -> String {
        let end = (self.text_len as usize).min(EVENT_TEXT_MAX);
        String::from_utf8_lossy(&self.text[..end]).into_owned()
    }

    pub fn partial(text: &str, predicted: bool, confidence: f32, t_ns: u64) -> Self {
        let mut ev = Self::base(EVENT_PARTIAL, t_ns).put_text(text);
        ev.flags = u32::from(predicted);
        ev.vals[0] = confidence;
        ev
    }

    pub fn final_text(text: &str, t_ns: u64) -> Self {
        Self::base(EVENT_FINAL, t_ns).put_text(text)
    }

    pub fn wake(score: f32, t_ns: u64) -> Self {
        let mut ev = Self::base(EVENT_WAKE, t_ns);
        ev.vals[0] = score;
        ev
    }

    pub fn eot_prob(prob: f32, t_ns: u64) -> Self {
        let mut ev = Self::base(EVENT_EOT_PROB, t_ns);
        ev.vals[0] = prob;
        ev
    }

    pub fn levels(levels: [f32; 5], t_ns: u64) -> Self {
        let mut ev = Self::base(EVENT_LEVELS, t_ns);
        ev.vals = levels;
        ev
    }

    pub fn detection(
        window: u64,
        rect: Rect,
        kind: ElementKind,
        score: f32,
        text: Option<&str>,
        icon_label: Option<&str>,
        t_ns: u64,
    ) -> Self {
        let mut ev = Self::base(EVENT_DETECTIONS, t_ns);
        ev.seq = window;
        ev.rect = [rect.x, rect.y, rect.w, rect.h];
        ev.flags = kind_to_u32(kind);
        if text.is_none() && icon_label.is_some() {
            ev.flags |= EVENT_ICON_LABEL;
        }
        ev.vals[0] = score;
        if let Some(label) = text.or(icon_label) {
            ev = ev.put_text(label);
        }
        ev
    }

    pub fn omni_answer(id: u64, text: &str, t_ns: u64) -> Self {
        let mut ev = Self::base(EVENT_OMNI_ANSWER, t_ns).put_text(text);
        ev.seq = id;
        ev
    }

    pub fn omni_answer_with_usage(id: u64, text: &str, usage: OmniUsage, t_ns: u64) -> Self {
        let mut ev = Self::omni_answer(id, text, t_ns);
        ev.usage = [
            usage.input_tokens,
            usage.cached_tokens,
            usage.output_tokens,
        ];
        ev
    }

    pub fn omni_token(text: &str, t_ns: u64) -> Self {
        Self::base(EVENT_OMNI_TOKEN, t_ns).put_text(text)
    }

    pub fn omni_done(cancelled: bool, t_ns: u64) -> Self {
        let mut ev = Self::base(EVENT_OMNI_DONE, t_ns);
        ev.flags = u32::from(cancelled);
        ev
    }

    pub fn decode(&self) -> Option<EngineEvent> {
        Some(match self.kind {
            EVENT_PARTIAL => EngineEvent::Partial {
                text: self.get_text(),
                predicted: self.flags & 1 != 0,
                confidence: self.vals[0],
                t_ns: self.t_ns,
            },
            EVENT_FINAL => EngineEvent::Final {
                text: self.get_text(),
                t_ns: self.t_ns,
            },
            EVENT_WAKE => EngineEvent::Wake {
                score: self.vals[0],
                t_ns: self.t_ns,
            },
            EVENT_EOT_PROB => EngineEvent::EotProb {
                prob: self.vals[0],
                t_ns: self.t_ns,
            },
            EVENT_LEVELS => EngineEvent::Levels {
                levels: self.vals,
                t_ns: self.t_ns,
            },
            EVENT_DETECTIONS => {
                let label = if self.text_len == 0 {
                    None
                } else {
                    Some(self.get_text())
                };
                let (text, icon_label) = if self.flags & EVENT_ICON_LABEL != 0 {
                    (None, label)
                } else {
                    (label, None)
                };
                EngineEvent::Detections {
                    window: self.seq,
                    rect: self.rect,
                    kind: kind_from_u32(self.flags & 0xff),
                    score: self.vals[0],
                    text,
                    icon_label,
                }
            }
            EVENT_OMNI_ANSWER => EngineEvent::OmniAnswer {
                id: self.seq,
                text: self.get_text(),
                usage: OmniUsage {
                    input_tokens: self.usage[0],
                    cached_tokens: self.usage[1],
                    output_tokens: self.usage[2],
                },
            },
            EVENT_OMNI_TOKEN => EngineEvent::OmniToken {
                text: self.get_text(),
            },
            EVENT_OMNI_DONE => EngineEvent::OmniDone {
                cancelled: self.flags & 1 != 0,
            },
            _ => return None,
        })
    }
}

pub fn kind_to_u32(kind: ElementKind) -> u32 {
    match kind {
        ElementKind::Button => 1,
        ElementKind::Icon => 2,
        ElementKind::Field => 3,
        ElementKind::Text => 4,
        ElementKind::Checkbox => 5,
        ElementKind::Slider => 6,
        ElementKind::Link => 7,
        ElementKind::Other => 8,
    }
}

pub fn kind_from_u32(value: u32) -> ElementKind {
    match value {
        1 => ElementKind::Button,
        2 => ElementKind::Icon,
        3 => ElementKind::Field,
        4 => ElementKind::Text,
        5 => ElementKind::Checkbox,
        6 => ElementKind::Slider,
        7 => ElementKind::Link,
        _ => ElementKind::Other,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    Partial {
        text: String,
        predicted: bool,
        confidence: f32,
        t_ns: u64,
    },
    Final {
        text: String,
        t_ns: u64,
    },
    Wake {
        score: f32,
        t_ns: u64,
    },
    EotProb {
        prob: f32,
        t_ns: u64,
    },
    Levels {
        levels: [f32; 5],
        t_ns: u64,
    },
    Detections {
        window: u64,
        rect: [i32; 4],
        kind: ElementKind,
        score: f32,
        text: Option<String>,
        icon_label: Option<String>,
    },
    OmniAnswer {
        id: u64,
        text: String,
        usage: OmniUsage,
    },
    OmniToken {
        text: String,
    },
    OmniDone {
        cancelled: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listen {
    On,
    Off,
    Toggle,
    Ptt(bool),
}

impl Listen {
    pub fn parts(self) -> (&'static str, bool) {
        match self {
            Self::On => ("on", false),
            Self::Off => ("off", false),
            Self::Toggle => ("toggle", false),
            Self::Ptt(down) => ("ptt", down),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Placement {
    #[default]
    Off,
    Cpu,
    Gpu,
    Partial(u32),
}

impl Placement {
    pub fn is_gpu(self) -> bool {
        matches!(self, Self::Gpu | Self::Partial(_))
    }

    pub fn partial_layers(self) -> Option<u32> {
        match self {
            Self::Partial(layers) => Some(layers),
            _ => None,
        }
    }
}

impl Serialize for Placement {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Off => serializer.serialize_str("off"),
            Self::Cpu => serializer.serialize_str("cpu"),
            Self::Gpu => serializer.serialize_str("gpu"),
            Self::Partial(layers) => serializer.serialize_str(&format!("partial:{layers}")),
        }
    }
}

impl<'de> Deserialize<'de> for Placement {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        match value.as_str() {
            "off" => Ok(Self::Off),
            "cpu" => Ok(Self::Cpu),
            "gpu" => Ok(Self::Gpu),
            other => match other.strip_prefix("partial:") {
                Some(text) => {
                    let layers = text
                        .parse::<u32>()
                        .map_err(|_| serde::de::Error::custom(format!("bad placement {value}")))?;
                    if layers == 0 || layers > i32::MAX as u32 {
                        return Err(serde::de::Error::custom(format!("bad placement {value}")));
                    }
                    Ok(Self::Partial(layers))
                }
                None => Err(serde::de::Error::custom(format!("bad placement {value}"))),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placements {
    #[serde(default)]
    pub wake: Placement,
    #[serde(default)]
    pub vad: Placement,
    #[serde(default)]
    pub stt: Placement,
    #[serde(default)]
    pub eot: Placement,
    #[serde(default)]
    pub ocr: Placement,
    #[serde(default)]
    pub embed: Placement,
    #[serde(default)]
    pub detector: Placement,
    #[serde(default)]
    pub omni: Placement,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VramStatus {
    #[serde(default)]
    pub budget_mb: u64,
    #[serde(default)]
    pub used_mb: u64,
    #[serde(default)]
    pub free_mb: u64,
    #[serde(default)]
    pub available_mb: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_free_mb: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Residency {
    pub ears: bool,
    pub eyes: bool,
    pub omni: bool,
    #[serde(default)]
    pub placements: Placements,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EmbedVectors {
    pub images: Vec<Vec<f32>>,
    pub texts: Vec<Vec<f32>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EngineStatus {
    pub residency: Residency,
    pub listening: bool,
    pub vram: VramStatus,
}

fn is_zero_f32(value: &f32) -> bool {
    *value == 0.0
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    Hello {
        proto: u32,
    },
    Warm {
        #[serde(default)]
        ears: bool,
        #[serde(default)]
        eyes: bool,
        #[serde(default)]
        omni: bool,
    },
    Unload,
    Listen {
        mode: String,
        #[serde(default)]
        down: bool,
    },
    OmniCancel,
    Ocr {
        window: u64,
        #[serde(default)]
        rects: Vec<[i32; 4]>,
    },
    Embed {
        window: u64,
        #[serde(default)]
        rects: Vec<[i32; 4]>,
        #[serde(default)]
        texts: Vec<String>,
    },
    OmniText {
        t_ns: u64,
        text: String,
    },
    OmniAsk {
        id: u64,
        question: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grammar: Option<String>,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        lora_scale: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        grounding: bool,
    },
    OmniDecode {
        reason: String,
    },
    Status,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proto: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub residency: Option<Residency>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listening: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vectors: Option<EmbedVectors>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram: Option<VramStatus>,
}

impl Response {
    pub fn ok() -> Self {
        Self {
            ok: true,
            ..Self::default()
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(message.into()),
            ..Self::default()
        }
    }

    pub fn with_residency(mut self, residency: Residency) -> Self {
        self.residency = Some(residency);
        self
    }

    pub fn with_vram(mut self, vram: VramStatus) -> Self {
        self.vram = Some(vram);
        self
    }
}

pub fn encode_line(value: &impl Serialize) -> io::Result<Vec<u8>> {
    let mut bytes =
        serde_json::to_vec(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub struct Control {
    stream: UnixStream,
    buf: Vec<u8>,
}

impl Control {
    pub fn new(stream: UnixStream, initial: &[u8]) -> Self {
        Self {
            stream,
            buf: initial.to_vec(),
        }
    }

    pub fn stream(&self) -> &UnixStream {
        &self.stream
    }

    pub fn into_stream(self) -> UnixStream {
        self.stream
    }

    pub fn write_line(&mut self, value: &impl Serialize) -> io::Result<()> {
        let bytes = encode_line(value)?;
        self.stream.write_all(&bytes)
    }

    pub fn take_line(&mut self) -> Option<Vec<u8>> {
        let pos = self.buf.iter().position(|&b| b == b'\n')?;
        let line = self.buf[..pos].to_vec();
        self.buf.drain(..=pos);
        Some(line)
    }

    pub fn read_more(&mut self) -> io::Result<bool> {
        let mut tmp = [0u8; 8192];
        let n = self.stream.read(&mut tmp)?;
        if n == 0 {
            return Ok(false);
        }
        self.buf.extend_from_slice(&tmp[..n]);
        Ok(true)
    }

    pub fn read_response(&mut self) -> io::Result<Response> {
        loop {
            if let Some(line) = self.take_line() {
                return serde_json::from_slice(&line)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e));
            }
            if !self.read_more()? {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "engine closed control connection",
                ));
            }
        }
    }
}

pub fn send_hello(socket: &UnixStream, fds: &[BorrowedFd<'_>]) -> io::Result<()> {
    let line = encode_line(&Command::Hello {
        proto: PROTO_VERSION,
    })?;
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(16))];
    let mut ctrl = rustix::net::SendAncillaryBuffer::new(&mut space);
    let ok = ctrl.push(rustix::net::SendAncillaryMessage::ScmRights(fds));
    if !ok {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "ancillary buffer too small",
        ));
    }
    let n = rustix::net::sendmsg(
        socket.as_fd(),
        &[IoSlice::new(&line)],
        &mut ctrl,
        rustix::net::SendFlags::empty(),
    )
    .map_err(io::Error::from)?;
    if n != line.len() {
        return Err(io::Error::new(
            io::ErrorKind::WriteZero,
            "short control handshake",
        ));
    }
    Ok(())
}

pub fn recv_hello(socket: &UnixStream) -> io::Result<(Command, Vec<OwnedFd>, Vec<u8>)> {
    let mut buf = [0u8; 4096];
    let mut iov = [IoSliceMut::new(&mut buf)];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(16))];
    let mut ctrl = rustix::net::RecvAncillaryBuffer::new(&mut space);
    let msg = rustix::net::recvmsg(
        socket.as_fd(),
        &mut iov,
        &mut ctrl,
        rustix::net::RecvFlags::empty(),
    )
    .map_err(io::Error::from)?;
    if msg.bytes == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "empty control handshake",
        ));
    }
    let mut fds = Vec::new();
    for message in ctrl.drain() {
        if let rustix::net::RecvAncillaryMessage::ScmRights(iter) = message {
            for fd in iter {
                fds.push(fd);
            }
        }
    }
    let data = &buf[..msg.bytes];
    let pos = data.iter().position(|&b| b == b'\n').ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "control handshake without newline",
        )
    })?;
    let command: Command = serde_json::from_slice(&data[..pos])
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok((command, fds, data[pos + 1..].to_vec()))
}

#[allow(clippy::missing_safety_doc)]
pub unsafe fn ring_from_fds<T: Copy>(
    shm: RawFd,
    event: RawFd,
) -> io::Result<lupa_core::ring::Ring<T>> {
    unsafe { lupa_core::ring::Ring::<T>::from_raw_fds(shm, event) }
}

#[allow(clippy::missing_safety_doc)]
pub unsafe fn pool_from_fd(fd: RawFd) -> io::Result<lupa_core::pool::PoolView> {
    unsafe { lupa_core::pool::PoolView::from_raw_fd(fd) }
}

pub type Rings = (
    lupa_core::ring::Ring<AudioFrame>,
    lupa_core::ring::Ring<FeedbackEvent>,
    lupa_core::ring::Ring<MediaDesc>,
    lupa_core::pool::PoolView,
);

pub fn fds_to_rings(mut fds: Vec<OwnedFd>) -> io::Result<Rings> {
    if fds.len() != HAND_FDS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("expected {HAND_FDS} fds, got {}", fds.len()),
        ));
    }
    let mut next = || fds.remove(0).into_raw_fd();
    let audio_shm = next();
    let audio_event = next();
    let feedback_shm = next();
    let feedback_event = next();
    let screen_shm = next();
    let screen_event = next();
    let pool_fd = next();
    let audio = unsafe { ring_from_fds::<AudioFrame>(audio_shm, audio_event)? };
    let feedback = unsafe { ring_from_fds::<FeedbackEvent>(feedback_shm, feedback_event)? };
    let screen = unsafe { ring_from_fds::<MediaDesc>(screen_shm, screen_event)? };
    let pool = unsafe { pool_from_fd(pool_fd)? };
    Ok((audio, feedback, screen, pool))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_event_encodes_and_decodes_every_kind() {
        let partial = FeedbackEvent::partial("hello", true, 0.75, 10)
            .decode()
            .unwrap();
        assert_eq!(
            partial,
            EngineEvent::Partial {
                text: "hello".to_string(),
                predicted: true,
                confidence: 0.75,
                t_ns: 10,
            }
        );
        assert_eq!(
            FeedbackEvent::final_text("done", 11).decode().unwrap(),
            EngineEvent::Final {
                text: "done".to_string(),
                t_ns: 11
            }
        );
        assert_eq!(
            FeedbackEvent::wake(0.5, 13).decode().unwrap(),
            EngineEvent::Wake {
                score: 0.5,
                t_ns: 13
            }
        );
        assert_eq!(
            FeedbackEvent::eot_prob(0.9, 14).decode().unwrap(),
            EngineEvent::EotProb {
                prob: 0.9,
                t_ns: 14
            }
        );
        let levels = [0.1, 0.2, 0.3, 0.4, 0.5];
        assert_eq!(
            FeedbackEvent::levels(levels, 15).decode().unwrap(),
            EngineEvent::Levels { levels, t_ns: 15 }
        );
        let detection = FeedbackEvent::detection(
            7,
            Rect::new(1, 2, 3, 4),
            ElementKind::Button,
            0.9,
            Some("Save"),
            None,
            18,
        )
        .decode()
        .unwrap();
        assert_eq!(
            detection,
            EngineEvent::Detections {
                window: 7,
                rect: [1, 2, 3, 4],
                kind: ElementKind::Button,
                score: 0.9,
                text: Some("Save".to_string()),
                icon_label: None,
            }
        );
        let icon = FeedbackEvent::detection(
            7,
            Rect::new(5, 6, 7, 8),
            ElementKind::Icon,
            0.8,
            None,
            Some("delete"),
            19,
        )
        .decode()
        .unwrap();
        assert_eq!(
            icon,
            EngineEvent::Detections {
                window: 7,
                rect: [5, 6, 7, 8],
                kind: ElementKind::Icon,
                score: 0.8,
                text: None,
                icon_label: Some("delete".to_string()),
            }
        );
        assert_eq!(
            FeedbackEvent::omni_answer(7, "yes", 19).decode().unwrap(),
            EngineEvent::OmniAnswer {
                id: 7,
                text: "yes".to_string(),
                usage: OmniUsage::default(),
            }
        );
        assert_eq!(
            FeedbackEvent::omni_answer_with_usage(
                8,
                "ok",
                OmniUsage {
                    input_tokens: 10,
                    cached_tokens: 4,
                    output_tokens: 2,
                },
                20,
            )
            .decode()
            .unwrap(),
            EngineEvent::OmniAnswer {
                id: 8,
                text: "ok".to_string(),
                usage: OmniUsage {
                    input_tokens: 10,
                    cached_tokens: 4,
                    output_tokens: 2,
                },
            }
        );
        assert_eq!(
            FeedbackEvent::omni_token("tok", 20).decode().unwrap(),
            EngineEvent::OmniToken {
                text: "tok".to_string()
            }
        );
        assert_eq!(
            FeedbackEvent::omni_done(true, 21).decode().unwrap(),
            EngineEvent::OmniDone { cancelled: true }
        );
        let mut unknown = FeedbackEvent::final_text("", 0);
        unknown.kind = 999;
        assert!(unknown.decode().is_none());
    }

    #[test]
    fn feedback_event_truncates_text_on_char_boundary() {
        let long = "é".repeat(EVENT_TEXT_MAX);
        let event = FeedbackEvent::final_text(&long, 1);
        assert!(event.text_len as usize <= EVENT_TEXT_MAX);
        assert_eq!(event.text_len % 2, 0);
        let decoded = event.decode().unwrap();
        let EngineEvent::Final { text, .. } = decoded else {
            panic!("expected final");
        };
        assert_eq!(text.chars().count(), EVENT_TEXT_MAX / 2);
    }

    #[test]
    fn command_lines_use_tagged_json() {
        let bytes = encode_line(&Command::Warm {
            ears: true,
            eyes: true,
            omni: true,
        })
        .unwrap();
        assert!(bytes.ends_with(b"\n"));
        let parsed: Command = serde_json::from_slice(&bytes[..bytes.len() - 1]).unwrap();
        assert!(matches!(
            parsed,
            Command::Warm {
                ears: true,
                eyes: true,
                omni: true
            }
        ));
        let cancel: Command = serde_json::from_str(r#"{"cmd":"omni_cancel"}"#).unwrap();
        assert!(matches!(cancel, Command::OmniCancel));
        let ask: Command =
            serde_json::from_str(r#"{"cmd":"omni_ask","id":5,"question":"hi"}"#).unwrap();
        match ask {
            Command::OmniAsk {
                id,
                question,
                grammar,
                lora_scale,
                grounding,
            } => {
                assert_eq!(id, 5);
                assert_eq!(question, "hi");
                assert_eq!(grammar, None);
                assert_eq!(lora_scale, 0.0);
                assert!(!grounding);
            }
            other => panic!("unexpected {other:?}"),
        }
        let ask: Command = serde_json::from_str(
            r#"{"cmd":"omni_ask","id":6,"question":"go","grammar":"root ::= \"done\"","lora_scale":1.0,"grounding":true}"#,
        )
        .unwrap();
        match ask {
            Command::OmniAsk {
                id,
                question,
                grammar,
                lora_scale,
                grounding,
            } => {
                assert_eq!(id, 6);
                assert_eq!(question, "go");
                assert_eq!(grammar.as_deref(), Some("root ::= \"done\""));
                assert_eq!(lora_scale, 1.0);
                assert!(grounding);
            }
            other => panic!("unexpected {other:?}"),
        }
        let grounded = Command::OmniAsk {
            id: 7,
            question: "ground".to_string(),
            grammar: None,
            lora_scale: 1.0,
            grounding: true,
        };
        let encoded = encode_line(&grounded).unwrap();
        let decoded: Command = serde_json::from_slice(&encoded[..encoded.len() - 1]).unwrap();
        assert!(matches!(
            decoded,
            Command::OmniAsk { id: 7, lora_scale, grounding, .. }
                if lora_scale == 1.0 && grounding
        ));
        let plain = Command::OmniAsk {
            id: 8,
            question: "plain".to_string(),
            grammar: None,
            lora_scale: 0.0,
            grounding: false,
        };
        let encoded = encode_line(&plain).unwrap();
        assert!(!String::from_utf8_lossy(&encoded).contains("lora_scale"));
        assert!(!String::from_utf8_lossy(&encoded).contains("grounding"));
    }

    #[test]
    fn placement_serializes_partial_layers() {
        for (placement, text) in [
            (Placement::Off, "\"off\""),
            (Placement::Cpu, "\"cpu\""),
            (Placement::Gpu, "\"gpu\""),
            (Placement::Partial(17), "\"partial:17\""),
        ] {
            let encoded = serde_json::to_string(&placement).unwrap();
            assert_eq!(encoded, text);
            let decoded: Placement = serde_json::from_str(text).unwrap();
            assert_eq!(decoded, placement);
        }
        assert_eq!(Placement::Partial(17).partial_layers(), Some(17));
        assert!(Placement::Partial(17).is_gpu());
        assert!(!Placement::Cpu.is_gpu());
        assert!(serde_json::from_str::<Placement>("\"partial:0\"").is_err());
        assert!(serde_json::from_str::<Placement>("\"partial:x\"").is_err());
    }
}
