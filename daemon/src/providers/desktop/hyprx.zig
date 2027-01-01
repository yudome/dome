const std = @import("std");
const hypr = @import("../../lib/desktop/hypr.zig");
const json = @import("../../lib/text/json.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub fn query(io: Io, allocator: Allocator, command: []const u8) !json.Value {
	const body = try hypr.request(io, allocator, command);
	return (try json.parse(allocator, body)).value;
}

pub fn dispatch(io: Io, allocator: Allocator, comptime lua: []const u8, lua_args: anytype, comptime legacy: []const u8, legacy_args: anytype) !void {
	if (hypr.usingLua(io, allocator)) {
		const script = try std.fmt.allocPrint(allocator, lua, lua_args);
		defer allocator.free(script);
		const result = try hypr.ctl(io, allocator, &.{ "eval", script });
		result.deinit(allocator);
		return;
	}

	const command = try std.fmt.allocPrint(allocator, legacy, legacy_args);
	defer allocator.free(command);
	const answer = try hypr.request(io, allocator, command);
	allocator.free(answer);
}

pub const Slot = struct { slot: i64, version: i64 };

pub fn workspaceSlot(name: []const u8) ?Slot {
	var text = name;
	if (text.len > 0 and text[0] == 'v') text = text[1..];
	if (text.len == 0) return null;

	if (std.mem.indexOfScalar(u8, text, '.')) |dot| {
		const slot = std.fmt.parseInt(i64, text[0..dot], 10) catch return null;
		const version = std.fmt.parseInt(i64, text[dot + 1 ..], 10) catch return null;
		return .{ .slot = slot, .version = version };
	}

	const slot = std.fmt.parseInt(i64, text, 10) catch return null;
	return .{ .slot = slot, .version = 1 };
}
