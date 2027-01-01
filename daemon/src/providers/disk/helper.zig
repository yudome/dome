const std = @import("std");
const json = @import("../../lib/text/json.zig");
const sock = @import("../../lib/sys/sock.zig");
const guardmod = @import("../../lib/fs/guard.zig");

const Allocator = std.mem.Allocator;

pub fn request(allocator: Allocator, body: []const u8) !std.json.Parsed(json.Value) {
	var buffer: [1024 * 1024]u8 = undefined;
	var connection = try sock.Connection.connect(guardmod.fsdSocket(), &buffer);
	defer connection.close();

	try connection.writeLine(body);
	const line = try connection.readLine() orelse return error.NoReply;
	const parsed = try json.parse(allocator, line);

	if (!json.flag(parsed.value, "ok")) {
		parsed.deinit();
		return error.HelperDenied;
	}

	return parsed;
}

pub fn field(writer: *std.Io.Writer, key: []const u8, text: []const u8) !void {
	try writer.writeAll(key);
	try json.encodeText(writer, text);
}
