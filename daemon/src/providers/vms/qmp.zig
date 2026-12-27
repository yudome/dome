const std = @import("std");
const sock = @import("../../lib/sys/sock.zig");

const Allocator = std.mem.Allocator;

pub const Qmp = struct {
    io: std.Io,
    mutex: std.Io.Mutex = .init,
    closed: bool = false,
    connection: sock.Connection,
    buffer: [256 * 1024]u8 = undefined,

    pub fn init(self: *Qmp, io: std.Io, path: []const u8) !void {
        self.* = .{ .io = io, .connection = undefined };
        self.connection = try sock.Connection.connect(path, &self.buffer);
        errdefer self.connection.close();
        _ = try self.connection.readLine() orelse return error.NoGreeting;
        try self.execute(null, "qmp_capabilities", null);
    }

    pub fn close(self: *Qmp) void {
        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        if (self.closed) return;
        self.closed = true;
        self.connection.close();
    }

    pub fn execute(self: *Qmp, allocator: ?Allocator, command: []const u8, arguments: ?[]const u8) !void {
        _ = try self.ask(allocator, command, arguments, "");
    }

    pub fn balloon(self: *Qmp, bytes: u64) !void {
        var buffer: [64]u8 = undefined;
        try self.execute(null, "balloon", try std.fmt.bufPrint(&buffer, "{{\"value\":{d}}}", .{bytes}));
    }

    pub fn balloonActual(self: *Qmp) !u64 {
        return self.ask(null, "query-balloon", null, "\"actual\":");
    }

    fn ask(self: *Qmp, allocator: ?Allocator, command: []const u8, arguments: ?[]const u8, field: []const u8) !u64 {
        var out: std.Io.Writer.Allocating = .init(allocator orelse std.heap.smp_allocator);
        defer out.deinit();
        try writeRequest(&out.writer, command, arguments);

        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        if (self.closed) return error.Closed;

        try self.connection.writeLine(out.written());

        while (true) {
            const line = try self.connection.readLine() orelse return error.Closed;
            if (std.mem.indexOf(u8, line, "\"return\"")) |_| return if (field.len == 0) 0 else numberAfter(line, field) orelse error.NoField;
            if (std.mem.indexOf(u8, line, "\"error\"")) |_| return error.QmpRejected;
        }
    }
};

fn numberAfter(line: []const u8, field: []const u8) ?u64 {
    const at = std.mem.indexOf(u8, line, field) orelse return null;
    const rest = std.mem.trimStart(u8, line[at + field.len ..], " ");
    var end: usize = 0;
    while (end < rest.len and std.ascii.isDigit(rest[end])) end += 1;
    return std.fmt.parseInt(u64, rest[0..end], 10) catch null;
}

test "the balloon size is read from the reply" {
    try std.testing.expectEqual(@as(?u64, 1073741824), numberAfter("{\"return\": {\"actual\": 1073741824}}", "\"actual\":"));
    try std.testing.expectEqual(@as(?u64, null), numberAfter("{\"return\": {}}", "\"actual\":"));
}

fn writeRequest(writer: *std.Io.Writer, command: []const u8, arguments: ?[]const u8) !void {
    try writer.writeAll("{\"execute\":");
    try std.json.Stringify.encodeJsonString(command, .{}, writer);
    if (arguments) |body| {
        try writer.writeAll(",\"arguments\":");
        try writer.writeAll(body);
    }
    try writer.writeAll("}");
}

test "qmp requests escape the command and keep arguments raw" {
    var buffer: [128]u8 = undefined;
    var writer = std.Io.Writer.fixed(&buffer);
    try writeRequest(&writer, "a\"b", "{\"value\":0}");
    try std.testing.expectEqualStrings("{\"execute\":\"a\\\"b\",\"arguments\":{\"value\":0}}", writer.buffered());
}
