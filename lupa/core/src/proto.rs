use crate::ids::AgentId;

pub mod op {
    pub const MOVE: u32 = 1;
    pub const BUTTON_DOWN: u32 = 2;
    pub const BUTTON_UP: u32 = 3;
    pub const SCROLL: u32 = 4;
    pub const KEY_DOWN: u32 = 5;
    pub const KEY_UP: u32 = 6;
    pub const TEXT: u32 = 7;
    pub const WAIT: u32 = 8;
    pub const BARRIER: u32 = 9;
    pub const CAPTURE: u32 = 10;
}

pub mod capture {
    pub const FULL: u32 = 1;
    pub const THUMBNAIL: u32 = 2;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputOp {
    pub kind: u32,
    pub agent: AgentId,
    pub flags: u16,
    pub window: u64,
    pub timestamp_ns: u64,
    pub x: f32,
    pub y: f32,
    pub code: u32,
    pub reserved: u32,
    pub payload: [u8; 24],
}

const _: () = assert!(std::mem::size_of::<InputOp>() == 64);

pub mod media {
    pub const KIND_VIDEO: u32 = 1;
    pub const KIND_AUDIO: u32 = 2;
    pub const FORMAT_VIDEO_RGBA8: u32 = 1;
    pub const FORMAT_AUDIO_F32: u32 = 2;
    pub mod kind {
        pub const SCREEN_TILE: u32 = 3;
    }
    pub mod flags {
        pub const THUMBNAIL: u32 = 1;
        pub const FULL: u32 = 2;
        pub const LAST: u32 = 4;
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaDesc {
    pub kind: u32,
    pub stream_id: u32,
    pub pts_ns: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: u32,
    pub channels: u32,
    pub sample_rate: u32,
    pub slot: u32,
    pub byte_len: u32,
    pub frames: u32,
    pub flags: u32,
    pub seq: u64,
}

impl MediaDesc {
    pub fn tile_x(&self) -> u32 {
        self.channels
    }

    pub fn tile_y(&self) -> u32 {
        self.sample_rate
    }

    pub fn set_tile(&mut self, x: u32, y: u32) {
        self.channels = x;
        self.sample_rate = y;
    }
}

const _: () = assert!(std::mem::size_of::<MediaDesc>() == 64);

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};

    #[test]
    fn layout_offsets() {
        assert_eq!(size_of::<InputOp>(), 64);
        assert_eq!(align_of::<InputOp>(), 8);
        assert_eq!(offset_of!(InputOp, kind), 0);
        assert_eq!(offset_of!(InputOp, agent), 4);
        assert_eq!(offset_of!(InputOp, flags), 6);
        assert_eq!(offset_of!(InputOp, window), 8);
        assert_eq!(offset_of!(InputOp, timestamp_ns), 16);
        assert_eq!(offset_of!(InputOp, x), 24);
        assert_eq!(offset_of!(InputOp, y), 28);
        assert_eq!(offset_of!(InputOp, code), 32);
        assert_eq!(offset_of!(InputOp, reserved), 36);
        assert_eq!(offset_of!(InputOp, payload), 40);
        assert_eq!(size_of::<AgentId>(), 2);
        assert_eq!(size_of::<[u8; 24]>(), 24);
    }

    #[test]
    fn media_desc_layout() {
        assert_eq!(size_of::<MediaDesc>(), 64);
        assert_eq!(align_of::<MediaDesc>(), 8);
        assert_eq!(offset_of!(MediaDesc, kind), 0);
        assert_eq!(offset_of!(MediaDesc, stream_id), 4);
        assert_eq!(offset_of!(MediaDesc, pts_ns), 8);
        assert_eq!(offset_of!(MediaDesc, width), 16);
        assert_eq!(offset_of!(MediaDesc, height), 20);
        assert_eq!(offset_of!(MediaDesc, stride), 24);
        assert_eq!(offset_of!(MediaDesc, format), 28);
        assert_eq!(offset_of!(MediaDesc, channels), 32);
        assert_eq!(offset_of!(MediaDesc, sample_rate), 36);
        assert_eq!(offset_of!(MediaDesc, slot), 40);
        assert_eq!(offset_of!(MediaDesc, byte_len), 44);
        assert_eq!(offset_of!(MediaDesc, frames), 48);
        assert_eq!(offset_of!(MediaDesc, flags), 52);
        assert_eq!(offset_of!(MediaDesc, seq), 56);
        assert_ne!(media::KIND_VIDEO, media::KIND_AUDIO);
        assert_ne!(media::FORMAT_VIDEO_RGBA8, media::FORMAT_AUDIO_F32);
        assert_ne!(media::kind::SCREEN_TILE, media::KIND_VIDEO);
        assert_ne!(media::kind::SCREEN_TILE, media::KIND_AUDIO);
        assert_ne!(media::flags::THUMBNAIL, media::flags::FULL);
        assert_ne!(media::flags::LAST, media::flags::FULL);
    }

    #[test]
    fn media_desc_tile_accessors_alias_channels_and_sample_rate() {
        let mut desc = MediaDesc {
            kind: media::kind::SCREEN_TILE,
            stream_id: 7,
            pts_ns: 1,
            width: 128,
            height: 128,
            stride: 512,
            format: media::FORMAT_VIDEO_RGBA8,
            channels: 0,
            sample_rate: 0,
            slot: 0,
            byte_len: 65536,
            frames: 1,
            flags: media::flags::FULL,
            seq: 1,
        };
        desc.set_tile(256, 384);
        assert_eq!(desc.channels, 256);
        assert_eq!(desc.sample_rate, 384);
        assert_eq!(desc.tile_x(), 256);
        assert_eq!(desc.tile_y(), 384);
    }

    #[test]
    fn op_kinds_are_distinct() {
        let kinds = [
            op::MOVE,
            op::BUTTON_DOWN,
            op::BUTTON_UP,
            op::SCROLL,
            op::KEY_DOWN,
            op::KEY_UP,
            op::TEXT,
            op::WAIT,
            op::BARRIER,
            op::CAPTURE,
        ];
        assert_eq!(op::CAPTURE, 10);
        assert_eq!(capture::FULL, 1);
        assert_eq!(capture::THUMBNAIL, 2);
        for (i, a) in kinds.iter().enumerate() {
            for b in &kinds[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }
}
