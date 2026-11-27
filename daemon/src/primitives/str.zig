const std = @import("std");

pub fn setStr(allocator: std.mem.Allocator, slot: *[]u8, value: []const u8) !void {
	const copy = try allocator.dupe(u8, value);
	allocator.free(slot.*);
	slot.* = copy;
}

test "setStr replaces and frees" {
	var slot: []u8 = try std.testing.allocator.dupe(u8, "old");
	defer std.testing.allocator.free(slot);

	try setStr(std.testing.allocator, &slot, "new");
	try std.testing.expectEqualStrings("new", slot);
}
