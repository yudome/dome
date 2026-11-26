const std = @import("std");
const Io = std.Io;

pub const strip = "━";

const from = [3]u8{ 0, 105, 255 };
const to = [3]u8{ 0, 255, 230 };
const pulse = "\x1b[1;96m";
const track = "\x1b[38;2;52;52;64m";
pub const reset = "\x1b[0m";

pub const Cells = struct { full: usize = 0, empty: usize = 0 };

pub fn cells(width: usize, ratio: f64) Cells {
    if (width == 0) return .{};
    const r = if (std.math.isNan(ratio)) 0 else std.math.clamp(ratio, 0, 1);
    const f = @min(@as(usize, @intFromFloat(@round(r * @as(f64, @floatFromInt(width))))), width);
    return .{ .full = f, .empty = width - f };
}

pub const Options = struct {
    width: usize,
    ratio: f64,
    phase: usize = 0,
};

pub fn draw(w: *Io.Writer, o: Options) !void {
    const ratio = if (std.math.isNan(o.ratio)) 0 else std.math.clamp(o.ratio, 0, 1);
    const width = @max(o.width, 1);
    const c = cells(width, ratio);
    const filling = ratio < 1 and c.full > 0;
    const head = if (filling) o.phase % c.full else std.math.maxInt(usize);
    var buf: [24]u8 = undefined;
    for (0..c.full) |i| {
        try w.writeAll(if (i == head) pulse else shade(&buf, i, width));
        try w.writeAll(strip);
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
    try t.expectEqual(Cells{ .full = 0, .empty = 10 }, cells(10, 0));
    try t.expectEqual(Cells{ .full = 10, .empty = 0 }, cells(10, 1));
    try t.expectEqual(Cells{ .full = 5, .empty = 5 }, cells(10, 0.5));
    try t.expectEqual(Cells{ .full = 0, .empty = 3 }, cells(3, 0.1));
    try t.expectEqual(Cells{ .full = 3, .empty = 0 }, cells(3, 2));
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

    try draw(&w, .{ .width = 6, .ratio = 1, .phase = 3 });
    try t.expect(std.mem.find(u8, w.buffered(), pulse) == null);
    try t.expectEqual(@as(usize, 6), std.mem.count(u8, w.buffered(), strip));
    try t.expect(std.mem.find(u8, w.buffered(), "\x1b[38;2;0;255;230m") != null);

    w = .fixed(&buf);
    try draw(&w, .{ .width = 6, .ratio = 0.5, .phase = 1 });
    try t.expect(std.mem.find(u8, w.buffered(), pulse) != null);
}
