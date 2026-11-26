const std = @import("std");
const Io = std.Io;

var io: Io = undefined;
var quiet = false;
var color_out = false;
var color_err = false;

pub fn init(io_: Io, env: *const std.process.Environ.Map) void {
    io = io_;
    const off = env.get("NO_COLOR") != null or std.mem.eql(u8, env.get("TERM") orelse "", "dumb");
    const force = env.get("CLICOLOR_FORCE") != null;
    color_out = force or (!off and (Io.File.stdout().isTty(io) catch false));
    color_err = force or (!off and (Io.File.stderr().isTty(io) catch false));
}

pub fn setQuiet(q: bool) void {
    quiet = q;
}

pub fn colorOnStdout() bool {
    return color_out;
}

pub fn stdinIsInteractive() bool {
    return Io.File.stdin().isTty(io) catch false;
}

pub fn stdoutIsInteractive() bool {
    return Io.File.stdout().isTty(io) catch false;
}

pub fn termWidth() usize {
    var ws: std.posix.winsize = undefined;
    if (std.posix.system.ioctl(std.posix.STDOUT_FILENO, std.posix.T.IOCGWINSZ, @intFromPtr(&ws)) != 0 or ws.col == 0) return 80;
    return ws.col;
}

pub const Style = enum {
    reset,
    bold,
    dim,
    red,
    green,
    yellow,
    blue,
    cyan,

    pub fn code(s: Style) []const u8 {
        return switch (s) {
            .reset => "\x1b[0m",
            .bold => "\x1b[1m",
            .dim => "\x1b[2m",
            .red => "\x1b[31m",
            .green => "\x1b[32m",
            .yellow => "\x1b[33m",
            .blue => "\x1b[34m",
            .cyan => "\x1b[36m",
        };
    }

    pub fn ansi(s: Style) u8 {
        return switch (s) {
            .red => 1,
            .green => 2,
            .yellow => 3,
            .blue => 4,
            else => 6,
        };
    }
};

pub fn sourceStyle(s: []const u8) Style {
    if (std.mem.eql(u8, s, "aur") or std.mem.eql(u8, s, "foreign")) return .yellow;
    if (std.mem.eql(u8, s, "flatpak")) return .blue;
    if (std.mem.eql(u8, s, "appimage") or std.mem.eql(u8, s, "deb") or std.mem.eql(u8, s, "rpm") or std.mem.eql(u8, s, "pkg")) return .red;
    return .cyan;
}

pub fn writeStdoutAll(bytes: []const u8) void {
    Io.File.stdout().writeStreamingAll(io, bytes) catch {};
}

pub fn writeStderrAll(bytes: []const u8) void {
    Io.File.stderr().writeStreamingAll(io, bytes) catch {};
}

const Kind = enum { info, warn, success, err, notice, dim, skip, plain, top, branch, end };

fn emit(comptime kind: Kind, comptime fmt: []const u8, args: anytype, newline: bool) void {
    if (quiet and kind != .err and kind != .warn) return;
    const prefix: []const u8, const style: ?Style = switch (kind) {
        .info => .{ "  ▸ ", .blue },
        .warn => .{ "  ! ", .yellow },
        .success => .{ "  ✓ ", .green },
        .err => .{ "  ✗ ", .red },
        .notice => .{ "  ▸ ", .cyan },
        .dim => .{ "", .dim },
        .skip => .{ "  - ", .dim },
        .plain => .{ "", null },
        .top => .{ "  ┌─ ", .blue },
        .branch => .{ "  ├─ ", .blue },
        .end => .{ "  └─ ", .blue },
    };
    var buf: [8192]u8 = undefined;
    var w: Io.Writer = .fixed(&buf);
    if (color_err) if (style) |s| w.writeAll(s.code()) catch {};
    w.writeAll(prefix) catch {};
    if (color_err and style != null and kind != .dim and kind != .skip) w.writeAll(Style.reset.code()) catch {};
    w.print(fmt, args) catch {};
    if (color_err and style != null) w.writeAll(Style.reset.code()) catch {};
    if (newline) w.writeAll("\n") catch {};
    writeStderrAll(w.buffered());
}

pub fn info(comptime fmt: []const u8, args: anytype) void {
    emit(.info, fmt, args, true);
}
pub fn warn(comptime fmt: []const u8, args: anytype) void {
    emit(.warn, fmt, args, true);
}
pub fn success(comptime fmt: []const u8, args: anytype) void {
    emit(.success, fmt, args, true);
}
pub fn err(comptime fmt: []const u8, args: anytype) void {
    emit(.err, fmt, args, true);
}
pub fn notice(comptime fmt: []const u8, args: anytype) void {
    emit(.notice, fmt, args, true);
}
pub fn dim(comptime fmt: []const u8, args: anytype) void {
    emit(.dim, fmt, args, true);
}
pub fn skip(comptime fmt: []const u8, args: anytype) void {
    emit(.skip, fmt, args, true);
}
pub fn plain(comptime fmt: []const u8, args: anytype) void {
    emit(.plain, fmt, args, true);
}
pub const Row = enum { top, mid, end };

fn rowPrefix(pos: Row) []const u8 {
    return switch (pos) {
        .top => "  ┌─ ",
        .mid => "  ├─ ",
        .end => "  └─ ",
    };
}

pub fn row(pos: Row, comptime fmt: []const u8, args: anytype) void {
    switch (pos) {
        .top => emit(.top, fmt, args, true),
        .mid => emit(.branch, fmt, args, true),
        .end => emit(.end, fmt, args, true),
    }
}

pub fn rowAccent(pos: Row, comptime fmt: []const u8, args: anytype) void {
    if (quiet) return;
    var buf: [8192]u8 = undefined;
    var w: Io.Writer = .fixed(&buf);
    if (color_err) w.writeAll(Style.green.code()) catch {};
    w.writeAll(rowPrefix(pos)) catch {};
    w.print(fmt, args) catch {};
    if (color_err) w.writeAll(Style.reset.code()) catch {};
    w.writeAll("\n") catch {};
    writeStderrAll(w.buffered());
}
pub fn blankLine() void {
    if (!quiet) writeStderrAll("\n");
}
pub fn question(comptime fmt: []const u8, args: anytype) void {
    const q = quiet;
    quiet = false;
    defer quiet = q;
    emit(.plain, "  ? " ++ fmt, args, false);
}

pub fn size(buf: []u8, bytes: u64) []const u8 {
    const b: f64 = @floatFromInt(bytes);
    if (bytes >= 1 << 30) return std.fmt.bufPrint(buf, "{d:.1} GB", .{b / (1 << 30)}) catch "";
    if (bytes >= 1 << 20) return std.fmt.bufPrint(buf, "{d:.1} MB", .{b / (1 << 20)}) catch "";
    return std.fmt.bufPrint(buf, "{d:.0} KB", .{b / 1024}) catch "";
}

test size {
    var buf: [32]u8 = undefined;
    try std.testing.expectEqualStrings("4.6 MB", size(&buf, 4823449));
    try std.testing.expectEqualStrings("12 KB", size(&buf, 12 * 1024));
}
