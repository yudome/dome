const std = @import("std");
const json = @import("../lib/text/json.zig");
const setStr = @import("../lib/text/str.zig").setStr;

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Job = struct {
	mutex: Io.Mutex = .init,
	running: bool = false,
	total: usize = 0,
	done: usize = 0,
	failed: usize = 0,
	label: []u8 = &.{},

	pub fn begin(self: *Job, io: Io, total: usize) bool {
		self.mutex.lockUncancelable(io);
		defer self.mutex.unlock(io);
		if (self.running) return false;
		self.running = true;
		self.total = total;
		self.done = 0;
		self.failed = 0;
		return true;
	}

	pub fn step(self: *Job, io: Io, allocator: Allocator, label: []const u8, ok: bool) void {
		self.mutex.lockUncancelable(io);
		defer self.mutex.unlock(io);
		self.done += 1;
		if (!ok) self.failed += 1;
		setStr(allocator, &self.label, label) catch {};
	}

	pub fn finish(self: *Job, io: Io) void {
		self.mutex.lockUncancelable(io);
		defer self.mutex.unlock(io);
		self.running = false;
	}

	pub fn deinit(self: *Job, allocator: Allocator) void {
		allocator.free(self.label);
		self.label = &.{};
	}

	pub fn write(self: *Job, io: Io, writer: *std.Io.Writer) !void {
		self.mutex.lockUncancelable(io);
		defer self.mutex.unlock(io);
		try writer.print("{{\"running\":{},\"total\":{d},\"done\":{d},\"failed\":{d},\"label\":", .{ self.running, self.total, self.done, self.failed });
		try json.encodeText(writer, self.label);
		try writer.writeAll("}");
	}
};

test "a job counts steps, keeps the last label and refuses a second start" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;
	var job: Job = .{};
	defer job.deinit(allocator);

	try std.testing.expect(job.begin(io, 2));
	try std.testing.expect(!job.begin(io, 5));
	job.step(io, allocator, "a", true);
	job.step(io, allocator, "b", false);
	job.finish(io);

	var buf: [128]u8 = undefined;
	var writer = std.Io.Writer.fixed(&buf);
	try job.write(io, &writer);
	try std.testing.expectEqualStrings("{\"running\":false,\"total\":2,\"done\":2,\"failed\":1,\"label\":\"b\"}", writer.buffered());
	try std.testing.expect(job.begin(io, 1));
}
