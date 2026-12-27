const std = @import("std");
const Io = std.Io;

var io: Io = undefined;
var quiet = false;
var color_out = false;
var color_err = false;

pub fn init(io_: Io, env: *const std.process.Environ.Map) void {
    io = io_;
    main_thread = std.Thread.getCurrentId();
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

pub fn termHeight() usize {
    if (winsize(std.posix.STDOUT_FILENO)) |w| return w.row;
    if (winsize(std.posix.STDERR_FILENO)) |w| return w.row;
    return 24;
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
    wrapInto(&buf, std.testing.allocator, "  mt install <name>  install from the repos, the AUR or Flathub", 40);
    try std.testing.expectEqualStrings("  mt install <name>  install from the\n    repos, the AUR or Flathub", buf.items);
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

var captured: std.ArrayList(u8) = .empty;
var capturing = false;
var capture_depth: usize = 0;
var main_thread: ?std.Thread.Id = null;
var capture_lock: Io.Mutex = .init;

pub fn startCapture() void {
    capture_lock.lockUncancelable(io);
    defer capture_lock.unlock(io);
    if (capture_depth == 0) captured.clearRetainingCapacity();
    capture_depth += 1;
    capturing = true;
}

pub fn endCapture() void {
    capture_lock.lockUncancelable(io);
    defer capture_lock.unlock(io);
    capture_depth -|= 1;
    if (capture_depth > 0) return;
    capturing = false;
    writeStderrAll(captured.items);
    captured.clearRetainingCapacity();
}

fn emitWrite(bytes: []const u8) void {
    capture_lock.lockUncancelable(io);
    defer capture_lock.unlock(io);
    if (capturing and !isMainThread()) captured.appendSlice(std.heap.page_allocator, bytes) catch {} else writeStderrAll(bytes);
}

fn isMainThread() bool {
    const id = main_thread orelse return false;
    return std.Thread.getCurrentId() == id;
}

const Kind = enum { info, warn, success, err, notice, dim, skip, plain, top, branch, end };

fn emit(comptime kind: Kind, comptime fmt: []const u8, args: anytype, newline: bool, wrap: bool) void {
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
    if (!wrap) return emitWrite(w.buffered());
    var wrapped_buf: [8192]u8 = undefined;
    var fba: std.heap.FixedBufferAllocator = .init(&wrapped_buf);
    var wrapped: std.ArrayList(u8) = .empty;
    wrapInto(&wrapped, fba.allocator(), w.buffered(), termWidth());
    emitWrite(wrapped.items);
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
pub fn notice(comptime fmt: []const u8, args: anytype) void {
    emit(.notice, fmt, args, true, true);
}
pub fn dim(comptime fmt: []const u8, args: anytype) void {
    emit(.dim, fmt, args, true, true);
}
pub fn skip(comptime fmt: []const u8, args: anytype) void {
    emit(.skip, fmt, args, true, true);
}
pub fn plain(comptime fmt: []const u8, args: anytype) void {
    emit(.plain, fmt, args, true, true);
}
pub fn command(comptime fmt: []const u8, args: anytype) void {
    emit(.dim, fmt, args, true, false);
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
        .top => emit(.top, fmt, args, true, true),
        .mid => emit(.branch, fmt, args, true, true),
        .end => emit(.end, fmt, args, true, true),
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
    emit(.plain, "  ? " ++ fmt, args, false, true);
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

test "messages are buffered while a progress bar owns the terminal" {
    io = std.testing.io;
    startCapture();
    info("synced {d} repos", .{2});
    try std.testing.expect(std.mem.find(u8, captured.items, "synced 2 repos") != null);
    startCapture();
    info("nested", .{});
    endCapture();
    try std.testing.expect(capturing and capture_depth == 1);
    try std.testing.expect(std.mem.find(u8, captured.items, "nested") != null);
    capturing = false;
    capture_depth = 0;
    captured.clearRetainingCapacity();
}
