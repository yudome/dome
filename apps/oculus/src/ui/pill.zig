const std = @import("std");
const gl = @import("../gl.zig");
const glyph = @import("glyph.zig");
const Text = @import("text.zig").Text;
const Rect = gl.Rect;
const Color = gl.Color;

pub const k: f32 = 1.3;
pub const height: f32 = 66 * k;
pub const margin: f32 = 10;
pub const lift: f32 = 28;
pub const radius: f32 = 16 * k;
pub const window_width: f32 = 400 * k;
pub const window_height: f32 = 102 * k;
pub const time_size: f32 = 12 * k;
pub const title_size: f32 = 13 * k;

pub const tint = Color.rgba(0.08, 0.08, 0.09, 1);
pub const tint_strength: f32 = 0.5;
pub const flat_bg = Color.rgba(0.11, 0.11, 0.12, 1);
pub const track = Color.white(0.28);
pub const fill = Color.white(0.95);
pub const hover_bg = Color.white(0.14);

pub const Hit = enum { none, body, volume_icon, volume_bar, rewind, play, forward, subs, more, scrub };

pub const Layout = struct {
    body: Rect,
    floating: bool,
    volume_icon: Rect,
    volume_bar: Rect,
    rewind: Rect,
    play: Rect,
    forward: Rect,
    subs: ?Rect,
    more: Rect,
    elapsed: Rect,
    total: Rect,
    scrub: Rect,
    title: ?Rect,
    long: bool,

    pub fn hit(self: *const Layout, x: f32, y: f32) Hit {
        if (!self.body.contains(x, y)) return .none;
        const order = [_]struct { Hit, Rect }{
            .{ .volume_icon, self.volume_icon },
            .{ .volume_bar, self.volume_bar.inset(-4) },
            .{ .rewind, self.rewind },
            .{ .play, self.play },
            .{ .forward, self.forward },
            .{ .more, self.more },
            .{ .scrub, .{ .x = self.scrub.x - 6, .y = self.scrub.y - 6, .w = self.scrub.w + 12, .h = self.scrub.h + 12 } },
        };
        for (order) |o| if (o[1].contains(x, y)) return o[0];
        if (self.subs) |s| if (s.contains(x, y)) return .subs;
        return .body;
    }

    pub fn scrubValue(self: *const Layout, x: f32) f64 {
        return std.math.clamp((x - self.scrub.x) / self.scrub.w, 0, 1);
    }

    pub fn volumeValue(self: *const Layout, x: f32) f64 {
        return std.math.clamp((x - self.volume_bar.x) / self.volume_bar.w, 0, 1) * 100;
    }
};

pub fn fmtTime(buf: []u8, seconds: f64, long: bool) []const u8 {
    const s: u64 = if (std.math.isFinite(seconds) and seconds > 0) @intFromFloat(@floor(seconds)) else 0;
    if (long) return std.mem.print(buf, "{d}:{d:0>2}:{d:0>2}", .{ s / 3600, (s / 60) % 60, s % 60 }) catch "";
    return std.mem.print(buf, "{d:0>2}:{d:0>2}", .{ s / 60, s % 60 }) catch "";
}

fn square(cx: f32, cy: f32, size: f32) Rect {
    return .{ .x = cx - size / 2, .y = cy - size / 2, .w = size, .h = size };
}

pub fn layout(text: *Text, win_w: f32, win_h: f32, floating: bool, top_inset: f32, has_subs: bool, duration: f64, title: bool) Layout {
    const long = duration >= 3600;
    const body: Rect = if (floating) blk: {
        const w = std.math.clamp(win_w - 2 * margin, @min(300 * k, win_w - 8), 460 * k);
        break :blk .{ .x = (win_w - w) / 2, .y = win_h - height - lift, .w = w, .h = height };
    } else .{ .x = 0, .y = top_inset, .w = win_w, .h = win_h - top_inset };
    const pad: f32 = 12 * k;
    const row1 = body.y + 22 * k;
    const row2 = body.y + body.h - 18 * k;
    const vol_icon = square(body.x + pad + 11 * k, row1, 24 * k);
    const vol_w: f32 = (if (body.w > 360 * k) @as(f32, 60) else 44) * k;
    const volume_bar: Rect = .{ .x = vol_icon.x + vol_icon.w + 2 * k, .y = row1 - 7 * k, .w = vol_w, .h = 14 * k };
    const more = square(body.x + body.w - pad - 11 * k, row1, 24 * k);
    const subs: ?Rect = if (has_subs) square(more.x - 16 * k, row1, 24 * k) else null;
    const sample = if (long) "0:00:00" else "00:00";
    const tw = text.measure(sample, time_size, true) + 2;
    const elapsed: Rect = .{ .x = body.x + pad + 2 * k, .y = row2 - 7 * k, .w = tw, .h = 14 * k };
    const total: Rect = .{ .x = body.x + body.w - pad - 2 * k - tw, .y = row2 - 7 * k, .w = tw, .h = 14 * k };
    const scrub_x = elapsed.x + elapsed.w + 8 * k;
    const scrub: Rect = .{ .x = scrub_x, .y = row2 - 2 * k, .w = @max(10, total.x - 8 * k - scrub_x), .h = 4 * k };
    const title_rect: ?Rect = if (title) .{ .x = body.x + pad + 4 * k, .y = (row1 + row2) / 2 - 8 * k, .w = body.w - 2 * pad - 8 * k, .h = 16 * k } else null;
    return .{
        .body = body,
        .floating = floating,
        .volume_icon = vol_icon,
        .volume_bar = volume_bar,
        .rewind = square(body.cx() - 38 * k, row1, 30 * k),
        .play = square(body.cx(), row1, 34 * k),
        .forward = square(body.cx() + 38 * k, row1, 30 * k),
        .subs = subs,
        .more = more,
        .elapsed = elapsed,
        .total = total,
        .scrub = scrub,
        .title = title_rect,
        .long = long,
    };
}

pub const View = struct {
    alpha: f32,
    title_alpha: f32,
    paused: bool,
    time: f64,
    duration: f64,
    volume: f64,
    muted: bool,
    hover: Hit,
    pressed: Hit,
    scrub_active: bool,
    subs_on: bool,
    title: []const u8,
};

fn button(r: *gl.Renderer, text: *Text, box: Rect, cp: u21, size: f32, v: View, which: Hit) void {
    if (v.pressed == which) {
        r.rect(box, hover_bg.fade(v.alpha * 1.6), box.w / 2);
    } else if (v.hover == which) {
        r.rect(box, hover_bg.fade(v.alpha), box.w / 2);
    }
    text.icon(r, cp, box, size, Color.white(v.alpha));
}

fn bar(r: *gl.Renderer, rect: Rect, value: f64, a: f32, knob: f32) void {
    const h: f32 = rect.h;
    const y = rect.cy() - h / 2;
    r.rect(.{ .x = rect.x, .y = y, .w = rect.w, .h = h }, track.fade(a), h / 2);
    const fw = rect.w * @as(f32, @floatCast(std.math.clamp(value, 0, 1)));
    if (fw > 0) r.rect(.{ .x = rect.x, .y = y, .w = fw, .h = h }, fill.fade(a), h / 2);
    if (knob > 0) r.rect(.{ .x = rect.x + fw - knob, .y = rect.cy() - knob, .w = knob * 2, .h = knob * 2 }, Color.white(a), knob);
}

pub fn draw(r: *gl.Renderer, text: *Text, l: *const Layout, v: View) void {
    const a = v.alpha;
    if (l.floating) {
        r.frost(l.body, tint.fade(a), tint_strength, radius);
    }
    button(r, text, l.volume_icon, glyph.volume(v.volume, v.muted), 16 * k, v, .volume_icon);
    const vol_track: Rect = .{ .x = l.volume_bar.x, .y = l.volume_bar.cy() - 2 * k, .w = l.volume_bar.w, .h = 4 * k };
    bar(r, vol_track, if (v.muted) 0 else v.volume / 100, a, if (v.hover == .volume_bar or v.pressed == .volume_bar) 5 * k else 4 * k);
    button(r, text, l.rewind, glyph.rewind, 20 * k, v, .rewind);
    button(r, text, l.play, if (v.paused) glyph.play else glyph.pause, 24 * k, v, .play);
    button(r, text, l.forward, glyph.fast_forward, 20 * k, v, .forward);
    if (l.subs) |s| button(r, text, s, glyph.subtitles, 16 * k, v, .subs);
    if (l.subs != null and v.subs_on) {
        const s = l.subs.?;
        r.rect(.{ .x = s.cx() - 5 * k, .y = s.y + s.h - 3 * k, .w = 10 * k, .h = 2 * k }, Color.white(a * 0.9), k);
    }
    button(r, text, l.more, glyph.more, 16 * k, v, .more);
    var buf: [32]u8 = undefined;
    const time_col = Color.white(a * 0.92);
    const base = l.elapsed.cy() + text.capHeight(time_size) / 2;
    text.draw(r, fmtTime(&buf, v.time, l.long), l.elapsed.x, base, time_size, time_col, true);
    const total = fmtTime(&buf, v.duration, l.long);
    const tw = text.measure(total, time_size, true);
    text.draw(r, total, l.total.x + l.total.w - tw, base, time_size, time_col, true);
    const progress = if (v.duration > 0) v.time / v.duration else 0;
    const hot = v.hover == .scrub or v.scrub_active;
    const track_rect: Rect = .{ .x = l.scrub.x, .y = l.scrub.cy() - (if (hot) @as(f32, 2.5) else 1.5) * k, .w = l.scrub.w, .h = (if (hot) @as(f32, 5) else 3) * k };
    bar(r, track_rect, progress, a, (if (hot) @as(f32, 6) else 4) * k);
    if (l.title) |t| text.drawFit(r, v.title, t, title_size, Color.white(v.title_alpha * 0.9), true);
}

test "time formatting" {
    var buf: [32]u8 = undefined;
    try std.testing.expectEqualStrings("00:04", fmtTime(&buf, 4.9, false));
    try std.testing.expectEqualStrings("01:04", fmtTime(&buf, 64, false));
    try std.testing.expectEqualStrings("59:59", fmtTime(&buf, 3599.99, false));
    try std.testing.expectEqualStrings("1:00:00", fmtTime(&buf, 3600, true));
    try std.testing.expectEqualStrings("0:00:04", fmtTime(&buf, 4, true));
    try std.testing.expectEqualStrings("12:03:09", fmtTime(&buf, 12 * 3600 + 189, true));
    try std.testing.expectEqualStrings("00:00", fmtTime(&buf, -3, false));
    try std.testing.expectEqualStrings("00:00", fmtTime(&buf, std.math.nan(f64), false));
    try std.testing.expectEqualStrings("100:00", fmtTime(&buf, 6000, false));
}
