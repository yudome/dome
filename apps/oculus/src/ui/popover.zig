const std = @import("std");
const builtin = @import("builtin");
const gl = @import("../gl.zig");
const glyph = @import("glyph.zig");
const pill = @import("pill.zig");
const Text = @import("text.zig").Text;
const Track = @import("../player.zig").Track;
const Rect = gl.Rect;
const Color = gl.Color;

pub const Kind = enum { none, subs, menu };

pub const Action = union(enum) { none, sub: i64, speed: f64, loop, reveal };

pub const speeds = [_]f64{ 0.5, 0.75, 1, 1.25, 1.5, 2 };
const speed_labels = [_][]const u8{ "0.5", "0.75", "1", "1.25", "1.5", "2" };

pub const reveal_label = if (builtin.os.tag == .macos) "Show in Finder" else "Show in Folder";

const row_h: f32 = 30;
const pad: f32 = 6;
const text_size: f32 = 13;
const radius: f32 = 14;

pub const Item = struct {
    rect: Rect,
    action: Action,
    label: []const u8 = "",
    icon: u21 = 0,
    checked: bool = false,
    chip: bool = false,
};

pub const Layout = struct {
    box: Rect,
    items: [40]Item = undefined,
    n: usize = 0,
    header: ?Rect = null,

    fn add(self: *Layout, it: Item) void {
        if (self.n < self.items.len) {
            self.items[self.n] = it;
            self.n += 1;
        }
    }

    pub fn hit(self: *const Layout, x: f32, y: f32) ?usize {
        for (self.items[0..self.n], 0..) |it, i| if (it.rect.contains(x, y)) return i;
        return null;
    }
};

pub const State = struct {
    subs: []const Track,
    sid: i64,
    speed: f64,
    looping: bool,
};

fn place(anchor: Rect, body: Rect, win_w: f32, w: f32, h: f32) Rect {
    const x = std.math.clamp(anchor.x + anchor.w + 8 - w, 8, @max(8, win_w - w - 8));
    return .{ .x = x, .y = body.y - 6 - h, .w = w, .h = h };
}

pub fn layout(text: *Text, kind: Kind, anchor: Rect, body: Rect, win_w: f32, s: State) Layout {
    var l: Layout = .{ .box = undefined };
    switch (kind) {
        .none => {},
        .subs => {
            var w: f32 = 180;
            for (s.subs) |*t| w = @max(w, text.width(t.text(), text_size) + 64);
            w = @min(w, win_w - 16);
            const n: f32 = @floatFromInt(s.subs.len + 1);
            l.box = place(anchor, body, win_w, w, n * row_h + 2 * pad);
            var y = l.box.y + pad;
            l.add(.{ .rect = .{ .x = l.box.x + pad, .y = y, .w = w - 2 * pad, .h = row_h }, .action = .{ .sub = 0 }, .label = "Off", .checked = s.sid <= 0 });
            for (s.subs) |*t| {
                y += row_h;
                l.add(.{ .rect = .{ .x = l.box.x + pad, .y = y, .w = w - 2 * pad, .h = row_h }, .action = .{ .sub = t.id }, .label = t.text(), .checked = s.sid == t.id });
            }
        },
        .menu => {
            const room = body.y - 16;
            const w: f32 = 252;
            const h = 3 * row_h + 26 + 2 * pad;
            if (room >= h and win_w >= w + 16) {
                l.box = place(anchor, body, win_w, w, h);
                var y = l.box.y + pad;
                l.header = .{ .x = l.box.x + pad + 10, .y = y, .w = w - 2 * pad, .h = 22 };
                y += 22;
                const cw = (w - 2 * pad) / @as(f32, speeds.len);
                for (speeds, speed_labels, 0..) |sp, lab, i| {
                    l.add(.{ .rect = .{ .x = l.box.x + pad + cw * @as(f32, @floatFromInt(i)), .y = y, .w = cw, .h = row_h }, .action = .{ .speed = sp }, .label = lab, .checked = @abs(s.speed - sp) < 0.01, .chip = true });
                }
                y += row_h + 4;
                l.add(.{ .rect = .{ .x = l.box.x + pad, .y = y, .w = w - 2 * pad, .h = row_h }, .action = .loop, .label = "Loop", .icon = glyph.repeat, .checked = s.looping });
                y += row_h;
                l.add(.{ .rect = .{ .x = l.box.x + pad, .y = y, .w = w - 2 * pad, .h = row_h }, .action = .reveal, .label = reveal_label, .icon = glyph.folder });
            } else {
                l.box = .{ .x = body.x + 8, .y = body.y + 6, .w = body.w - 16, .h = row_h + 2 * pad };
                const icons: f32 = 2 * 34;
                const cw = (l.box.w - 2 * pad - icons) / @as(f32, speeds.len);
                var x = l.box.x + pad;
                for (speeds, speed_labels) |sp, lab| {
                    l.add(.{ .rect = .{ .x = x, .y = l.box.y + pad, .w = cw, .h = row_h }, .action = .{ .speed = sp }, .label = lab, .checked = @abs(s.speed - sp) < 0.01, .chip = true });
                    x += cw;
                }
                l.add(.{ .rect = .{ .x = x, .y = l.box.y + pad, .w = 34, .h = row_h }, .action = .loop, .icon = glyph.repeat, .checked = s.looping, .chip = true });
                x += 34;
                l.add(.{ .rect = .{ .x = x, .y = l.box.y + pad, .w = 34, .h = row_h }, .action = .reveal, .icon = glyph.folder, .chip = true });
            }
        },
    }
    return l;
}

pub fn draw(r: *gl.Renderer, text: *Text, l: *const Layout, hover: ?usize, alpha: f32, frosted: bool) void {
    if (alpha <= 0) return;
    if (frosted) r.frost(l.box, pill.tint.fade(alpha), pill.tint_strength, radius) else r.rect(l.box, Color.rgba(0.16, 0.16, 0.17, alpha), radius);
    if (l.header) |hd| text.drawFit(r, "Speed", hd, 11, Color.white(alpha * 0.55), false);
    const white = Color.white(alpha);
    for (l.items[0..l.n], 0..) |it, i| {
        const hot = hover != null and hover.? == i;
        if (it.chip) {
            const chip = it.rect.inset(2);
            if (it.checked) r.rect(chip, Color.white(alpha * 0.26), 8) else if (hot) r.rect(chip, pill.hover_bg.fade(alpha), 8);
            if (it.icon != 0) {
                text.icon(r, it.icon, chip, 16, if (it.checked or hot) white else Color.white(alpha * 0.7));
            } else {
                text.drawCentered(r, it.label, chip, 12, white);
            }
            continue;
        }
        if (hot) r.rect(it.rect, pill.hover_bg.fade(alpha), 8);
        const check_box: Rect = .{ .x = it.rect.x + it.rect.w - 28, .y = it.rect.y, .w = 24, .h = it.rect.h };
        var x = it.rect.x + 10;
        if (it.icon != 0) {
            text.icon(r, it.icon, .{ .x = x - 2, .y = it.rect.y, .w = 22, .h = it.rect.h }, 16, Color.white(alpha * 0.85));
            x += 26;
        }
        text.drawFit(r, it.label, .{ .x = x, .y = it.rect.y, .w = check_box.x - x - 4, .h = it.rect.h }, text_size, white, false);
        if (it.checked) text.icon(r, glyph.check, check_box, 16, white);
    }
}
