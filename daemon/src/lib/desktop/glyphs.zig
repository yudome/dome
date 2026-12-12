const std = @import("std");
const exec = @import("../sys/exec.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub fn resolve(io: Io, allocator: Allocator, family: []const u8) ![]u8 {
	const name = if (family.len > 0) family else "sans";
	const result = try exec.run(io, allocator, &.{ "fc-match", "-f", "%{file}", name });
	defer result.deinit(allocator);
	if (result.code != 0) return error.NoFont;

	const path = std.mem.trim(u8, result.out, " \t\r\n");
	if (path.len == 0) return error.NoFont;

	return allocator.dupe(u8, path);
}
