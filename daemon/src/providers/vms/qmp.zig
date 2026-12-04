const std = @import("std");
const sock = @import("../../primitives/sock.zig");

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
        var out: std.Io.Writer.Allocating = .init(allocator orelse std.heap.smp_allocator);
        defer out.deinit();
        try writeRequest(&out.writer, command, arguments);

        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        if (self.closed) return error.Closed;

        try self.connection.writeLine(out.written());

        while (true) {
            const line = try self.connection.readLine() orelse return error.Closed;
            if (std.mem.indexOf(u8, line, "\"return\"")) |_| return;
            if (std.mem.indexOf(u8, line, "\"error\"")) |_| return error.QmpRejected;
        }
    }
};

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
