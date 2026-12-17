use lupa_core::ids::{AgentId, ElementId};
use lupa_eyes::{ElementKind, Rect};
use lupa_ink::Stroke;

pub const MAX_CROP_SIDE: u16 = 196;
pub const PATCH_PX: u32 = 14;
pub const MAX_DIGEST_MARKS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixedText<const N: usize> {
    buf: [u8; N],
    len: u16,
}

impl<const N: usize> FixedText<N> {
    pub const fn empty() -> Self {
        Self {
            buf: [0; N],
            len: 0,
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        let mut out = Self::empty();
        for ch in s.chars() {
            let mut tmp = [0u8; 4];
            let enc = ch.encode_utf8(&mut tmp).as_bytes();
            let len = out.len as usize;
            if len + enc.len() > N {
                break;
            }
            out.buf[len..len + enc.len()].copy_from_slice(enc);
            out.len = (len + enc.len()) as u16;
        }
        out
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len as usize]).unwrap_or("")
    }

    pub const fn len(&self) -> usize {
        self.len as usize
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl<const N: usize> Default for FixedText<N> {
    fn default() -> Self {
        Self::empty()
    }
}

pub type Text = FixedText<256>;
pub type TitleText = FixedText<128>;
pub type ShortText = FixedText<64>;
pub type MarkText = FixedText<48>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioSource {
    Mic,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PcmRef {
    pub offset: u32,
    pub frames: u32,
    pub rate_hz: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioChunk {
    pub source: AudioSource,
    pub t0_ns: u64,
    pub frames: PcmRef,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TranscriptPartial {
    pub t_ns: u64,
    pub text: Text,
    pub predicted: bool,
    pub confidence: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TranscriptFinal {
    pub t_ns: u64,
    pub text: Text,
    pub confidence: f32,
}

pub fn crop_tokens(width: u16, height: u16) -> u32 {
    if width == 0 || height == 0 {
        return 0;
    }
    let pw = (width as u32).div_ceil(PATCH_PX);
    let ph = (height as u32).div_ceil(PATCH_PX);
    pw * ph
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CropRef {
    pub pool_slot: u32,
    pub width: u16,
    pub height: u16,
}

impl CropRef {
    pub fn tokens(&self) -> u32 {
        crop_tokens(self.width, self.height)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DigestMark {
    pub id: ElementId,
    pub kind: ElementKind,
    pub text_delta: MarkText,
    pub rect: Rect,
    pub removed: bool,
}

impl DigestMark {
    pub const fn empty() -> Self {
        Self {
            id: ElementId(0),
            kind: ElementKind::Other,
            text_delta: FixedText::empty(),
            rect: Rect::new(0, 0, 0, 0),
            removed: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenDigest {
    pub t_ns: u64,
    pub window: u64,
    pub app: ShortText,
    pub title: TitleText,
    pub marks: [DigestMark; MAX_DIGEST_MARKS],
    pub marks_len: u8,
    pub crop: Option<CropRef>,
    pub thumbnail: bool,
}

impl ScreenDigest {
    pub fn marks(&self) -> &[DigestMark] {
        &self.marks[..self.marks_len as usize]
    }

    pub fn vision_tokens(&self, thumbnail_tokens: u32) -> u32 {
        let crop = self.crop.map_or(0, |c| c.tokens());
        let thumb = if self.thumbnail { thumbnail_tokens } else { 0 };
        crop + thumb + self.marks_len as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StrokeRef {
    pub id: u64,
    pub agent: Option<AgentId>,
    pub points: u16,
}

impl From<&Stroke> for StrokeRef {
    fn from(stroke: &Stroke) -> Self {
        Self {
            id: stroke.id,
            agent: stroke.agent,
            points: stroke.points.len().min(u16::MAX as usize) as u16,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InkEvent {
    pub t_ns: u64,
    pub stroke: StrokeRef,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IntentEvent {
    pub t_ns: u64,
    pub command: Text,
    pub target: TitleText,
    pub confidence: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlAction {
    Cancel,
    Pause,
    Resume,
    Stop,
    UserTouched(AgentId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlEvent {
    pub t_ns: u64,
    pub action: ControlAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaFrame {
    pub pts_ns: u64,
    pub slot: u32,
    pub width: u16,
    pub height: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaAudio {
    pub pts_ns: u64,
    pub slot: u32,
    pub frames: u32,
    pub rate_hz: u32,
}

#[allow(clippy::large_enum_variant)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    AudioChunk(AudioChunk),
    TranscriptPartial(TranscriptPartial),
    TranscriptFinal(TranscriptFinal),
    ScreenDigest(ScreenDigest),
    Ink(InkEvent),
    Intent(IntentEvent),
    Control(ControlEvent),
    MediaFrame(MediaFrame),
    MediaAudio(MediaAudio),
}

impl Event {
    pub fn timestamp(&self) -> u64 {
        match self {
            Self::AudioChunk(e) => e.t0_ns,
            Self::TranscriptPartial(e) => e.t_ns,
            Self::TranscriptFinal(e) => e.t_ns,
            Self::ScreenDigest(e) => e.t_ns,
            Self::Ink(e) => e.t_ns,
            Self::Intent(e) => e.t_ns,
            Self::Control(e) => e.t_ns,
            Self::MediaFrame(e) => e.pts_ns,
            Self::MediaAudio(e) => e.pts_ns,
        }
    }
}
