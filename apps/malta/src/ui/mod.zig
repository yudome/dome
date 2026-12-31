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
    if (winsize(std.posix.STDOUT_FILENO)) |w| return w.col;
    if (winsize(std.posix.STDERR_FILENO)) |w| return w.col;
    return 80;
}

fn winsize(fd: std.posix.fd_t) ?std.posix.winsize {
    var ws: std.posix.winsize = undefined;
    if (std.posix.system.ioctl(fd, std.posix.T.IOCGWINSZ, @intFromPtr(&ws)) != 0 or ws.col == 0 or ws.row == 0) return null;
    return ws;
}

pub fn wrapInto(out: *std.ArrayList(u8), gpa: std.mem.Allocator, text: []const u8, width: usize) void {
    var lines = std.mem.splitScalar(u8, text, '\n');
    var first = true;
    while (lines.next()) |line| {
        if (!first) out.append(gpa, '\n') catch {};
        first = false;
        wrapLine(out, gpa, line, width);
    }
}

fn wrapLine(out: *std.ArrayList(u8), gpa: std.mem.Allocator, line: []const u8, width: usize) void {
    const indent = @min(leadingSpaces(line) + 2, @max(width / 3, 1));
    var i: usize = 0;
    var col: usize = 0;
    var has_word = false;
    var pending: []const u8 = "";
    while (i < line.len) {
        if (line[i] == ' ' or line[i] == '\t') {
            const start = i;
            while (i < line.len and (line[i] == ' ' or line[i] == '\t')) i += 1;
            pending = line[start..i];
            continue;
        }
        const start = i;
        var visible: usize = 0;
        while (i < line.len and line[i] != ' ' and line[i] != '\t') {
            if (line[i] == 0x1b) {
                i = escapeEnd(line, i);
            } else {
                visible += 1;
                i += 1;
                while (i < line.len and (line[i] & 0xc0) == 0x80) i += 1;
            }
        }
        if (has_word and col + pending.len + visible > width) {
            out.append(gpa, '\n') catch {};
            var k: usize = 0;
            while (k < indent) : (k += 1) out.append(gpa, ' ') catch {};
            col = indent;
            pending = "";
        }
        out.appendSlice(gpa, pending) catch {};
        col += pending.len;
        out.appendSlice(gpa, line[start..i]) catch {};
        col += visible;
        if (visible > 0) has_word = true;
        pending = "";
    }
    out.appendSlice(gpa, pending) catch {};
}

fn leadingSpaces(line: []const u8) usize {
    var i: usize = 0;
    var n: usize = 0;
    while (i < line.len) {
        if (line[i] == 0x1b) {
            i = escapeEnd(line, i);
        } else if (line[i] == ' ' or line[i] == '\t') {
            n += 1;
            i += 1;
        } else break;
    }
    return n;
}

fn escapeEnd(line: []const u8, at: usize) usize {
    var i = at + 1;
    if (i < line.len and line[i] == '[') i += 1;
    while (i < line.len and !(line[i] >= 0x40 and line[i] <= 0x7e)) i += 1;
    return @min(i + 1, line.len);
}

test wrapInto {
    var buf: std.ArrayList(u8) = .empty;
    defer buf.deinit(std.testing.allocator);
    wrapInto(&buf, std.testing.allocator, "  mt install <name>  install a package from nixpkgs or Flathub", 40);
    try std.testing.expectEqualStrings("  mt install <name>  install a package\n    from nixpkgs or Flathub", buf.items);
    buf.clearRetainingCapacity();
    wrapInto(&buf, std.testing.allocator, "  ab  →  c", 10);
    try std.testing.expectEqualStrings("  ab  →  c", buf.items);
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

pub fn sourceStyle(source: []const u8) Style {
    return if (std.mem.eql(u8, source, "flathub")) .blue else .cyan;
}

pub fn writeStdout(bytes: []const u8) !void {
    try Io.File.stdout().writeStreamingAll(io, bytes);
}

fn writeStderrAll(bytes: []const u8) void {
    Io.File.stderr().writeStreamingAll(io, bytes) catch {};
}

const Kind = enum { info, warn, success, err, dim, plain };

fn emit(comptime kind: Kind, comptime fmt: []const u8, args: anytype, newline: bool, wrap: bool) void {
    if (quiet and kind != .err and kind != .warn) return;
    const prefix: []const u8, const style: ?Style = switch (kind) {
        .info => .{ "  ▸ ", .blue },
        .warn => .{ "  ! ", .yellow },
        .success => .{ "  ✓ ", .green },
        .err => .{ "  ✗ ", .red },
        .dim => .{ "", .dim },
        .plain => .{ "", null },
    };
    var buf: [8192]u8 = undefined;
    var w: Io.Writer = .fixed(&buf);
    if (color_err) if (style) |s| w.writeAll(s.code()) catch {};
    w.writeAll(prefix) catch {};
    if (color_err and style != null and kind != .dim) w.writeAll(Style.reset.code()) catch {};
    w.print(fmt, args) catch {};
    if (color_err and style != null) w.writeAll(Style.reset.code()) catch {};
    if (newline) w.writeAll("\n") catch {};
    if (!wrap) return writeStderrAll(w.buffered());
    var wrapped_buf: [8192]u8 = undefined;
    var fba: std.heap.FixedBufferAllocator = .init(&wrapped_buf);
    var wrapped: std.ArrayList(u8) = .empty;
    wrapInto(&wrapped, fba.allocator(), w.buffered(), termWidth());
    writeStderrAll(wrapped.items);
}

pub fn info(comptime fmt: []const u8, args: anytype) void {
    emit(.info, fmt, args, true, true);
}
pub fn warn(comptime fmt: []const u8, args: anytype) void {
    emit(.warn, fmt, args, true, true);
}
pub fn success(comptime fmt: []const u8, args: anytype) void {
    emit(.success, fmt, args, true, true);
}
pub fn err(comptime fmt: []const u8, args: anytype) void {
    emit(.err, fmt, args, true, true);
}
pub fn dim(comptime fmt: []const u8, args: anytype) void {
    emit(.dim, fmt, args, true, true);
}
pub fn plain(comptime fmt: []const u8, args: anytype) void {
    emit(.plain, fmt, args, true, true);
}
pub fn command(comptime fmt: []const u8, args: anytype) void {
    emit(.dim, fmt, args, true, false);
}
pub fn question(comptime fmt: []const u8, args: anytype) void {
    const q = quiet;
    quiet = false;
    defer quiet = q;
    emit(.plain, "  ? " ++ fmt, args, false, true);
}
