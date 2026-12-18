const std = @import("std");

const Allocator = std.mem.Allocator;

pub fn containsIgnoreCase(text: []const u8, needle: []const u8) bool {
	if (needle.len == 0) return true;
	if (needle.len > text.len) return false;

	var index: usize = 0;

	while (index + needle.len <= text.len) : (index += 1) {
		if (std.ascii.eqlIgnoreCase(text[index .. index + needle.len], needle)) return true;
	}

	return false;
}

pub fn fuzzyScore(arena: Allocator, text: []const u8, search: []const u8) ?f64 {
	const target = lowerAlloc(arena, text) catch return null;
	const needle = lowerAlloc(arena, search) catch return null;

	return fuzzyMatch(target, needle);
}

pub fn rowScore(arena: Allocator, name: []const u8, keywords: []const []const u8, search: []const u8) ?f64 {
	var best: ?f64 = fuzzyScore(arena, name, search);

	for (keywords) |keyword| {
		const score = (fuzzyScore(arena, keyword, search) orelse continue) * 0.5;

		best = if (best) |value| @max(value, score) else score;
	}

	return best;
}

pub fn fuzzyMatch(target: []const u8, needle: []const u8) ?f64 {
	if (needle.len == 0) return 0;
	if (std.mem.eql(u8, target, needle)) return 1000;

	var found = std.mem.indexOf(u8, target, needle) orelse return null;
	var bonus: f64 = 0;

	while (true) {
		if (found == 0) {
			bonus = 200;
			break;
		}

		if (std.mem.indexOfScalar(u8, " -_/.", target[found - 1]) != null) bonus = 100;

		found = std.mem.indexOfPos(u8, target, found + 1, needle) orelse break;
	}

	const slack = @as(f64, @floatFromInt(target.len - needle.len));

	return 100 + bonus - slack * 0.2;
}

pub fn lowerAlloc(arena: Allocator, text: []const u8) ![]const u8 {
	const out = try arena.alloc(u8, text.len);

	for (text, 0..) |ch, index| {
		out[index] = std.ascii.toLower(ch);
	}

	return out;
}

test "an exact name outranks a prefix and a miss scores nothing" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	try std.testing.expect(fuzzyScore(arena.allocator(), "foot", "foot").? > fuzzyScore(arena.allocator(), "footclient", "foot").?);
	try std.testing.expect(fuzzyScore(arena.allocator(), "foot", "zz") == null);
	try std.testing.expect(containsIgnoreCase("Hello", "ELL"));
}
