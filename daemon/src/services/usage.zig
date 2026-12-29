const std = @import("std");
const sortmod = @import("../lib/sort.zig");

const Allocator = std.mem.Allocator;

pub const Usage = struct {
	count: i64 = 0,
	last: i64 = 0,
};

pub const Entry = struct { id: []const u8, usage: Usage };

pub const Map = std.StringHashMapUnmanaged(Usage);

pub fn bump(map: *Map, allocator: Allocator, id: []const u8, now: i64) void {
	if (map.getEntry(id)) |found| {
		found.value_ptr.count += 1;
		found.value_ptr.last = now;
		return;
	}

	const key = allocator.dupe(u8, id) catch return;
	map.put(allocator, key, .{ .count = 1, .last = now }) catch allocator.free(key);
}

pub fn deinit(map: *Map, allocator: Allocator) void {
	var it = map.keyIterator();
	while (it.next()) |key| allocator.free(key.*);
	map.deinit(allocator);
}

pub fn parse(allocator: Allocator, body: []const u8) Map {
	var next: Map = .empty;

	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |line| {
		var fields = std.mem.splitScalar(u8, line, '\t');
		const id = fields.next() orelse continue;
		if (id.len == 0) continue;

		const count = std.fmt.parseInt(i64, fields.next() orelse "0", 10) catch 0;
		const last = std.fmt.parseInt(i64, fields.next() orelse "0", 10) catch 0;

		next.put(allocator, allocator.dupe(u8, id) catch continue, .{ .count = count, .last = last }) catch continue;
	}

	return next;
}

pub fn keep(list: []Entry, max: usize) []Entry {
	var items = list;

	if (items.len > max) {
		sortmod.stable(Entry, items, {}, struct {
			fn newer(_: void, a: Entry, b: Entry) bool {
				if (a.usage.last != b.usage.last) return a.usage.last > b.usage.last;
				return a.usage.count > b.usage.count;
			}
		}.newer);

		items = items[0..max];
	}

	sortmod.stable(Entry, items, {}, struct {
		fn older(_: void, a: Entry, b: Entry) bool {
			return std.mem.lessThan(u8, a.id, b.id);
		}
	}.older);

	return items;
}

pub fn format(allocator: Allocator, items: []const Entry) ![]u8 {
	var out: std.ArrayList(u8) = .empty;
	errdefer out.deinit(allocator);

	for (items) |entry| {
		if (out.items.len > 0) try out.append(allocator, '\n');
		const line = try std.fmt.allocPrint(allocator, "{s}\t{d}\t{d}", .{ entry.id, entry.usage.count, entry.usage.last });
		defer allocator.free(line);
		try out.appendSlice(allocator, line);
	}

	return out.toOwnedSlice(allocator);
}

test "usage counts opens, keeps the newest, and round-trips sorted by id" {
	const allocator = std.testing.allocator;

	var map: Map = .empty;
	defer deinit(&map, allocator);
	bump(&map, allocator, "app:a", 5);
	bump(&map, allocator, "app:a", 9);
	try std.testing.expectEqual(@as(i64, 2), map.get("app:a").?.count);
	try std.testing.expectEqual(@as(i64, 9), map.get("app:a").?.last);

	var list: [4]Entry = .{
		.{ .id = "d", .usage = .{ .count = 1, .last = 4 } },
		.{ .id = "b", .usage = .{ .count = 1, .last = 2 } },
		.{ .id = "c", .usage = .{ .count = 1, .last = 3 } },
		.{ .id = "a", .usage = .{ .count = 1, .last = 1 } },
	};
	const kept = keep(&list, 2);
	try std.testing.expectEqual(@as(usize, 2), kept.len);

	const text = try format(allocator, kept);
	defer allocator.free(text);
	try std.testing.expectEqualStrings("c\t1\t3\nd\t1\t4", text);

	var back = parse(allocator, "x\t2\t7\n\nbad\n");
	defer deinit(&back, allocator);
	try std.testing.expectEqual(@as(i64, 2), back.get("x").?.count);
	try std.testing.expectEqual(@as(i64, 0), back.get("bad").?.last);
}
