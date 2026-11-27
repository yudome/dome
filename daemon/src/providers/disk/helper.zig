const std = @import("std");
const json = @import("../../primitives/json.zig");
const sock = @import("../../primitives/sock.zig");
const guardmod = @import("guard.zig");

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
