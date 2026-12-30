const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const json = @import("../../lib/text/json.zig");
const localtime = @import("../../lib/text/localtime.zig");
const storemod = @import("../../services/store.zig");

const Allocator = std.mem.Allocator;
const Record = storemod.Record;

pub const Tab = enum { memory, history, jobs };
pub const max_rows = 60;
const max_text = 400;
const day_ms = 86_400_000;
const hour_ms = 3_600_000;

pub const Row = struct {
	id: u64 = 0,
	title: []const u8,
	text: []const u8 = "",
	note: []const u8 = "",
	pinned: bool = false,
	editable: bool = false,
};

pub fn rows(arena: Allocator, view: storemod.View, tab: Tab, query: []const u8) ![]Row {
	return switch (tab) {
		.memory => list(arena, view, query, &.{ .preference, .lesson, .skill, .experience }),
		.history => list(arena, view, query, &.{.message}),
		.jobs => &.{},
	};
}

fn list(arena: Allocator, view: storemod.View, query: []const u8, kinds: []const storemod.Kind) ![]Row {
	var filter: storemod.Filter = .{ .limit = max_rows, .kinds = .empty };
	for (kinds) |kind| filter.kinds.insert(kind);
	var out: std.ArrayList(Row) = .empty;
	if (std.mem.trim(u8, query, " ").len == 0) {
		for (try view.timeline(arena, filter)) |record| try out.append(arena, try rowOf(arena, record));
	} else for (try view.search(arena, query, filter)) |hit| try out.append(arena, try rowOf(arena, hit.record));
	sortmod.stable(Row, out.items, {}, struct {
		fn first(_: void, a: Row, b: Row) bool {
			return a.pinned and !b.pinned;
		}
	}.first);
	return out.items;
}

fn cut(arena: Allocator, text: []const u8) ![]const u8 {
	if (text.len <= max_text) return arena.dupe(u8, text);
	var end: usize = max_text;
	while (end > 0 and text[end] & 0xc0 == 0x80) end -= 1;
	return std.fmt.allocPrint(arena, "{s}…", .{text[0..end]});
}

fn rowOf(arena: Allocator, record: Record) !Row {
	const body: json.Value = if (json.parse(arena, record.body)) |parsed| parsed.value else |_| .null;
	const day = try localtime.strftime(arena, record.at_ms, localtime.offsetAt(record.at_ms), "%Y-%m-%d %H:%M");
	var row: Row = .{ .id = record.id, .title = try cut(arena, if (record.title.len > 0) record.title else record.text), .pinned = json.flag(body, "pinned") };
	const wins = json.integer(json.field(body, "wins"));
	const retired = std.mem.eql(u8, json.textAt(body, "state"), "retired");
	switch (record.kind) {
		.message => {
			row.title = try cut(arena, record.text);
			row.text = try cut(arena, json.textAt(body, "reply"));
			const end = json.textAt(body, "end");
			row.note = try std.fmt.allocPrint(arena, "{s}, {s}", .{ day, if (end.len == 0) "not finished" else try std.mem.replaceOwned(u8, arena, end, "_", " ") });
		},
		.experience => {
			var steps: std.ArrayList(u8) = .empty;
			for (json.listAt(body, "steps"), 0..) |step, at| {
				const args = json.field(step, "args") orelse .null;
				try steps.print(arena, "{s}{s}", .{ if (at > 0) ", then " else "", json.textAt(step, "tool") });
				if (args == .object) for (args.object.keys(), args.object.values()) |key, value| try say(arena, &steps, key, value);
			}
			row.text = try cut(arena, steps.items);
			row.note = try std.fmt.allocPrint(arena, "Learned from {d} request{s}, {s}, last {s}", .{ json.listAt(body, "from").len, if (json.listAt(body, "from").len == 1) "" else "s", if (retired) "stopped working" else if (wins >= 2) "runs by itself" else "asks first", day });
		},
		else => {
			row.text = try cut(arena, record.text);
			row.editable = true;
			const origin = if (json.flag(body, "explicit")) "you said so" else "noted by Lupa";
			row.note = try std.fmt.allocPrint(arena, "{s}, {s}{s}, {s}", .{ @tagName(record.kind), origin, if (retired) ", stopped working" else if (record.kind == .skill and wins < 2) ", not proven" else "", day });
		},
	}
	return row;
}

fn say(arena: Allocator, out: *std.ArrayList(u8), key: []const u8, value: json.Value) !void {
	switch (value) {
		.string => |text| try out.print(arena, " {s}{s}", .{ if (std.mem.eql(u8, key, "to")) "to " else "", text }),
		.array => |items| for (items.items) |item| try say(arena, out, "", item),
		.bool => |on| if (on) try out.print(arena, " {s}", .{key}),
		.null => {},
		else => try out.print(arena, " {s} {f}", .{ key, std.json.fmt(value, .{}) }),
	}
}

const Sum = struct {
	name: []const u8 = "",
	calls: i64 = 0,
	retries: i64 = 0,
	input: i64 = 0,
	cached: i64 = 0,
	output: i64 = 0,
	requests: i64 = 0,
	finished: i64 = 0,
	cost: f64 = 0,

	fn add(self: *Sum, body: json.Value) void {
		inline for (.{ "calls", "retries", "input", "cached", "output" }) |name| @field(self, name) += json.integer(json.field(body, name));
		self.requests += 1;
		self.finished += @intFromBool(std.mem.eql(u8, json.textAt(body, "end"), "completed"));
		self.cost += json.number(json.field(body, "cost"));
	}

	fn more(_: void, a: Sum, b: Sum) bool {
		return a.input + a.output > b.input + b.output;
	}
};

const Bar = struct { label: []const u8, tokens: i64 = 0 };
pub const Usage = struct { days: i64, total: Sum, bars: []Bar, models: []Sum };

pub fn usage(arena: Allocator, view: storemod.View, days: i64, now: i64) !Usage {
	const hourly = days <= 1;
	const step: i64 = if (hourly) hour_ms else day_ms;
	const today = @divFloor(now + localtime.offsetAt(now), day_ms);
	const first = if (hourly) today * 24 else today - days + 1;
	const bars = try arena.alloc(Bar, if (hourly) 24 else @intCast(days));
	for (bars, 0..) |*bar, at| bar.* = .{ .label = try localtime.strftime(arena, (first + @as(i64, @intCast(at))) * step, 0, if (hourly) "%H:00" else "%m-%d") };
	var total: Sum = .{};
	var models: std.StringArrayHashMapUnmanaged(Sum) = .empty;
	var records = try view.each(arena);
	while (try records.next()) |record| {
		if (record.kind != .usage) continue;
		const at = @divFloor(record.at_ms + localtime.offsetAt(record.at_ms), step) - first;
		if (at < 0 or at >= bars.len) continue;
		const body = (json.parse(arena, record.body) catch continue).value;
		const entry = try models.getOrPut(arena, record.title);
		if (!entry.found_existing) {
			entry.key_ptr.* = try arena.dupe(u8, record.title);
			entry.value_ptr.* = .{ .name = if (record.title.len > 0) entry.key_ptr.* else "unknown model" };
		}
		entry.value_ptr.add(body);
		total.add(body);
		bars[@intCast(at)].tokens += json.integer(json.field(body, "input")) + json.integer(json.field(body, "output"));
	}
	const all = models.values();
	sortmod.stable(Sum, all, {}, Sum.more);
	var used = all.len;
	while (used > 0 and all[used - 1].input + all[used - 1].output + all[used - 1].cached == 0) used -= 1;
	return .{ .days = days, .total = total, .bars = bars, .models = all[0..used] };
}

test "rows say what is known, where it came from and what it cost" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	var arena: std.heap.ArenaAllocator = .init(allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	const store = try storemod.Store.open(io, allocator, try std.fmt.allocPrint(a, "{s}/store", .{root}), try std.fmt.allocPrint(a, "{s}/cache", .{root}));
	defer store.close();
	const now = 1_790_000_000_000;
	var records = [_]Record{
		.{ .kind = .preference, .at_ms = now, .title = "dark themes", .text = "I like dark themes", .body = "{\"explicit\":true,\"pinned\":true}" },
		.{ .kind = .experience, .at_ms = now + 1, .title = "tidy", .text = "tidy", .body = "{\"steps\":[{\"tool\":\"files\",\"args\":{\"do\":\"move\",\"paths\":[\"a.pdf\"],\"to\":\"b\"}}],\"wins\":2,\"from\":[1,2]}" },
		.{ .kind = .message, .at_ms = now, .text = "tidy", .body = "{\"end\":\"timed_out\",\"reply\":\"hm\"}" },
		.{ .kind = .usage, .at_ms = now, .title = "openai/x", .body = "{\"calls\":2,\"input\":90,\"output\":10,\"cost\":0.5,\"end\":\"completed\"}" },
		.{ .kind = .usage, .at_ms = now, .title = "openai/x", .body = "{\"calls\":1,\"input\":100,\"output\":0,\"cost\":0.25,\"end\":\"failed\"}" },
		.{ .kind = .usage, .at_ms = now, .title = "refused", .body = "{\"calls\":0,\"end\":\"failed\"}" },
		.{ .kind = .usage, .at_ms = now - 3 * day_ms, .title = "local", .body = "{\"calls\":1,\"input\":1000,\"output\":5}" },
		.{ .kind = .usage, .at_ms = now - 40 * day_ms, .title = "old", .body = "{\"input\":7}" },
	};
	try store.commit(&records);
	const view = store.view();
	defer view.release();
	const known = try rows(a, view, .memory, "");
	try std.testing.expectEqual(@as(usize, 2), known.len);
	try std.testing.expect(known[0].pinned and known[0].editable and std.mem.startsWith(u8, known[0].note, "preference, you said so"));
	try std.testing.expectEqualStrings("files move a.pdf to b", known[1].text);
	try std.testing.expect(std.mem.startsWith(u8, known[1].note, "Learned from 2 requests, runs by itself"));
	try std.testing.expectEqual(@as(usize, 1), (try rows(a, view, .memory, "themes")).len);
	try std.testing.expect(std.mem.endsWith(u8, (try rows(a, view, .history, ""))[0].note, "timed out"));
	const today = try usage(a, view, 1, now);
	try std.testing.expectEqual(@as(usize, 24), today.bars.len);
	try std.testing.expectEqual(@as(usize, 1), today.models.len);
	try std.testing.expectEqualStrings("openai/x", today.models[0].name);
	try std.testing.expectEqual(Sum{ .calls = 3, .input = 190, .output = 10, .requests = 3, .finished = 1, .cost = 0.75 }, today.total);
	const month = try usage(a, view, 30, now);
	try std.testing.expectEqual(@as(usize, 30), month.bars.len);
	try std.testing.expectEqual(@as(i64, 200), month.bars[29].tokens);
	for (month.bars) |bar| try std.testing.expect(bar.label.len == 5 and bar.label[2] == '-');
	try std.testing.expectEqual(@as(i64, 1005), month.bars[26].tokens);
	try std.testing.expectEqualStrings("local", month.models[0].name);
	try std.testing.expectEqual(@as(i64, 4), month.total.requests);
}
