const std = @import("std");

const Allocator = std.mem.Allocator;

pub fn containsIgnoreCase(text: []const u8, needle: []const u8) bool {
	return std.ascii.findIgnoreCase(text, needle) != null;
}

pub fn fuzzyScore(arena: Allocator, text: []const u8, search: []const u8) ?f64 {
	var buffer: [256]u8 = undefined;
	if (search.len <= buffer.len) return fuzzyMatchFold(text, std.ascii.lowerString(&buffer, search));

	const needle = lowerAlloc(arena, search) catch return null;
	return fuzzyMatchFold(text, needle);
}

pub fn rowScore(arena: Allocator, name: []const u8, keywords: []const []const u8, search: []const u8) ?f64 {
	var buffer: [256]u8 = undefined;
	const needle = if (search.len <= buffer.len) std.ascii.lowerString(&buffer, search) else lowerAlloc(arena, search) catch return null;

	var best: ?f64 = fuzzyMatchFold(name, needle);

	for (keywords) |keyword| {
		const score = (fuzzyMatchFold(keyword, needle) orelse continue) * 0.5;

		best = if (best) |value| @max(value, score) else score;
	}

	return best;
}

fn fuzzyMatchFold(target: []const u8, needle: []const u8) ?f64 {
	if (needle.len == 0) return 0;
	if (std.ascii.eqlIgnoreCase(target, needle)) return 1000;

	var found = findFold(target, 0, needle) orelse return null;
	var bonus: f64 = 0;

	while (true) {
		if (found == 0) {
			bonus = 200;
			break;
		}

		if (std.mem.findScalar(u8, " -_/.", std.ascii.toLower(target[found - 1])) != null) bonus = 100;

		found = findFold(target, found + 1, needle) orelse break;
	}

	const slack = @as(f64, @floatFromInt(target.len - needle.len));

	return 100 + bonus - slack * 0.2;
}

fn findFold(haystack: []const u8, start: usize, needle: []const u8) ?usize {
	if (needle.len == 0) return start;
	if (haystack.len < needle.len or start > haystack.len - needle.len) return null;
	const first = needle[0];
	const last = haystack.len - needle.len;
	var at = start;
	while (at <= last) : (at += 1) {
		if (std.ascii.toLower(haystack[at]) != first) continue;
		var k: usize = 1;
		while (k < needle.len) : (k += 1) {
			if (std.ascii.toLower(haystack[at + k]) != needle[k]) break;
		} else return at;
	}
	return null;
}

pub fn fuzzyMatch(target: []const u8, needle: []const u8) ?f64 {
	if (needle.len == 0) return 0;
	if (std.mem.eql(u8, target, needle)) return 1000;

	var found = std.mem.find(u8, target, needle) orelse return null;
	var bonus: f64 = 0;

	while (true) {
		if (found == 0) {
			bonus = 200;
			break;
		}

		if (std.mem.findScalar(u8, " -_/.", target[found - 1]) != null) bonus = 100;

		found = std.mem.findPos(u8, target, found + 1, needle) orelse break;
	}

	const slack = @as(f64, @floatFromInt(target.len - needle.len));

	return 100 + bonus - slack * 0.2;
}

pub fn lowerAlloc(arena: Allocator, text: []const u8) ![]const u8 {
	return std.ascii.allocLowerString(arena, text);
}

test "an exact name outranks a prefix and a miss scores nothing" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	try std.testing.expect(fuzzyScore(arena.allocator(), "foot", "foot").? > fuzzyScore(arena.allocator(), "footclient", "foot").?);
	try std.testing.expect(fuzzyScore(arena.allocator(), "foot", "zz") == null);
	try std.testing.expect(containsIgnoreCase("Hello", "ELL"));
}
