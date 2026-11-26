const std = @import("std");
const Io = std.Io;

pub const strip = "━";
pub const half = "╸";

const from = [3]u8{ 0, 105, 255 };
const to = [3]u8{ 0, 255, 230 };
const track = "\x1b[38;2;52;52;64m";
pub const reset = "\x1b[0m";

pub const Cells = struct { full: usize = 0, half: bool = false, empty: usize = 0 };

pub fn cells(width: usize, ratio: f64) Cells {
    if (width == 0) return .{};
    const r = if (std.math.isNan(ratio)) 0 else std.math.clamp(ratio, 0, 1);
    const units: usize = @intFromFloat(@round(r * @as(f64, @floatFromInt(width)) * 2));
    const full = @min(units / 2, width);
    const h = full < width and units % 2 == 1;
    return .{ .full = full, .half = h, .empty = width - full - @intFromBool(h) };
}

pub const Options = struct {
    width: usize,
    ratio: f64,
};

pub fn draw(w: *Io.Writer, o: Options) !void {
    const width = @max(o.width, 1);
    const c = cells(width, o.ratio);
    var buf: [24]u8 = undefined;
    for (0..c.full) |i| {
        try w.writeAll(shade(&buf, i, width));
        try w.writeAll(strip);
    }
    if (c.half) {
        try w.writeAll(shade(&buf, c.full, width));
        try w.writeAll(half);
    }
    if (c.empty > 0) {
        try w.writeAll(track);
        for (0..c.empty) |_| try w.writeAll(strip);
    }
    try w.writeAll(reset);
}

fn shade(buf: *[24]u8, i: usize, n: usize) []const u8 {
    const t: f64 = if (n <= 1) 0 else @as(f64, @floatFromInt(i)) / @as(f64, @floatFromInt(n - 1));
    const rgb = [3]u8{
        lerp(from[0], to[0], t),
        lerp(from[1], to[1], t),
        lerp(from[2], to[2], t),
    };
    return std.fmt.bufPrint(buf, "\x1b[38;2;{d};{d};{d}m", .{ rgb[0], rgb[1], rgb[2] }) catch "";
}

fn lerp(a: u8, b: u8, t: f64) u8 {
    const v = @as(f64, @floatFromInt(a)) + (@as(f64, @floatFromInt(b)) - @as(f64, @floatFromInt(a))) * t;
    return @intFromFloat(@round(v));
}

test cells {
    const t = std.testing;
    try t.expectEqual(Cells{ .empty = 10 }, cells(10, 0));
    try t.expectEqual(Cells{ .full = 10 }, cells(10, 1));
    try t.expectEqual(Cells{ .full = 5, .empty = 5 }, cells(10, 0.5));
    try t.expectEqual(Cells{ .full = 3, .empty = 2 }, cells(5, 0.62));
    try t.expectEqual(Cells{ .full = 3, .half = true, .empty = 2 }, cells(6, 0.55));
    try t.expectEqual(Cells{ .half = true, .empty = 5 }, cells(6, 0.1));
    try t.expectEqual(Cells{ .empty = 6 }, cells(6, 0.04));
    try t.expectEqual(Cells{ .full = 3 }, cells(3, 2));
    try t.expectEqual(Cells{}, cells(0, 0.5));
}

test shade {
    const t = std.testing;
    var buf: [24]u8 = undefined;
    try t.expectEqualStrings("\x1b[38;2;0;105;255m", shade(&buf, 0, 10));
    try t.expectEqualStrings("\x1b[38;2;0;255;230m", shade(&buf, 9, 10));
    try t.expectEqualStrings("\x1b[38;2;0;105;255m", shade(&buf, 0, 1));
    try t.expectEqualStrings("\x1b[38;2;0;188;241m", shade(&buf, 5, 10));
}

test draw {
    const t = std.testing;
    var buf: [1024]u8 = undefined;
    var w: std.Io.Writer = .fixed(&buf);

    try draw(&w, .{ .width = 6, .ratio = 1 });
    try t.expectEqual(@as(usize, 6), std.mem.count(u8, w.buffered(), strip));
    try t.expect(std.mem.find(u8, w.buffered(), half) == null);
    try t.expect(std.mem.find(u8, w.buffered(), "\x1b[38;2;0;255;230m") != null);

    w = .fixed(&buf);
    try draw(&w, .{ .width = 6, .ratio = 0.55 });
    try t.expect(std.mem.find(u8, w.buffered(), half) != null);
    try t.expectEqual(@as(usize, 5), std.mem.count(u8, w.buffered(), strip));
}
