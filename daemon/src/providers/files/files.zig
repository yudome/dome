const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const guardmod = @import("../../lib/fs/guard.zig");
const json = @import("../../lib/text/json.zig");
const proc = @import("../../lib/sys/proc.zig");
const fmt = @import("../../lib/text/fmt.zig");
const paths = @import("../../lib/sys/paths.zig");
const service = @import("../../services/files.zig");
const spotmod = @import("../../lib/fs/spot.zig");
const storemod = @import("../../services/store.zig");
const trashmod = @import("../../lib/fs/trash.zig");

const thumbnail = @import("../../lib/media/thumbnail.zig");
const watchmod = @import("../../lib/sys/watch.zig");
const launcher = @import("../launcher/launcher.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const max_text = 8 * 1024 * 1024;
const max_shown = 8 * 1024;
const max_kept = 512 * 1024;
const max_copies = 8;
const max_lines = 10;
const max_rows = 200;
const shown = 12;
const settle_ms = 300;

pub const Files = struct {
	io: Io,
	service: service.Files,
	launcher: ?*launcher.Launcher = null,
	copies: std.ArrayList(Copy) = .empty,
	copies_mutex: Io.Mutex = .init,

	const Copy = struct { path: []const u8, body: []const u8 };

	pub const calls = [_]catalog.Call(Files){
		.{ .spec = .{ .name = "plan", .summary = "Preview a file change without making it", .args = &.{
			catalog.e("action", std.meta.fieldNames(service.Action)), catalog.opt(catalog.a("paths")), catalog.opt(catalog.s("to")), catalog.opt(catalog.s("name")), catalog.opt(catalog.s("text")), catalog.opt(catalog.s("find")),
			catalog.opt(catalog.e("by", std.meta.fieldNames(service.By))), catalog.opt(catalog.a("rules")), catalog.opt(catalog.a("except")),
		}, .safety = .safe, .reads = true }, .run = callPlan },
		.{ .spec = .{ .name = "apply", .summary = "Make a previewed file change", .args = &.{ catalog.i("plan"), catalog.ev("risk", &.{ "undoable", "risky" }, &.{"risky"}) }, .safety = .confirm }, .run = callApply },
		.{ .spec = .{ .name = "undo", .summary = "Undo the last file change, or one by its number", .args = &.{catalog.opt(catalog.i("id"))}, .safety = .safe }, .run = callUndo },
		.{ .spec = .{ .name = "search", .summary = "Find files and folders by name in the index", .args = &.{ catalog.s("query"), catalog.opt(catalog.ir("limit", 1, max_rows)) }, .safety = .safe, .reads = true }, .run = callSearch },
		.{ .spec = .{ .name = "recent", .summary = "List files that appeared or changed lately, newest first", .args = &.{catalog.opt(catalog.ir("limit", 1, max_rows))}, .safety = .safe, .reads = true }, .run = callRecent },
		.{ .spec = .{ .name = "list", .summary = "List a folder", .args = &.{ catalog.s("path"), catalog.opt(catalog.b("hidden")) }, .safety = .safe, .reads = true }, .run = callList },
		.{ .spec = .{ .name = "info", .summary = "Describe a file or folder", .args = &.{catalog.s("path")}, .safety = .safe, .reads = true }, .run = callInfo },
		.{ .spec = .{ .name = "place", .summary = "Where a file or folder really is, refused when it is private", .args = &.{ catalog.s("path"), catalog.opt(catalog.s("name")) }, .safety = .safe, .reads = true, .hidden = true }, .run = callPlace },
		.{ .spec = .{ .name = "contains", .summary = "Whether a text file contains a text, never what else is in it", .args = &.{ catalog.s("path"), catalog.s("text") }, .safety = .safe, .reads = true }, .run = callContains },
		.{ .spec = .{ .name = "read", .summary = "The first 8 KB of a text file and how many lines were left out; with find, only the lines that have it and how many there are", .args = &.{ catalog.s("path"), catalog.opt(catalog.s("find")) }, .safety = .safe, .reads = true }, .run = callRead },
		.{ .spec = .{ .name = "changed", .summary = "Which lines of a text file differ since it was last called with keep", .args = &.{ catalog.s("path"), catalog.opt(catalog.b("keep")) }, .safety = .safe, .reads = true }, .run = callChanged },
		.{ .spec = .{ .name = "watch", .summary = "Wait until something changes at a path and name it", .args = &.{ catalog.s("path"), catalog.opt(catalog.ir("seconds", 1, 60)) }, .safety = .safe, .reads = true }, .run = callWatch },
		.{ .spec = .{ .name = "thumbnail", .summary = "Make a small picture of an image or video", .args = &.{catalog.s("path")}, .safety = .safe, .reads = true }, .run = callThumbnail },
		.{ .spec = .{ .name = "trashed", .summary = "List what is in the Trash", .args = &.{}, .safety = .safe, .reads = true }, .run = callTrashed },
	};

	pub fn create(allocator: Allocator, io: Io, store: ?*storemod.Store) !*Files {
		const self = try allocator.create(Files);
		const private = try allocator.alloc([]const u8, 4);
		private[0] = paths.dataFile(io, allocator, "store");
		private[1] = try std.fmt.allocPrint(allocator, "{s}/dome", .{proc.dataHome(io, allocator)});
		private[2] = try std.fmt.allocPrint(allocator, "{s}/dome", .{proc.stateHome(io, allocator)});
		private[3] = try std.fmt.allocPrint(allocator, "{s}/dome/identity", .{proc.configHome(io, allocator)});
		for (private) |*path| path.* = Io.Dir.cwd().realPathFileAlloc(io, path.*, allocator) catch path.*;
		const home = proc.home(io, allocator);
		self.* = .{ .io = io, .service = .init(allocator, io, Io.Dir.cwd().realPathFileAlloc(io, home, allocator) catch home, store, private, try trashmod.homeRoot(io, allocator)) };
		return self;
	}

	pub fn provider(self: *Files) hubmod.Provider {
		return hubmod.Provider.of(Files, "files", self);
	}

	pub fn render(_: *Files, writer: *Io.Writer) !void {
		try writer.writeAll("{}");
	}

	pub fn trash(self: *Files, path: []const u8, arena: Allocator) ![]const u8 {
		const plan = try self.service.plan(.{ .action = .trash, .paths = &.{path} }, arena);
		if (plan.steps.items.len == 0) return error.NotTrashed;
		const file = try arena.dupe(u8, plan.steps.items[0].change.to);
		const result = try self.service.apply(plan.id, true, arena);
		return if (result.done == 1) file else error.NotTrashed;
	}

	fn landing(change: anytype) []const u8 {
		return if (change.op == .edited) change.from else change.to;
	}

	fn callPlan(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		var rules: std.ArrayList(service.Rule) = .empty;
		for (json.listAt(args, "rules")) |rule| {
			if (json.textAt(rule, "match").len == 0 or json.textAt(rule, "to").len == 0) return error.BadRule;
			try rules.append(a, .{ .match = json.textAt(rule, "match"), .to = json.textAt(rule, "to") });
		}
		const by = json.textAt(args, "by");
		const plan = try self.service.plan(.{
			.action = std.meta.stringToEnum(service.Action, json.textAt(args, "action")) orelse return error.BadAction,
			.paths = try texts(a, args, "paths"),
			.to = json.textAt(args, "to"),
			.name = json.textAt(args, "name"),
			.text = json.textAt(args, "text"),
			.find = json.textAt(args, "find"),
			.by = if (by.len == 0) null else std.meta.stringToEnum(service.By, by) orelse return error.BadRule,
			.rules = rules.items,
			.except = try texts(a, args, "except"),
		}, a);

		var folders: std.StringArrayHashMapUnmanaged(usize) = .empty;
		var moves: usize = 0;
		for (plan.steps.items) |step| {
			if (step.change.op == .made) continue;
			moves += 1;
			const entry = try folders.getOrPut(a, if (step.change.op == .trashed) "Trash" else std.fs.path.dirname(landing(step.change)) orelse "/");
			entry.value_ptr.* = if (entry.found_existing) entry.value_ptr.* + 1 else 1;
		}
		var out: Io.Writer.Allocating = .init(allocator);
		errdefer out.deinit();
		try out.writer.print("{{\"plan\":{d},\"action\":\"{s}\",\"risk\":\"{s}\",\"items\":{d},\"folders\":[", .{ plan.id, @tagName(plan.action), if (plan.risky) "risky" else "undoable", moves });
		for (folders.keys(), folders.values(), 0..) |folder, count, index| {
			if (index == max_rows) break;
			try out.writer.print("{s}{{\"to\":{f},\"count\":{d}}}", .{ if (index > 0) "," else "", std.json.fmt(folder, .{}), count });
		}
		try out.writer.writeAll("],\"first\":[");
		var written: usize = 0;
		for (plan.steps.items) |step| {
			if (step.change.op == .made and moves > 0) continue;
			if (written == shown) break;
			try out.writer.print("{s}{{\"from\":{f},\"to\":{f}}}", .{ if (written > 0) "," else "", std.json.fmt(step.change.from, .{}), std.json.fmt(if (step.change.op == .trashed) "Trash" else landing(step.change), .{}) });
			written += 1;
		}
		try out.writer.print("],\"skipped\":{d},\"why\":{f}}}", .{ plan.skipped.items.len, std.json.fmt(plan.skipped.items[0..@min(shown, plan.skipped.items.len)], .{}) });
		return out.toOwnedSlice();
	}

	fn callApply(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const id = std.math.cast(u64, json.integer(json.field(args, "plan"))) orelse return error.NoPlan;
		return outcome(allocator, try self.service.apply(id, std.mem.eql(u8, json.textAt(args, "risk"), "risky"), arena.allocator()));
	}

	fn callUndo(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const id = std.math.cast(u64, json.integer(json.field(args, "id"))) orelse return error.NothingToUndo;
		return outcome(allocator, try self.service.undo(id, arena.allocator()));
	}

	fn callSearch(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const query = std.mem.trim(u8, json.textAt(args, "query"), " ");
		if (query.len == 0 or query.len > 200) return error.BadQuery;
		const hits = try (self.launcher orelse return error.NoIndex).findFiles(a, query, limitOf(args, 30));
		var found: std.ArrayList([]const u8) = .empty;
		for (hits) |hit| {
			const path = hit.id["file:".len..];
			if (self.service.hidden(path) or !proc.exists(self.io, path)) continue;
			try found.append(a, path);
		}
		return std.fmt.allocPrint(allocator, "{{\"paths\":{f}}}", .{std.json.fmt(found.items, .{})});
	}

	fn callRecent(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const recent = (self.launcher orelse return error.NoIndex).file_search.recent orelse return error.NoIndex;
		var found: std.ArrayList(struct { path: []const u8, at: i64 }) = .empty;
		const limit = limitOf(args, 30);
		for (try recent.latest(a, limit * 4)) |fresh| {
			if (found.items.len == limit) break;
			if (self.service.hidden(fresh.path) or !proc.exists(self.io, fresh.path)) continue;
			try found.append(a, .{ .path = fresh.path, .at = fresh.at });
		}
		return std.fmt.allocPrint(allocator, "{{\"items\":{f}}}", .{std.json.fmt(found.items, .{})});
	}

	fn callList(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const path = try self.service.resolve(a, json.textAt(args, "path"));
		if (self.service.hidden(Io.Dir.cwd().realPathFileAlloc(self.io, path, a) catch path)) return error.Protected;
		var dir = try Io.Dir.cwd().openDir(self.io, path, .{ .iterate = true });
		defer dir.close(self.io);
		const Row = struct { name: []const u8, kind: []const u8 };
		var rows: std.ArrayList(Row) = .empty;
		var total: usize = 0;
		var names = dir.iterate();
		while (try names.next(self.io)) |entry| {
			if (entry.name[0] == '.' and !json.flag(args, "hidden")) continue;
			total += 1;
			if (rows.items.len < 5000) try rows.append(a, .{ .name = try a.dupe(u8, entry.name), .kind = switch (entry.kind) {
				.directory => "folder",
				.sym_link => "link",
				.file => "file",
				else => "other",
			} });
		}
		sortmod.stable(Row, rows.items, {}, struct {
			fn less(_: void, x: Row, y: Row) bool {
				return std.ascii.lessThanIgnoreCase(x.name, y.name);
			}
		}.less);
		return std.fmt.allocPrint(allocator, "{{\"path\":{f},\"total\":{d},\"items\":{f}}}", .{ std.json.fmt(path, .{}), total, std.json.fmt(rows.items[0..@min(max_rows, rows.items.len)], .{}) });
	}

	fn callInfo(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const spot = try spotmod.Spot.open(self.io, a, try self.service.resolve(a, json.textAt(args, "path")));
		defer spot.close(self.io);
		const seen = try spot.identity();
		self.service.mime.warm();
		const mime = if (seen.kind == .dir) "inode/directory" else self.service.mime.typeOf(a, spot.name) orelse "application/octet-stream";
		return std.fmt.allocPrint(allocator, "{{\"path\":{f},\"kind\":\"{s}\",\"size\":{d},\"changed\":{d},\"mime\":{f}}}", .{ std.json.fmt(spot.path, .{}), @tagName(seen.kind), seen.size, @divFloor(seen.mtime_ns, std.time.ns_per_ms), std.json.fmt(mime, .{}) });
	}

	fn callPlace(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const real = try Io.Dir.cwd().realPathFileAlloc(self.io, try self.service.resolve(a, json.textAt(args, "path")), a);
		const name = json.textAt(args, "name");
		const whole = if (name.len == 0) real else try std.fs.path.join(a, &.{ real, name });
		if (self.service.hidden(real) or self.service.hidden(whole)) return error.Protected;
		return std.fmt.allocPrint(allocator, "{{\"path\":{f}}}", .{std.json.fmt(real, .{})});
	}

	fn callContains(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const path = try Io.Dir.cwd().realPathFileAlloc(self.io, try self.service.resolve(a, json.textAt(args, "path")), a);
		if (self.service.hidden(path)) return error.Protected;
		return std.fmt.allocPrint(allocator, "{{\"found\":{}}}", .{try holds(try proc.readFileLimit(self.io, a, path, max_text), json.textAt(args, "text"))});
	}

	fn holds(body: []const u8, text: []const u8) !bool {
		if (text.len == 0) return error.EmptyText;
		if (!service.isText(body)) return error.NotText;
		if (std.mem.indexOf(u8, body, text) != null) return true;
		var at: usize = 0;
		while (at < body.len) : (at += 1) if (matches(body[at..], text)) return true;
		return false;
	}

	fn matches(body: []const u8, text: []const u8) bool {
		var i: usize = 0;
		var hit = false;
		for (text) |c| {
			if (loose(c)) continue;
			while (i < body.len and loose(body[i])) i += 1;
			if (i == body.len or body[i] != c) return false;
			i += 1;
			hit = true;
		}
		return hit;
	}

	fn loose(c: u8) bool {
		return c == '"' or c == '\'';
	}

	test "a text is looked for only in text" {
		try std.testing.expect(try holds("Lunch on Thursday\n", "Thursday"));
		try std.testing.expect(!try holds("Lunch on Thursday\n", "Tuesday"));
		try std.testing.expect(try holds("Item,Amount\n\"Internet\",55\n", "Internet,55"));
		try std.testing.expect(!try holds("\"Internet\",555\n", "Internet,55\n"));
		try std.testing.expect(!try holds("abc", "\""));
		try std.testing.expectError(error.NotText, holds("PK\x00\x03", "PK"));
		try std.testing.expectError(error.EmptyText, holds("a", ""));
	}

	fn callRead(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const path = try Io.Dir.cwd().realPathFileAlloc(self.io, try self.service.resolve(a, json.textAt(args, "path")), a);
		if (self.service.hidden(path) or !service.everyday(self.service.home, path)) return error.Protected;
		const body = try proc.readFileLimit(self.io, a, path, max_text);
		const find = json.textAt(args, "find");
		if (find.len == 0) return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(try start(body, max_shown), .{})});
		if (!service.isText(body)) return error.NotText;
		const found = try having(a, body, find);
		const cut = try start(found.text, max_shown);
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{ .text = cut.text, .more = cut.more, .found = found.lines }, .{})});
	}

	const Found = struct { text: []const u8, lines: usize };

	fn having(arena: Allocator, body: []const u8, find: []const u8) !Found {
		var out: std.ArrayList(u8) = .empty;
		var count: usize = 0;
		var lines = std.mem.splitScalar(u8, body, '\n');
		while (lines.next()) |line| {
			if (std.mem.indexOf(u8, line, find) == null) continue;
			count += 1;
			try out.print(arena, "{s}\n", .{line});
		}
		return .{ .text = out.items, .lines = count };
	}

	test "a search in a file counts lines, not words" {
		var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
		defer arena.deinit();
		try std.testing.expectEqualDeep(Found{ .text = "ERROR a ERROR\nb ERROR\n", .lines = 2 }, try having(arena.allocator(), "ERROR a ERROR\nok\nb ERROR", "ERROR"));
		try std.testing.expectEqual(0, (try having(arena.allocator(), "ok\n", "ERROR")).lines);
	}

	const Start = struct { text: []const u8, more: usize };

	fn start(body: []const u8, most: usize) !Start {
		if (!service.isText(body)) return error.NotText;
		if (body.len <= most) return .{ .text = body, .more = 0 };
		var end = most;
		while (body[end] & 0xC0 == 0x80) end -= 1;
		if (std.mem.lastIndexOfScalar(u8, body[0..end], '\n')) |at| end = at + 1;
		const rest = std.mem.cutSuffix(u8, body[end..], "\n") orelse body[end..];
		return .{ .text = body[0..end], .more = std.mem.countScalar(u8, rest, '\n') + 1 };
	}

	test "a long text is cut after a line and says how much is left" {
		try std.testing.expectEqualDeep(Start{ .text = "a\nb\n", .more = 0 }, try start("a\nb\n", 8));
		try std.testing.expectEqualDeep(Start{ .text = "a\nb\n", .more = 2 }, try start("a\nb\ncc\nd\n", 5));
		try std.testing.expectEqualDeep(Start{ .text = "a", .more = 1 }, try start("a\u{e9}b", 2));
		try std.testing.expectError(error.NotText, start("PK\x00", 8));
	}

	fn callChanged(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const path = try Io.Dir.cwd().realPathFileAlloc(self.io, try self.service.resolve(a, json.textAt(args, "path")), a);
		if (self.service.hidden(path)) return error.Protected;
		const body = try proc.readFileLimit(self.io, a, path, max_kept);
		if (!service.isText(body)) return error.NotText;
		self.copies_mutex.lockUncancelable(self.io);
		defer self.copies_mutex.unlock(self.io);
		if (json.flag(args, "keep")) {
			try self.keep(path, body);
			return allocator.dupe(u8, "{\"kept\":true}");
		}
		for (self.copies.items) |copy| if (std.mem.eql(u8, copy.path, path)) return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(try differ(a, copy.body, body), .{})});
		return error.NotKept;
	}

	fn keep(self: *Files, path: []const u8, body: []const u8) !void {
		const gpa = self.service.allocator;
		try self.copies.ensureTotalCapacity(gpa, max_copies);
		const name = try gpa.dupe(u8, path);
		errdefer gpa.free(name);
		const text = try gpa.dupe(u8, body);
		for (self.copies.items, 0..) |copy, i| {
			if (!std.mem.eql(u8, copy.path, path)) continue;
			self.drop(i);
			break;
		}
		if (self.copies.items.len == max_copies) self.drop(0);
		self.copies.appendAssumeCapacity(.{ .path = name, .body = text });
	}

	fn drop(self: *Files, index: usize) void {
		const old = self.copies.orderedRemove(index);
		self.service.allocator.free(old.path);
		self.service.allocator.free(old.body);
	}

	const Difference = struct { line: usize, removed: []const []const u8, added: []const []const u8, more: usize };

	fn differ(a: Allocator, before: []const u8, after: []const u8) !Difference {
		const old = try linesOf(a, before);
		const new = try linesOf(a, after);
		const short = @min(old.len, new.len);
		var head: usize = 0;
		while (head < short and std.mem.eql(u8, old[head], new[head])) head += 1;
		var tail: usize = 0;
		while (tail < short - head and std.mem.eql(u8, old[old.len - 1 - tail], new[new.len - 1 - tail])) tail += 1;
		const removed = old[head .. old.len - tail];
		const added = new[head .. new.len - tail];
		return .{ .line = head + 1, .removed = removed[0..@min(removed.len, max_lines)], .added = added[0..@min(added.len, max_lines)], .more = (removed.len -| max_lines) + (added.len -| max_lines) };
	}

	fn linesOf(a: Allocator, body: []const u8) ![]const []const u8 {
		var out: std.ArrayList([]const u8) = .empty;
		var rest = std.mem.splitScalar(u8, std.mem.cutSuffix(u8, body, "\n") orelse body, '\n');
		if (body.len > 0) while (rest.next()) |line| try out.append(a, line);
		return out.items;
	}

	test "only the lines between what stayed the same are told" {
		var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const blank = try differ(a, "Call:\n", "Call:\n\n555\n");
		try std.testing.expectEqual(@as(usize, 2), blank.line);
		try std.testing.expectEqual(@as(usize, 0), blank.removed.len);
		try std.testing.expectEqual(@as(usize, 2), blank.added.len);
		try std.testing.expectEqualStrings("", blank.added[0]);
		const spaces = try differ(a, "a\n x = 0\nb\n", "a\n x= 0\nb");
		try std.testing.expectEqualStrings(" x = 0", spaces.removed[0]);
		try std.testing.expectEqualStrings(" x= 0", spaces.added[0]);
		const none = try differ(a, "a\na\n", "a\na\n");
		try std.testing.expectEqual(@as(usize, 0), none.removed.len + none.added.len);
		try std.testing.expectEqual(@as(usize, 1), (try differ(a, "a\na\n", "a\n")).removed.len);
	}

	fn callWatch(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const path = try Io.Dir.cwd().realPathFileAlloc(self.io, try self.service.resolve(a, json.textAt(args, "path")), a);
		if (self.service.hidden(path)) return error.Protected;
		const folder = (try Io.Dir.cwd().statFile(self.io, path, .{})).kind == .directory;
		var watcher = try watchmod.Watcher.init();
		defer watcher.close();
		try watcher.add(if (folder) path else try a.dupeSentinel(u8, std.fs.path.dirname(path) orelse "/", 0));
		const asked = json.integer(json.field(args, "seconds"));
		const until = fmt.nowMs(self.io) + 1000 * (if (asked > 0) @min(asked, 60) else 30);
		var names: std.StringArrayHashMapUnmanaged(void) = .empty;
		while (names.count() < max_rows) {
			const left = if (names.count() > 0) settle_ms else until - fmt.nowMs(self.io);
			if (left <= 0 or (!watcher.pending() and !watcher.wait(@intCast(left)))) break;
			const name = try watcher.next();
			if (folder or std.mem.eql(u8, name, std.fs.path.basename(path))) try names.put(a, try a.dupe(u8, name), {});
			if (fmt.nowMs(self.io) >= until) break;
		}
		return std.fmt.allocPrint(allocator, "{{\"path\":{f},\"changed\":{f},\"exists\":{}}}", .{ std.json.fmt(path, .{}), std.json.fmt(names.keys(), .{}), proc.exists(self.io, path) });
	}

	fn callThumbnail(self: *Files, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const path = try Io.Dir.cwd().realPathFileAlloc(self.io, try self.service.resolve(a, json.textAt(args, "path")), a);
		if (self.service.hidden(path)) return error.Protected;
		const stat = try Io.Dir.cwd().statFile(self.io, path, .{});
		if (stat.kind != .file) return error.NoThumbnail;
		const cache = try std.fmt.allocPrint(a, "{s}/thumbnails", .{proc.cacheHome(self.io, a)});
		return std.fmt.allocPrint(allocator, "{{\"path\":{f}}}", .{std.json.fmt(try thumbnail.get(self.io, a, cache, path, stat.mtime.toSeconds()), .{})});
	}

	fn callTrashed(self: *Files, _: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		var mounts = try guardmod.Guard.init(a, self.io, &.{});
		var items: std.ArrayList(trashmod.Item) = .empty;
		try service.allTrash(self.io, a, &mounts, self.service.trash, &items);
		sortmod.stable(trashmod.Item, items.items, {}, struct {
			fn later(_: void, x: trashmod.Item, y: trashmod.Item) bool {
				return std.mem.lessThan(u8, y.deleted, x.deleted);
			}
		}.later);
		return std.fmt.allocPrint(allocator, "{{\"total\":{d},\"items\":{f}}}", .{ items.items.len, std.json.fmt(items.items[0..@min(max_rows, items.items.len)], .{}) });
	}
};

fn limitOf(args: json.Value, fallback: usize) usize {
	const limit = json.integer(json.field(args, "limit"));
	return if (limit > 0) @intCast(@min(limit, max_rows)) else fallback;
}

fn texts(arena: Allocator, args: json.Value, key: []const u8) ![]const []const u8 {
	const items = json.listAt(args, key);
	const out = try arena.alloc([]const u8, items.len);
	for (items, out) |item, *text| text.* = json.text(item);
	return out;
}

fn outcome(allocator: Allocator, result: service.Outcome) ![]u8 {
	return std.fmt.allocPrint(allocator, "{{\"undo\":{d},\"done\":{d},\"left\":{d},\"failed\":{d},\"why\":{f}}}", .{ result.undo, result.done, result.left, result.failed.len, std.json.fmt(result.failed[0..@min(shown, result.failed.len)], .{}) });
}
