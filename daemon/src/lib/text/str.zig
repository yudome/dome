const std = @import("std");

pub fn setStr(allocator: std.mem.Allocator, slot: *[]u8, value: []const u8) !void {
	const copy = try allocator.dupe(u8, value);
	allocator.free(slot.*);
	slot.* = copy;
}

pub fn luaString(body: []const u8, key: []const u8) ?[]const u8 {
	var at: usize = 0;
	while (std.mem.indexOfPos(u8, body, at, key)) |found| {
		at = found + key.len;
		var index = at;
		while (index < body.len and (body[index] == ' ' or body[index] == '\t')) index += 1;
		if (index >= body.len or body[index] != '=') continue;
		index += 1;
		while (index < body.len and (body[index] == ' ' or body[index] == '\t')) index += 1;
		if (index >= body.len or (body[index] != '"' and body[index] != '\'')) return null;
		const end = std.mem.indexOfScalarPos(u8, body, index + 1, body[index]) orelse return null;
		return body[index + 1 .. end];
	}
	return null;
}

test "setStr replaces and frees" {
	var slot: []u8 = try std.testing.allocator.dupe(u8, "old");
	defer std.testing.allocator.free(slot);

	try setStr(std.testing.allocator, &slot, "new");
	try std.testing.expectEqualStrings("new", slot);
}

test "luaString reads a quoted value after its key" {
	try std.testing.expectEqualStrings("wipe", luaString("wallpaperTransition = \"wipe\",", "wallpaperTransition").?);
	try std.testing.expectEqualStrings("/a", luaString("wallpaperDir = '/b', wallpaper = '/a'", "wallpaper").?);
	try std.testing.expect(luaString("other = 1", "wallpaperTransition") == null);
}
