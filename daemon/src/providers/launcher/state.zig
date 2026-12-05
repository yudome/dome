const std = @import("std");
const proc = @import("../../lib/sys/proc.zig");
const usage_svc = @import("../../services/usage.zig");
const persist = @import("../../services/persist.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const usage_max = 10;
pub const history_max = 100;

pub const Usage = usage_svc.Usage;

pub const Saved = struct {
	name: []u8,
	command: []u8,
};

pub const Place = struct { x: i32, y: i32 };

pub const UsageEntry = usage_svc.Entry;

pub fn pushHistory(allocator: Allocator, list: *std.ArrayListUnmanaged([]u8), text: []const u8) void {
	const term = std.mem.trim(u8, text, " \t\r\n");
	if (term.len == 0 or std.mem.indexOfScalar(u8, term, '\n') != null) return;

	var index: usize = 0;
	while (index < list.items.len) {
		if (std.mem.eql(u8, list.items[index], term)) {
			allocator.free(list.orderedRemove(index));
			continue;
		}
		index += 1;
	}

	const owned = allocator.dupe(u8, term) catch return;
	list.append(allocator, owned) catch return allocator.free(owned);

	if (list.items.len > history_max) allocator.free(list.orderedRemove(0));
}

pub const formatHistory = persist.lines;

pub fn parsePlace(body: []const u8) ?Place {
	var it = std.mem.tokenizeAny(u8, body, " \t\r\n");
	const x = std.fmt.parseInt(i32, it.next() orelse return null, 10) catch return null;
	const y = std.fmt.parseInt(i32, it.next() orelse return null, 10) catch return null;
	return .{ .x = x, .y = y };
}

pub const parseUsage = usage_svc.parse;

pub fn dropGoneFiles(io: Io, allocator: Allocator, usage: *std.StringHashMapUnmanaged(Usage)) bool {
	var gone: std.ArrayListUnmanaged([]const u8) = .empty;
	defer gone.deinit(allocator);

	var it = usage.keyIterator();
	while (it.next()) |key| {
		if (!std.mem.startsWith(u8, key.*, "file:")) continue;
		if (proc.exists(io, key.*["file:".len..])) continue;
		gone.append(allocator, key.*) catch {};
	}

	for (gone.items) |key| {
		if (usage.fetchRemove(key)) |entry| allocator.free(entry.key);
	}

	return gone.items.len > 0;
}

pub fn formatUsage(io: Io, allocator: Allocator, list: []UsageEntry) ![]u8 {
	const items = usage_svc.keep(list, usage_max);

	var kept: usize = 0;
	for (items) |entry| {
		if (std.mem.startsWith(u8, entry.id, "file:") and !proc.exists(io, entry.id["file:".len..])) continue;
		items[kept] = entry;
		kept += 1;
	}

	return usage_svc.format(allocator, items[0..kept]);
}

pub fn parseSaved(allocator: Allocator, body: []const u8) std.ArrayListUnmanaged(Saved) {
	var next: std.ArrayListUnmanaged(Saved) = .empty;

	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |line| {
		const at = std.mem.indexOfScalar(u8, line, '\t');
		const name = std.mem.trim(u8, if (at) |index| line[0..index] else line, " \t\r");
		if (name.len == 0) continue;

		const command = if (at) |index| line[index + 1 ..] else name;

		next.append(allocator, .{
			.name = allocator.dupe(u8, name) catch continue,
			.command = allocator.dupe(u8, std.mem.trim(u8, command, "\r")) catch continue,
		}) catch continue;
	}

	return next;
}

pub fn formatSaved(allocator: Allocator, items: []const Saved) ![]u8 {
	var out: std.ArrayList(u8) = .empty;
	errdefer out.deinit(allocator);

	for (items) |entry| try persist.row(&out, allocator, &.{ entry.name, entry.command });

	return out.toOwnedSlice(allocator);
}

pub fn parseTerminal(body: []const u8) []const u8 {
	var name: []const u8 = "";

	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |raw| {
		const line = std.mem.trim(u8, raw, " \t\r");

		if (!std.mem.startsWith(u8, line, "terminal")) continue;

		const at = std.mem.indexOfScalar(u8, line, '=') orelse continue;

		var value = std.mem.trim(u8, line[at + 1 ..], " \t");
		while (value.len > 0 and (value[0] == '"' or value[0] == '\'')) value = value[1..];

		const stop = std.mem.indexOfAny(u8, value, " \t\"'") orelse value.len;
		value = value[0..stop];

		if (value.len > 0) name = value;
	}

	return name;
}

test "history moves a repeat to the end, skips blanks and multi-line, and round-trips" {
	const allocator = std.testing.allocator;

	var list: std.ArrayListUnmanaged([]u8) = .empty;
	defer {
		for (list.items) |item| allocator.free(item);
		list.deinit(allocator);
	}

	pushHistory(allocator, &list, "a");
	pushHistory(allocator, &list, "b");
	pushHistory(allocator, &list, " a \n");
	pushHistory(allocator, &list, "   ");
	pushHistory(allocator, &list, "x\ny");

	const text = try formatHistory(allocator, list.items);
	defer allocator.free(text);
	try std.testing.expectEqualStrings("b\na\n", text);
}

test "place parses two integers and rejects junk" {
	try std.testing.expectEqual(Place{ .x = -4, .y = 9 }, parsePlace("-4 9\n").?);
	try std.testing.expect(parsePlace("4") == null);
	try std.testing.expect(parsePlace("a b") == null);
}

test "usage parses, prunes gone files, and keeps the newest ten sorted by id" {
	const allocator = std.testing.allocator;
	const io = std.testing.io;

	var usage = parseUsage(allocator, "app:a\t2\t5\nfile:/nope/yudae-gone\t1\t1\n\nbad\n");
	defer {
		var it = usage.keyIterator();
		while (it.next()) |key| allocator.free(key.*);
		usage.deinit(allocator);
	}

	try std.testing.expectEqual(@as(u32, 3), usage.count());
	try std.testing.expect(dropGoneFiles(io, allocator, &usage));
	try std.testing.expectEqual(@as(u32, 2), usage.count());
	try std.testing.expectEqual(@as(i64, 2), usage.get("app:a").?.count);
	try std.testing.expectEqual(@as(i64, 0), usage.get("bad").?.last);

	var list: [12]UsageEntry = undefined;
	var names: [12][8]u8 = undefined;
	for (&list, 0..) |*entry, index| {
		const id = std.fmt.bufPrint(&names[index], "app:{c}", .{@as(u8, 'a') + @as(u8, @intCast(index))}) catch unreachable;
		entry.* = .{ .id = id, .usage = .{ .count = 1, .last = @intCast(index) } };
	}

	const text = try formatUsage(io, allocator, &list);
	defer allocator.free(text);

	var lines = std.mem.splitScalar(u8, text, '\n');
	var count: usize = 0;
	while (lines.next()) |_| count += 1;
	try std.testing.expectEqual(@as(usize, usage_max), count);
	try std.testing.expect(std.mem.startsWith(u8, text, "app:c\t1\t2"));
}

test "saved entries parse with a name-only fallback and round-trip" {
	const allocator = std.testing.allocator;

	var saved = parseSaved(allocator, "ls\nbuild\tmake -j\r\n\t\n");
	defer {
		for (saved.items) |entry| {
			allocator.free(entry.name);
			allocator.free(entry.command);
		}
		saved.deinit(allocator);
	}

	try std.testing.expectEqual(@as(usize, 2), saved.items.len);
	try std.testing.expectEqualStrings("ls", saved.items[0].command);
	try std.testing.expectEqualStrings("make -j", saved.items[1].command);

	const text = try formatSaved(allocator, saved.items);
	defer allocator.free(text);
	try std.testing.expectEqualStrings("ls\tls\nbuild\tmake -j", text);
}

test "terminal name is read from the last terminal assignment" {
	try std.testing.expectEqualStrings("foot", parseTerminal("terminal = \"foot --x\"\n"));
	try std.testing.expectEqualStrings("kitty", parseTerminal("terminal = 'foot'\nterminal = kitty\n"));
	try std.testing.expectEqualStrings("", parseTerminal("other = 1\n"));
}
