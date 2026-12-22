const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const fmt = @import("../../lib/text/fmt.zig");
const localtime = @import("../../lib/text/localtime.zig");
const paths = @import("../../lib/sys/paths.zig");
const proc = @import("../../lib/sys/proc.zig");
const storemod = @import("../../services/store.zig");

const Settings = @import("../../services/settings.zig").Settings;

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Record = storemod.Record;
const Kind = storemod.Kind;

pub const Hook = struct { ctx: *anyopaque, run: *const fn (ctx: *anyopaque) void };

const import_marker = "import:agent-memory";
const max_note = 256 * 1024;
const import_batch = 128;

pub const Memory = struct {
	allocator: Allocator,
	io: Io,
	store: ?*storemod.Store = null,
	failure: []const u8 = "",
	changed: ?Hook = null,

	const filters = [_]catalog.Arg{ catalog.opt(catalog.a("kinds")), catalog.opt(catalog.s("app")), catalog.opt(catalog.ir("session", 0, null)), catalog.opt(catalog.i("before")), catalog.opt(catalog.e("when", &.{ "today", "yesterday", "week" })), catalog.opt(catalog.ir("limit", 1, storemod.max_results)) };

	pub const calls = [_]catalog.Call(Memory){
		.{ .spec = .{ .name = "add", .summary = "Store records, or replace the ones with the same id or source", .args = &.{catalog.a("records")}, .safety = .safe, .hidden = true }, .run = callAdd },
		.{ .spec = .{ .name = "get", .summary = "Read one record", .args = &.{catalog.i("id")}, .safety = .safe, .hidden = true, .reads = true }, .run = callGet },
		.{ .spec = .{ .name = "search", .summary = "Search records by words", .args = &(.{catalog.s("query")} ++ filters), .safety = .safe, .hidden = true, .reads = true }, .run = callSearch },
		.{ .spec = .{ .name = "list", .summary = "List records, newest first", .args = &filters, .safety = .safe, .hidden = true, .reads = true }, .run = callList },
		.{ .spec = .{ .name = "pin", .summary = "Keep a record whatever happens, or stop doing so", .args = &.{ catalog.i("id"), catalog.b("pinned") }, .safety = .safe, .hidden = true }, .run = callPin },
		.{ .spec = .{ .name = "correct", .summary = "Change what a skill, lesson or preference says", .args = &.{ catalog.i("id"), catalog.s("text") }, .safety = .safe, .hidden = true }, .run = callCorrect },
		.{ .spec = .{ .name = "forget", .summary = "Erase records for good", .args = &.{catalog.a("ids")}, .safety = .confirm, .hidden = true }, .run = callForget },
		.{ .spec = .{ .name = "export", .summary = "Write every record to a new private folder", .args = &.{ catalog.s("path"), catalog.e("format", &.{ "json", "markdown" }) }, .safety = .safe, .hidden = true }, .run = callExport },
		.{ .spec = .{ .name = "import", .summary = "Copy the agent's Markdown notes in once", .args = &.{catalog.s("path")}, .safety = .safe, .hidden = true }, .run = callImport },
		.{ .spec = .{ .name = "stats", .summary = "Report the store's size", .args = &.{}, .safety = .safe, .hidden = true, .reads = true }, .run = callStats },
	};

	pub fn create(allocator: Allocator, io: Io) !*Memory {
		const self = try allocator.create(Memory);
		self.* = .{ .allocator = allocator, .io = io };
		return self;
	}

	pub fn start(self: *Memory) !void {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const store = storemod.Store.open(self.io, self.allocator, paths.dataFile(self.io, arena.allocator(), "store"), paths.cacheFile(self.io, arena.allocator(), "store")) catch |err| {
			self.failure = @errorName(err);
			std.debug.print("memory: {s}\n", .{self.failure});
			return;
		};
		self.store = store;
		const thread = try std.Thread.spawn(.{}, storemod.Store.work, .{store});
		thread.detach();
		const keeper = try std.Thread.spawn(.{}, keepLoop, .{self});
		keeper.detach();
	}

	pub fn provider(self: *Memory) hubmod.Provider {
		return hubmod.Provider.of(Memory, "memory", self);
	}

	pub fn render(self: *Memory, writer: *Io.Writer) !void {
		try writer.print("{{\"ready\":{},\"failure\":\"{s}\"}}", .{ self.store != null, self.failure });
	}

	fn opened(self: *Memory) !*storemod.Store {
		return self.store orelse error.MemoryUnavailable;
	}

	fn callAdd(self: *Memory, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const store = try self.opened();
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const items = json.listAt(args, "records");
		if (items.len == 0) return error.NoRecords;
		const records = try arena.allocator().alloc(Record, items.len);
		const now = fmt.nowMs(self.io);
		const offset = localtime.offsetMs(self.io, arena.allocator()) orelse 0;
		for (items, records) |item, *record| {
			const at = json.integer(json.field(item, "at"));
			const body = json.field(item, "body") orelse .null;
			record.* = .{
				.id = try unsigned(item, "id"),
				.kind = std.meta.stringToEnum(Kind, json.textAt(item, "kind")) orelse return error.BadKind,
				.at_ms = if (at != 0) at else now,
				.zone_min = @intCast(std.math.clamp(@divTrunc(offset, 60_000), -1440, 1440)),
				.session = try unsigned(item, "session"),
				.app = json.textAt(item, "app"),
				.source = json.textAt(item, "source"),
				.title = json.textAt(item, "title"),
				.text = json.textAt(item, "text"),
				.body = if (body == .null) "" else try std.fmt.allocPrint(arena.allocator(), "{f}", .{std.json.fmt(body, .{})}),
			};
		}
		try store.commit(records);
		var out: Io.Writer.Allocating = .init(allocator);
		errdefer out.deinit();
		try out.writer.writeAll("{\"ids\":[");
		for (records, 0..) |record, index| try out.writer.print("{s}{d}", .{ if (index > 0) "," else "", record.id });
		try out.writer.writeAll("]}");
		return out.toOwnedSlice();
	}

	fn callGet(self: *Memory, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const view = (try self.opened()).view();
		defer view.release();
		var out: Io.Writer.Allocating = .init(allocator);
		errdefer out.deinit();
		try writeRecord(&out.writer, (try view.get(try unsigned(args, "id"))) orelse return error.NoRecord, null);
		return out.toOwnedSlice();
	}

	fn callSearch(self: *Memory, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const view = (try self.opened()).view();
		defer view.release();
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		var out: Io.Writer.Allocating = .init(allocator);
		errdefer out.deinit();
		try out.writer.writeAll("{\"records\":[");
		for (try view.search(arena.allocator(), json.textAt(args, "query"), try filterOf(args, fmt.nowMs(self.io))), 0..) |hit, index| {
			if (index > 0) try out.writer.writeByte(',');
			try writeRecord(&out.writer, hit.record, hit.score);
		}
		try out.writer.writeAll("]}");
		return out.toOwnedSlice();
	}

	fn callList(self: *Memory, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const view = (try self.opened()).view();
		defer view.release();
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		var out: Io.Writer.Allocating = .init(allocator);
		errdefer out.deinit();
		try out.writer.writeAll("{\"records\":[");
		for (try view.timeline(arena.allocator(), try filterOf(args, fmt.nowMs(self.io))), 0..) |record, index| {
			if (index > 0) try out.writer.writeByte(',');
			try writeRecord(&out.writer, record, null);
		}
		try out.writer.writeAll("]}");
		return out.toOwnedSlice();
	}

	fn callForget(self: *Memory, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const store = try self.opened();
		const items = json.listAt(args, "ids");
		if (items.len == 0) return error.NoRecords;
		const ids = try allocator.alloc(u64, items.len);
		defer allocator.free(ids);
		for (items, ids) |item, *id| id.* = std.math.cast(u64, json.integer(item)) orelse return error.NoRecord;
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const all = try self.derived(arena.allocator(), ids);
		try store.forget(all);
		try store.compact();
		if (self.changed) |hook| hook.run(hook.ctx);
		return std.fmt.allocPrint(allocator, "{{\"forgotten\":{d}}}", .{all.len});
	}

	fn derived(self: *Memory, arena: Allocator, ids: []const u64) ![]const u64 {
		const view = (try self.opened()).view();
		defer view.release();
		var all: std.ArrayList(u64) = .empty;
		try all.appendSlice(arena, ids);
		var tasks: std.ArrayList([]const u8) = .empty;
		for (ids) |id| {
			const record = (try view.get(id)) orelse continue;
			if (record.kind == .message and std.mem.startsWith(u8, record.source, "turn:")) try tasks.append(arena, try arena.dupe(u8, record.source[5..]));
		}
		if (tasks.items.len == 0) return all.items;
		var records = try view.each(arena);
		while (try records.next()) |record| {
			if (std.mem.indexOfScalar(u64, ids, record.id) != null) continue;
			const gone = switch (record.kind) {
				.action, .usage => for (tasks.items) |task| {
					const at = (std.mem.indexOfScalar(u8, record.source, ':') orelse break false) + 1;
					const rest = record.source[at..];
					if (std.mem.startsWith(u8, rest, task) and (rest.len == task.len or rest[task.len] == '/')) break true;
				} else false,
				.experience => blk: {
					const parsed = json.parse(arena, record.body) catch break :blk false;
					const from = json.listAt(parsed.value, "from");
					for (from) |item| if (std.mem.indexOfScalar(u64, ids, std.math.cast(u64, json.integer(item)) orelse 0) == null) break :blk false;
					break :blk from.len > 0;
				},
				else => false,
			};
			if (gone) try all.append(arena, record.id);
		}
		return all.items;
	}

	fn change(self: *Memory, args: json.Value, comptime edit: fn (Allocator, *Record, *std.json.ObjectMap, json.Value) anyerror!void) ![]u8 {
		const store = try self.opened();
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const temp = arena.allocator();
		var one = [_]Record{blk: {
			const view = store.view();
			defer view.release();
			break :blk try storemod.own((try view.get(try unsigned(args, "id"))) orelse return error.NoRecord, temp);
		}};
		var body: std.json.ObjectMap = if (one[0].body.len == 0) .empty else switch ((try json.parse(temp, one[0].body)).value) {
			.object => |map| map,
			else => .empty,
		};
		try edit(temp, &one[0], &body, args);
		one[0].body = try std.fmt.allocPrint(temp, "{f}", .{std.json.fmt(json.Value{ .object = body }, .{})});
		try store.commit(&one);
		if (self.changed) |hook| hook.run(hook.ctx);
		return self.allocator.dupe(u8, "{}");
	}

	fn callPin(self: *Memory, args: json.Value, _: Allocator) anyerror![]u8 {
		return self.change(args, struct {
			fn edit(arena: Allocator, _: *Record, body: *std.json.ObjectMap, given: json.Value) anyerror!void {
				try body.put(arena, "pinned", .{ .bool = json.flag(given, "pinned") });
			}
		}.edit);
	}

	fn callCorrect(self: *Memory, args: json.Value, _: Allocator) anyerror![]u8 {
		return self.change(args, struct {
			fn edit(arena: Allocator, record: *Record, body: *std.json.ObjectMap, given: json.Value) anyerror!void {
				switch (record.kind) {
					.preference, .lesson, .skill => {},
					else => return error.NotEditable,
				}
				const text = std.mem.trim(u8, json.textAt(given, "text"), " \t\r\n");
				if (text.len == 0) return error.NoText;
				if (std.mem.eql(u8, text, record.text)) return;
				var before: std.json.Array = .init(arena);
				for (json.listAt(.{ .object = body.* }, "before")) |old| try before.append(old);
				try before.append(.{ .string = record.text });
				try body.put(arena, "before", .{ .array = before });
				try body.put(arena, "version", .{ .integer = json.integer(body.get("version")) + 1 });
				try body.put(arena, "explicit", .{ .bool = true });
				for ([_][]const u8{ "wins", "losses", "row" }) |key| try body.put(arena, key, .{ .integer = 0 });
				_ = body.orderedRemove("state");
				record.text = try arena.dupe(u8, text);
				if (record.kind == .preference) record.title = record.text[0..std.mem.indexOfScalar(u8, record.text, '\n') orelse record.text.len];
			}
		}.edit);
	}

	fn prune(self: *Memory, keep_days: i64, now: i64) !usize {
		if (keep_days <= 0) return 0;
		const store = try self.opened();
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		var ids: std.ArrayList(u64) = .empty;
		{
			const view = store.view();
			defer view.release();
			var records = try view.each(arena.allocator());
			while (try records.next()) |record| {
				switch (record.kind) {
					.message, .action, .observation, .usage, .feedback, .session => {},
					else => continue,
				}
				if (record.at_ms >= now - keep_days * day_ms) continue;
				const parsed = json.parse(arena.allocator(), record.body) catch null;
				if (parsed) |body| if (json.flag(body.value, "pinned")) continue;
				try ids.append(arena.allocator(), record.id);
			}
		}
		if (ids.items.len == 0) return 0;
		try store.forget(ids.items);
		try store.compact();
		return ids.items.len;
	}

	fn keepLoop(self: *Memory) void {
		self.io.sleep(.fromMilliseconds(60_000), .awake) catch return;
		while (true) {
			var arena: std.heap.ArenaAllocator = .init(self.allocator);
			const days: i64 = if (Settings.load(self.io, arena.allocator())) |cfg| cfg.int("memoryKeepDays", 0) else 0;
			arena.deinit();
			_ = self.prune(days, fmt.nowMs(self.io)) catch |err| std.debug.print("memory: {s}\n", .{@errorName(err)});
			self.io.sleep(.fromMilliseconds(day_ms), .awake) catch return;
		}
	}

	fn callStats(self: *Memory, _: json.Value, allocator: Allocator) anyerror![]u8 {
		var out: Io.Writer.Allocating = .init(allocator);
		errdefer out.deinit();
		try (try self.opened()).stats(&out.writer);
		return out.toOwnedSlice();
	}

	fn callExport(self: *Memory, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const view = (try self.opened()).view();
		defer view.release();
		const path = json.textAt(args, "path");
		if (!std.fs.path.isAbsolute(path)) return error.BadPath;
		const markdown = std.mem.eql(u8, json.textAt(args, "format"), "markdown");
		try Io.Dir.cwd().createDir(self.io, path, @enumFromInt(0o700));
		var dir = try Io.Dir.cwd().openDir(self.io, path, .{});
		defer dir.close(self.io);
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		var records = try view.each(arena.allocator());
		var count: usize = 0;
		var out: Io.Writer.Allocating = .init(allocator);
		defer out.deinit();
		var lines: ?Io.File = if (markdown) null else try dir.createFile(self.io, "records.jsonl", .{ .exclusive = true, .permissions = @enumFromInt(0o600) });
		defer if (lines) |*file| file.close(self.io);
		while (try records.next()) |record| {
			if (record.kind == .marker) continue;
			out.clearRetainingCapacity();
			if (lines) |file| {
				try writeRecord(&out.writer, record, null);
				try out.writer.writeByte('\n');
				try file.writeStreamingAll(self.io, out.written());
			} else {
				try writeNote(allocator, &out.writer, record);
				var name: [32]u8 = undefined;
				var file = try dir.createFile(self.io, try std.fmt.bufPrint(&name, "{d}.md", .{record.id}), .{ .exclusive = true, .permissions = @enumFromInt(0o600) });
				defer file.close(self.io);
				try file.writeStreamingAll(self.io, out.written());
			}
			count += 1;
		}
		return std.fmt.allocPrint(allocator, "{{\"exported\":{d}}}", .{count});
	}

	fn callImport(self: *Memory, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const store = try self.opened();
		const path = json.textAt(args, "path");
		if (!std.fs.path.isAbsolute(path)) return error.BadPath;
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const temp = arena.allocator();
		{
			const view = store.view();
			defer view.release();
			if (try view.bySource(import_marker) != null) return error.AlreadyImported;
		}

		var dir = try Io.Dir.cwd().openDir(self.io, path, .{ .iterate = true });
		defer dir.close(self.io);
		var records: std.ArrayList(Record) = .empty;
		var originals: std.ArrayList([]const u8) = .empty;
		var skipped: std.ArrayList([]const u8) = .empty;
		var names = dir.iterate();
		while (try names.next(self.io)) |entry| {
			if (!std.mem.endsWith(u8, entry.name, ".md")) continue;
			const name = try temp.dupe(u8, entry.name);
			const text = dir.readFileAlloc(self.io, name, temp, .limited(max_note)) catch {
				try skipped.append(temp, name);
				continue;
			};
			const record = parseNote(temp, name[0 .. name.len - 3], text) catch {
				try skipped.append(temp, name);
				continue;
			};
			try records.append(temp, record);
			try originals.append(temp, text);
		}
		var at: usize = 0;
		while (at < records.items.len) : (at += import_batch) try store.commit(records.items[at..@min(at + import_batch, records.items.len)]);

		const view = store.view();
		defer view.release();
		for (records.items, originals.items) |record, original| {
			const kept = (try view.bySource(record.source)) orelse return error.ImportNotVerified;
			var again: Io.Writer.Allocating = .init(temp);
			try writeNote(temp, &again.writer, kept);
			if (!std.mem.eql(u8, std.mem.trimEnd(u8, original, "\n"), std.mem.trimEnd(u8, again.written(), "\n"))) {
				try skipped.append(temp, try std.fmt.allocPrint(temp, "{s} (reformatted)", .{record.source}));
			}
		}
		var marker = [_]Record{.{ .kind = .marker, .source = import_marker, .at_ms = fmt.nowMs(self.io) }};
		if (skipped.items.len == 0) try store.commit(&marker);
		return std.fmt.allocPrint(allocator, "{{\"imported\":{d},\"complete\":{},\"skipped\":{f}}}", .{ records.items.len, skipped.items.len == 0, std.json.fmt(skipped.items, .{}) });
	}
};

fn unsigned(value: json.Value, key: []const u8) !u64 {
	return std.math.cast(u64, json.integer(json.field(value, key))) orelse error.BadNumber;
}

const day_ms = 86_400_000;
const When = enum { today, yesterday, week };

fn dayStart(ms: i64, comptime offsetAt: fn (i64) i64) i64 {
	const offset = offsetAt(ms);
	const start = @divFloor(ms + offset, day_ms) * day_ms - offset;
	return start + offset - offsetAt(start);
}

fn between(filter: *storemod.Filter, when: When, now: i64, comptime offsetAt: fn (i64) i64) void {
	const today = dayStart(now, offsetAt);
	switch (when) {
		.today => filter.after_ms = today,
		.yesterday => {
			filter.after_ms = dayStart(today - 1, offsetAt);
			filter.before_ms = today;
		},
		.week => filter.after_ms = dayStart(now - 7 * day_ms, offsetAt),
	}
}

test "a day begins at local midnight, also when the clocks change" {
	const Zone = struct {
		const change = 1_774_746_000_000;
		fn madrid(ms: i64) i64 {
			return if (ms < change) 3_600_000 else 7_200_000;
		}
	};
	const midnight = 1_774_738_800_000;
	try std.testing.expectEqual(midnight, dayStart(midnight, Zone.madrid));
	try std.testing.expectEqual(midnight, dayStart(Zone.change + 5 * 3_600_000, Zone.madrid));
	var filter: storemod.Filter = .{};
	between(&filter, .yesterday, midnight + 23 * 3_600_000 + 60_000, Zone.madrid);
	try std.testing.expectEqual(midnight, filter.after_ms);
	try std.testing.expectEqual(midnight + 23 * 3_600_000, filter.before_ms);
}

fn filterOf(args: json.Value, now: i64) !storemod.Filter {
	var filter: storemod.Filter = .{ .app = json.textAt(args, "app"), .session = try unsigned(args, "session") };
	const kinds = json.listAt(args, "kinds");
	filter.kinds = if (kinds.len > 0) .empty else storemod.Filter.shown;
	for (kinds) |item| filter.kinds.insert(std.meta.stringToEnum(Kind, json.text(item)) orelse return error.BadKind);
	const when = json.textAt(args, "when");
	if (when.len > 0) between(&filter, std.meta.stringToEnum(When, when) orelse return error.BadWhen, now, localtime.offsetAt);
	const before = json.integer(json.field(args, "before"));
	if (before != 0) filter.before_ms = before;
	const limit = json.integer(json.field(args, "limit"));
	if (limit > 0) filter.limit = @intCast(@min(limit, storemod.max_results));
	return filter;
}

fn writeRecord(writer: *Io.Writer, record: Record, score: ?f32) !void {
	try writer.print("{{\"id\":{d},\"kind\":\"{s}\",\"at\":{d},\"zone\":{d},\"session\":{d}", .{ record.id, @tagName(record.kind), record.at_ms, record.zone_min, record.session });
	inline for (.{ "app", "source", "title", "text" }) |name| {
		try writer.writeAll(",\"" ++ name ++ "\":");
		try json.encodeText(writer, @field(record, name));
	}
	if (score) |value| try writer.print(",\"score\":{d:.3}", .{value});
	try writer.print(",\"body\":{s}}}", .{if (record.body.len > 0) record.body else "null"});
}

const Note = struct { tags: []const u8 = "", uses: u32 = 0, wins: u32 = 0 };

fn parseNote(arena: Allocator, name: []const u8, text: []const u8) !Record {
	if (!std.mem.startsWith(u8, text, "---\n") or !std.unicode.utf8ValidateSlice(text)) return error.BadNote;
	const end = std.mem.indexOfPos(u8, text, 3, "\n---\n") orelse return error.BadNote;
	var record: Record = .{ .kind = .lesson, .source = try std.fmt.allocPrint(arena, "agent-memory:{s}", .{name}), .text = std.mem.trim(u8, text[end + 5 ..], " \t\r\n") };
	var note: Note = .{};
	var lines = std.mem.splitScalar(u8, text[4..@max(4, end)], '\n');
	while (lines.next()) |line| {
		const colon = std.mem.indexOfScalar(u8, line, ':') orelse continue;
		const key = line[0..colon];
		const value = std.mem.trim(u8, line[colon + 1 ..], " \t\r");
		if (std.mem.eql(u8, key, "title")) record.title = value;
		if (std.mem.eql(u8, key, "app")) record.app = value;
		if (std.mem.eql(u8, key, "kind")) record.kind = std.meta.stringToEnum(Kind, value) orelse return error.BadNote;
		if (std.mem.eql(u8, key, "tags")) note.tags = value;
		if (std.mem.eql(u8, key, "uses")) note.uses = try std.fmt.parseInt(u32, value, 10);
		if (std.mem.eql(u8, key, "wins")) note.wins = try std.fmt.parseInt(u32, value, 10);
		if (std.mem.eql(u8, key, "updated")) record.at_ms = try std.math.mul(i64, try std.fmt.parseInt(i64, value, 10), 1000);
	}
	record.body = try std.fmt.allocPrint(arena, "{f}", .{std.json.fmt(note, .{})});
	return record;
}

fn writeNote(allocator: Allocator, writer: *Io.Writer, record: Record) !void {
	var note: Note = .{};
	var parsed: ?std.json.Parsed(Note) = std.json.parseFromSlice(Note, allocator, record.body, .{ .ignore_unknown_fields = true }) catch null;
	defer if (parsed) |*value| value.deinit();
	if (parsed) |value| note = value.value;
	try writer.print("---\ntitle: {s}\nkind: {s}\napp: {s}\ntags: {s}\nuses: {d}\nwins: {d}\nupdated: {d}\n---\n{s}\n", .{ record.title, @tagName(record.kind), record.app, note.tags, note.uses, note.wins, @divTrunc(record.at_ms, 1000), record.text });
}

test "agent notes come in once, read back the same, and the originals stay" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;
	var tmp = std.testing.tmpDir(.{ .iterate = true });
	defer tmp.cleanup();
	var arena: std.heap.ArenaAllocator = .init(allocator);
	defer arena.deinit();
	const temp = arena.allocator();
	const root = try tmp.dir.realPathFileAlloc(io, ".", temp);
	const note = "---\ntitle: kitty paste\nkind: lesson\napp: kitty\ntags: \nuses: 3\nwins: 2\nupdated: 1700000000\n---\nuse ctrl+shift+v\n";
	try tmp.dir.createDirPath(io, "notes");
	try tmp.dir.writeFile(io, .{ .sub_path = "notes/lesson-kitty-paste.md", .data = note });
	try tmp.dir.writeFile(io, .{ .sub_path = "notes/broken.md", .data = "no header" });

	const store = try storemod.Store.open(io, allocator, try std.fmt.allocPrint(temp, "{s}/store", .{root}), try std.fmt.allocPrint(temp, "{s}/cache", .{root}));
	defer store.close();
	var memory: Memory = .{ .allocator = allocator, .io = io, .store = store };
	const where = try json.parse(temp, try std.fmt.allocPrint(temp, "{{\"path\":\"{s}/notes\"}}", .{root}));
	try std.testing.expectEqualStrings("{\"imported\":1,\"complete\":false,\"skipped\":[\"broken.md\"]}", try memory.callImport(where.value, temp));
	try tmp.dir.deleteFile(io, "notes/broken.md");
	try std.testing.expectEqualStrings("{\"imported\":1,\"complete\":true,\"skipped\":[]}", try memory.callImport(where.value, temp));
	try std.testing.expectError(error.AlreadyImported, memory.callImport(where.value, temp));
	try std.testing.expectEqualStrings(note, try tmp.dir.readFileAlloc(io, "notes/lesson-kitty-paste.md", temp, .unlimited));

	const query = try json.parse(temp, "{\"query\":\"paste\"}");
	const reply = try json.parse(temp, try memory.callSearch(query.value, temp));
	const hits = json.listAt(reply.value, "records");
	try std.testing.expectEqual(@as(usize, 1), hits.len);
	try std.testing.expectEqual(@as(i64, 2), json.integer(json.deep(hits[0], &.{ "body", "wins" })));

	const out = try json.parse(temp, try std.fmt.allocPrint(temp, "{{\"path\":\"{s}/out\",\"format\":\"markdown\"}}", .{root}));
	try std.testing.expectEqualStrings("{\"exported\":1}", try memory.callExport(out.value, temp));
	try std.testing.expectEqualStrings(note, try tmp.dir.readFileAlloc(io, "out/1.md", temp, .unlimited));
	try std.testing.expectError(error.PathAlreadyExists, memory.callExport(out.value, temp));
	const plain = try json.parse(temp, try std.fmt.allocPrint(temp, "{{\"path\":\"{s}/json\",\"format\":\"json\"}}", .{root}));
	_ = try memory.callExport(plain.value, temp);
	const line = try json.parse(temp, try tmp.dir.readFileAlloc(io, "json/records.jsonl", temp, .unlimited));
	try std.testing.expectEqualStrings("use ctrl+shift+v", json.textAt(line.value, "text"));

	const ids = try json.parse(temp, "{\"ids\":[1]}");
	_ = try memory.callForget(ids.value, temp);
	try std.testing.expectError(error.NoRecord, memory.callGet((try json.parse(temp, "{\"id\":1}")).value, temp));
	var shown: Io.Writer.Allocating = .init(temp);
	try memory.render(&shown.writer);
	try std.testing.expectEqualStrings("{\"ready\":true,\"failure\":\"\"}", shown.written());
}

test "forgetting a turn takes what came from it, pins survive age and a correction keeps the old text" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	var arena: std.heap.ArenaAllocator = .init(allocator);
	defer arena.deinit();
	const temp = arena.allocator();
	const root = try tmp.dir.realPathFileAlloc(io, ".", temp);
	const store = try storemod.Store.open(io, allocator, try std.fmt.allocPrint(temp, "{s}/store", .{root}), try std.fmt.allocPrint(temp, "{s}/cache", .{root}));
	defer store.close();
	var memory: Memory = .{ .allocator = allocator, .io = io, .store = store };
	var first = [_]Record{
		.{ .kind = .message, .source = "turn:s1/1", .text = "one", .at_ms = 1000 },
		.{ .kind = .message, .source = "turn:s1/11", .text = "eleven", .at_ms = 1000 },
		.{ .kind = .action, .source = "act:s1/1/0", .at_ms = 1000 },
		.{ .kind = .action, .source = "act:s1/11/0", .at_ms = 1000 },
		.{ .kind = .usage, .source = "usage:s1/1", .at_ms = 1000 },
		.{ .kind = .preference, .source = "p", .text = "old", .at_ms = 1000, .body = "{\"wins\":2,\"state\":\"retired\"}" },
	};
	try store.commit(&first);
	var learned = [_]Record{
		.{ .kind = .experience, .source = "only", .at_ms = 1000, .body = try std.fmt.allocPrint(temp, "{{\"from\":[{d}]}}", .{first[0].id}) },
		.{ .kind = .experience, .source = "both", .at_ms = 1000, .body = try std.fmt.allocPrint(temp, "{{\"from\":[{d},{d}]}}", .{ first[0].id, first[1].id }) },
	};
	try store.commit(&learned);
	const gone = (try json.parse(temp, try std.fmt.allocPrint(temp, "{{\"ids\":[{d}]}}", .{first[0].id}))).value;
	try std.testing.expectEqualStrings("{\"forgotten\":4}", try memory.callForget(gone, temp));

	allocator.free(try memory.callPin((try json.parse(temp, try std.fmt.allocPrint(temp, "{{\"id\":{d},\"pinned\":true}}", .{first[1].id}))).value, temp));
	allocator.free(try memory.callCorrect((try json.parse(temp, try std.fmt.allocPrint(temp, "{{\"id\":{d},\"text\":\" new \"}}", .{first[5].id}))).value, temp));
	try std.testing.expectError(error.NotEditable, memory.callCorrect((try json.parse(temp, try std.fmt.allocPrint(temp, "{{\"id\":{d},\"text\":\"x\"}}", .{first[1].id}))).value, temp));
	try std.testing.expectEqual(@as(usize, 0), try memory.prune(0, 40 * day_ms));
	try std.testing.expectEqual(@as(usize, 1), try memory.prune(30, 40 * day_ms));

	const view = store.view();
	defer view.release();
	try std.testing.expect((try view.get(first[1].id)) != null);
	try std.testing.expect((try view.get(first[3].id)) == null);
	try std.testing.expect((try view.get(learned[1].id)) != null);
	const corrected = (try view.get(first[5].id)).?;
	try std.testing.expectEqualStrings("new", corrected.text);
	const body = (try json.parse(temp, corrected.body)).value;
	try std.testing.expectEqualStrings("old", json.text(json.listAt(body, "before")[0]));
	try std.testing.expect(json.field(body, "state") == null);
	try std.testing.expectEqual(@as(i64, 0), json.integer(json.field(body, "wins")));
}
