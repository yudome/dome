const std = @import("std");

const Allocator = std.mem.Allocator;

extern fn dome_fc_match(family: [*:0]const u8, out: [*]u8, len: usize) c_int;

pub fn resolve(allocator: Allocator, family: []const u8) ![]u8 {
	const name = if (family.len > 0) family else "sans";
	const zname = try allocator.dupeSentinel(u8, name, 0);
	defer allocator.free(zname);
	var buffer: [4096]u8 = undefined;
	const written = dome_fc_match(zname.ptr, &buffer, buffer.len);
	if (written <= 0) return error.NoFont;
	return allocator.dupe(u8, buffer[0..@intCast(written)]);
}
