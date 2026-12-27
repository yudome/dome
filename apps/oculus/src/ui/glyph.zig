pub const volume_high: u21 = 0xF057E;
pub const volume_medium: u21 = 0xF0580;
pub const volume_low: u21 = 0xF057F;
pub const volume_off: u21 = 0xF0581;
pub const rewind: u21 = 0xF045F;
pub const fast_forward: u21 = 0xF0211;
pub const play: u21 = 0xF040A;
pub const pause: u21 = 0xF03E4;
pub const subtitles: u21 = 0xF0A16;
pub const more: u21 = 0xF013E;
pub const check: u21 = 0xF012C;
pub const drop: u21 = 0xF0120;
pub const folder: u21 = 0xF0770;
pub const repeat: u21 = 0xF0456;
pub const speed: u21 = 0xF04C5;

pub const all = [_]u21{ volume_high, volume_medium, volume_low, volume_off, rewind, fast_forward, play, pause, subtitles, more, check, drop, folder, repeat, speed };

pub fn volume(level: f64, muted: bool) u21 {
    if (muted or level <= 0) return volume_off;
    if (level < 34) return volume_low;
    if (level < 67) return volume_medium;
    return volume_high;
}
