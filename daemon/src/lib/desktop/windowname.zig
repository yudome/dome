const std = @import("std");
const json = @import("../text/json.zig");

pub fn of(title: []const u8, app: []const u8) []const u8 {
	return if (title.len > 0) title else app;
}

pub fn has(title: []const u8, app: []const u8, text: []const u8) bool {
	return text.len == 0 or std.ascii.findIgnoreCase(title, text) != null or std.ascii.findIgnoreCase(app, text) != null;
}

pub fn find(clients: []const json.Value, wanted: []const u8) !json.Value {
	if (wanted.len == 0) return error.TargetGone;
	for (clients) |client| if (json.flag(client, "mapped") and std.mem.eql(u8, json.textAt(client, "address"), wanted)) return client;
	if (std.mem.startsWith(u8, wanted, "0x")) return error.TargetGone;
	for ([_]bool{ true, false }) |whole| {
		var found: ?json.Value = null;
		for (clients) |client| {
			if (!json.flag(client, "mapped")) continue;
			const title = json.textAt(client, "title");
			const app = json.textAt(client, "class");
			const hit = if (whole) std.ascii.eqlIgnoreCase(title, wanted) or std.ascii.eqlIgnoreCase(app, wanted) else has(title, app, wanted);
			if (!hit) continue;
			if (found != null) return error.SeveralWindows;
			found = client;
		}
		if (found) |client| return client;
	}
	return error.TargetGone;
}

test "a window is shown by its title, else its app" {
	try std.testing.expectEqualStrings("Notes", of("Notes", "org.app"));
	try std.testing.expectEqualStrings("org.app", of("", "org.app"));
}

test "a window is found by address, whole name, then part of it" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const parsed = try json.parse(arena.allocator(),
		\\[{"address":"0x1","mapped":true,"class":"org.kde.dolphin","title":"Downloads - Dolphin"},
		\\ {"address":"0x2","mapped":true,"class":"foot","title":"foot"},
		\\ {"address":"0x3","mapped":true,"class":"foot","title":"notes on foot care"},
		\\ {"address":"0x4","mapped":false,"class":"gimp","title":"gimp"}]
	);
	const list = json.list(parsed.value);
	for ([_][2][]const u8{ .{ "0x2", "0x2" }, .{ "downloads - dolphin", "0x1" }, .{ "Dolphin", "0x1" }, .{ "notes", "0x3" } }) |pair| {
		try std.testing.expectEqualStrings(pair[1], json.textAt(try find(list, pair[0]), "address"));
	}
	try std.testing.expectError(error.SeveralWindows, find(list, "foot"));
	for ([_][]const u8{ "gimp", "0x9", "" }) |gone| try std.testing.expectError(error.TargetGone, find(list, gone));
}
