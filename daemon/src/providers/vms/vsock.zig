const std = @import("std");
const sock = @import("../../lib/sys/sock.zig");
const json = @import("../../lib/text/json.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

pub const port: u32 = 1024;
pub const key_name = "dome-vm-key";
pub const Key = [32]u8;

pub const Result = struct {
	code: u8 = 0,
	out: []u8,
	err: []u8,

	pub fn deinit(self: Result, allocator: Allocator) void {
		allocator.free(self.out);
		allocator.free(self.err);
	}
};

pub const Target = union(enum) {
	cid: u32,
	keyed: struct { cid: u32, key: Key },
	path: []const u8,
};

fn keyOf(target: *const Target) []const u8 {
	return if (target.* == .keyed) &target.keyed.key else "";
}

fn connect(target: Target, buffer: []u8) !sock.Connection {
	return switch (target) {
		.cid => |cid| sock.connectVsock(cid, port, buffer),
		.keyed => |vm| sock.connectVsock(vm.cid, port, buffer),
		.path => |path| sock.Connection.connect(path, buffer),
	};
}

/// A unix-socket guest also streams state pushes, so a reply can trail many lines.
fn replyLines(target: Target) usize {
	return switch (target) {
		.cid, .keyed => 20,
		.path => 100000,
	};
}

pub fn state(io: Io, allocator: Allocator, target: Target) ![]u8 {
	_ = io;
	const buffer = try std.heap.smp_allocator.alloc(u8, 4 * 1024 * 1024);
	defer std.heap.smp_allocator.free(buffer);

	var connection = try connect(target, buffer);
	defer connection.close();

	var line_buffer: [80]u8 = undefined;
	try connection.writeLine(try std.fmt.bufPrint(&line_buffer, "{{\"sync\":true,\"key\":\"{s}\"}}", .{keyOf(&target)}));

	var attempts: usize = 0;
	while (attempts < replyLines(target)) : (attempts += 1) {
		const line = try connection.readLine() orelse return error.NoReply;
		if (std.mem.indexOf(u8, line, "\"rev\"") != null) return allocator.dupe(u8, line);
	}

	return error.NoReply;
}

pub fn exec(io: Io, allocator: Allocator, target: Target, argv: []const []const u8) !Result {
	_ = io;
	const buffer = try std.heap.smp_allocator.alloc(u8, 32 * 1024 * 1024);
	defer std.heap.smp_allocator.free(buffer);

	var connection = try connect(target, buffer);
	defer connection.close();

	var out: std.Io.Writer.Allocating = .init(allocator);
	defer out.deinit();
	const writer = &out.writer;

	try writer.writeAll("{\"exec\":{\"argv\":[");

	for (argv, 0..) |arg, index| {
		if (index > 0) try writer.writeAll(",");
		try std.json.Stringify.encodeJsonString(arg, .{}, writer);
	}

	try writer.print("]}},\"key\":\"{s}\"}}", .{keyOf(&target)});
	try connection.writeLine(out.written());

	var attempts: usize = 0;
	while (attempts < replyLines(target)) : (attempts += 1) {
		const line = try connection.readLine() orelse return error.NoReply;

		var arena = std.heap.ArenaAllocator.init(allocator);
		defer arena.deinit();

		const parsed = try json.parse(arena.allocator(), line);

		if (json.field(parsed.value, "ok") == null) continue;

		return .{
			.code = @intCast(@max(json.integer(json.field(parsed.value, "code")), 0)),
			.out = try allocator.dupe(u8, json.textAt(parsed.value, "out")),
			.err = try allocator.dupe(u8, json.textAt(parsed.value, "err")),
		};
	}

	return error.NoReply;
}

test "a poll leaves no transfer buffer in the caller's arena" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const target: Target = .{ .path = "/nonexistent/yudaemond.sock" };
	if (exec(std.testing.io, arena.allocator(), target, &.{"true"})) |_| return error.TestUnexpectedResult else |_| {}
	if (state(std.testing.io, arena.allocator(), target)) |_| return error.TestUnexpectedResult else |_| {}
	try std.testing.expect(arena.queryCapacity() < 1024 * 1024);
}
