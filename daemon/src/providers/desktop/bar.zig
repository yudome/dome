const std = @import("std");
const watchmod = @import("../../lib/sys/watch.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const proc = @import("../../lib/sys/proc.zig");
const paths = @import("../../lib/sys/paths.zig");
const persist = @import("../../services/persist.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const fmt = @import("../../lib/text/fmt.zig");
const localtime = @import("../../lib/text/localtime.zig");
const looper = @import("../../services/loop.zig");
const settings = @import("../../services/settings.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;
const Value = json.Value;

const empty = "{\"position\":\"top\",\"transparent\":false,\"centerAnchor\":\"\",\"left\":[],\"center\":[],\"right\":[]}";

pub const Bar = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	body: []u8 = &.{},
	seen_at: std.Io.Timestamp = .zero,
	clock_format: []u8 = &.{},
	watcher: ?watchmod.Watcher = null,
	watch_name: []u8 = &.{},

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Bar {
		const self = try allocator.create(Bar);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.body = try allocator.dupe(u8, empty),
		};

		return self;
	}

	pub const calls = [_]catalog.Call(Bar){
		.{ .spec = .{ .name = "layout", .summary = "Write the bar layout document", .args = &.{catalog.o("layout")}, .safety = .confirm }, .run = callLayout },
	};

	pub fn provider(self: *Bar) hubmod.Provider {
		return hubmod.Provider.of(Bar, "bar", self);
	}


	pub fn start(self: *Bar) !void {
		self.reload();
		self.watchFile();

		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();

		settings.onChange(.{ .ctx = self, .run = settingsChanged });
	}

	fn settingsChanged(ctx: *anyopaque) void {
		const self: *Bar = @ptrCast(@alignCast(ctx));
		self.reload();
	}

	fn watchFile(self: *Bar) void {
		const target = pathOf(self.io, self.allocator) catch return;
		defer self.allocator.free(target);
		const dir_path = std.fs.path.dirname(target) orelse return;
		const name = std.fs.path.basename(target);
		self.watch_name = self.allocator.dupe(u8, name) catch return;

		var dir_buf: [std.fs.max_path_bytes + 1]u8 = undefined;
		const dir = std.fmt.bufPrintSentinel(&dir_buf, "{s}", .{dir_path}, 0) catch return;
		var watcher = watchmod.Watcher.init() catch return;
		watcher.add(dir) catch {
			watcher.close();
			return;
		};
		self.watcher = watcher;
	}

	fn wait(ctx: *anyopaque, ms: u64) void {
		const self: *Bar = @ptrCast(@alignCast(ctx));
		if (self.watcher) |*watcher| {
			_ = watcher.wait(@intCast(@min(ms, std.math.maxInt(i32))));
		} else sleep.ms(ms);
	}

	fn loop(self: *Bar) void {
		var runner = looper.Loop{ .interval_ms = 1000, .waiter = .{ .ctx = self, .wait = wait } };
		runner.run(Bar, self, step);
	}

	fn step(self: *Bar) looper.Next {
		if (self.watcher) |*watcher| {
			var changed = false;
			while (watcher.pending()) {
				const name = watcher.next() catch break;
				if (self.watch_name.len == 0 or std.mem.eql(u8, name, self.watch_name)) changed = true;
			}
			if (changed) {
				sleep.ms(120);
				self.watch();
			}
		} else self.watch();

		self.hub.publish();

		self.mutex.lockUncancelable(self.io);
		const every: i64 = if (localtime.showsSeconds(self.clock_format)) 1000 else 60_000;
		self.mutex.unlock(self.io);

		return .{ .after = @intCast(@max(1, every - @mod(fmt.nowMs(self.io), every) + 5)) };
	}

	fn watch(self: *Bar) void {
		const path = pathOf(self.io, self.allocator) catch return;
		defer self.allocator.free(path);

		if (!persist.changed(self.io, path, self.seen_at)) return;

		self.reload();
	}

	pub fn reload(self: *Bar) void {
		const path = pathOf(self.io, self.allocator) catch return;
		defer self.allocator.free(path);

		const file = persist.load(self.io, self.allocator, path);
		defer file.deinit(self.allocator);

		const next = normalize(self.allocator, file.body) catch self.allocator.dupe(u8, empty) catch return;

		const format = clockFormat(self.io, self.allocator, next) catch {
			self.allocator.free(next);
			return;
		};

		self.mutex.lockUncancelable(self.io);
		self.allocator.free(self.body);
		self.body = next;
		self.allocator.free(self.clock_format);
		self.clock_format = format;
		if (file.mtime) |at| self.seen_at = at;
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	pub fn render(self: *Bar, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		var buffer: [256]u8 = undefined;
		var clock: Writer = .fixed(&buffer);
		const now = fmt.nowMs(self.io);
		localtime.writeStamp(&clock, now, localtime.offsetAt(now), self.clock_format) catch {};

		try writer.writeAll(self.body[0 .. self.body.len - 1]);
		try writer.print(",\"clock\":{f}}}", .{std.json.fmt(clock.buffered(), .{})});
	}

	pub fn call(self: *Bar, method: []const u8, args: json.Value, alloc: Allocator) ![]u8 {
		return catalog.dispatchCall(Bar, self, Bar.calls, method, args, alloc);
	}

	fn callLayout(self: *Bar, args: json.Value, alloc: Allocator) ![]u8 {
		const text = try layoutFile(alloc, json.field(args, "layout") orelse return error.NoLayout);
		const path = try pathOf(self.io, alloc);
		try proc.writeFileAtomic(self.io, alloc, path, text);
		self.reload();

		return alloc.dupe(u8, "{\"ok\":true}");
	}
};

/// The clock's own format in the layout, else the `clockFormat` setting. Caller owns the result.
fn clockFormat(io: Io, allocator: Allocator, body: []const u8) ![]u8 {
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();

	const layout = (try json.parse(arena.allocator(), body)).value;
	for ([_][]const u8{ "left", "center", "right" }) |side| {
		for (json.listAt(layout, side)) |slot| {
			const own = json.textAt(slot, "format");
			if (own.len > 0 and std.mem.eql(u8, json.textAt(slot, "id"), "clock")) return allocator.dupe(u8, own);
		}
	}

	if (settings.Settings.load(io, allocator)) |loaded| {
		defer loaded.deinit();
		if (loaded.text("clockFormat", allocator)) |format| return format;
	}

	return allocator.dupe(u8, "h:mm");
}

fn layoutFile(allocator: Allocator, layout: Value) ![]u8 {
	var text: Writer.Allocating = .init(allocator);
	errdefer text.deinit();

	try writeLayout(&text.writer, layout, 0, false);
	try text.writer.writeByte('\n');
	allocator.free(try normalize(allocator, text.written()));

	return text.toOwnedSlice();
}

fn writeLayout(w: *Writer, value: Value, level: usize, compact: bool) !void {
	switch (value) {
		.object => |map| {
			if (compact) {
				try w.writeAll("{ ");
				var first = true;
				var it = map.iterator();
				while (it.next()) |entry| {
					if (!first) try w.writeAll(", ");
					first = false;
					try std.json.Stringify.encodeJsonString(entry.key_ptr.*, .{}, w);
					try w.writeAll(": ");
					try writeLayout(w, entry.value_ptr.*, level, true);
				}
				try w.writeAll(" }");
				return;
			}

			try w.writeAll("{\n");
			var first = true;
			var it = map.iterator();
			while (it.next()) |entry| {
				if (!first) try w.writeAll(",\n");
				first = false;
				try indent(w, level + 1);
				try std.json.Stringify.encodeJsonString(entry.key_ptr.*, .{}, w);
				try w.writeAll(": ");
				try writeLayout(w, entry.value_ptr.*, level + 1, false);
			}
			try w.writeByte('\n');
			try indent(w, level);
			try w.writeByte('}');
		},
		.array => |items| {
			try w.writeAll("[\n");
			for (items.items, 0..) |item, i| {
				if (i > 0) try w.writeAll(",\n");
				try indent(w, level + 1);
				try writeLayout(w, item, level + 1, item == .object or item == .array);
			}
			try w.writeByte('\n');
			try indent(w, level);
			try w.writeByte(']');
		},
		else => try w.print("{f}", .{std.json.fmt(value, .{})}),
	}
}

fn indent(w: *Writer, level: usize) !void {
	for (0..level) |_| try w.writeByte('\t');
}

fn pathOf(io: Io, allocator: Allocator) ![]u8 {
	return std.fmt.allocPrint(allocator, "{s}/topbarlayout.json", .{paths.settingsDir(io, allocator)});
}

fn normalize(allocator: Allocator, body: []const u8) ![]u8 {
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();

	const parsed = try json.parse(arena.allocator(), body);
	const root = parsed.value;

	const bar = json.field(root, "bar") orelse return error.NoBar;
	const layout = json.field(bar, "layout") orelse return error.NoLayout;

	const position = json.textAt(bar, "position");
	const anchor = json.textAt(bar, "centerAnchor");

	const out = struct {
		position: []const u8,
		transparent: bool,
		centerAnchor: []const u8,
		left: []Value,
		center: []Value,
		right: []Value,
	}{
		.position = if (std.mem.eql(u8, position, "bottom")) "bottom" else "top",
		.transparent = json.flag(bar, "transparent"),
		.centerAnchor = anchor,
		.left = slots(arena.allocator(), json.field(layout, "left")),
		.center = slots(arena.allocator(), json.field(layout, "center")),
		.right = slots(arena.allocator(), json.field(layout, "right")),
	};

	var text: Writer.Allocating = .init(allocator);
	errdefer text.deinit();

	try text.writer.print("{f}", .{std.json.fmt(out, .{})});

	return text.toOwnedSlice();
}

fn slots(allocator: Allocator, value: ?Value) []Value {
	var out: std.ArrayListUnmanaged(Value) = .empty;

	for (json.list(value)) |entry| {
		if (json.textAt(entry, "id").len == 0) continue;

		out.append(allocator, entry) catch continue;
	}

	return out.items;
}

test "the bar layout keeps the slots the shell can draw" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const text = try normalize(arena.allocator(),
		\\{"version":1,"bar":{"position":"bottom","transparent":true,"centerAnchor":"clock","layout":{
		\\ "left":[{"id":"workspaces"},{"id":""}],
		\\ "center":[{"id":"clock"}],
		\\ "right":[{"id":"cpu","mode":"rss"}]}}}
	);

	const parsed = try json.parse(arena.allocator(), text);
	try std.testing.expectEqualStrings("bottom", json.textAt(parsed.value, "position"));
	try std.testing.expect(json.flag(parsed.value, "transparent"));
	try std.testing.expectEqualStrings("clock", json.textAt(parsed.value, "centerAnchor"));
	try std.testing.expectEqual(@as(usize, 1), json.listAt(parsed.value, "left").len);
	try std.testing.expectEqualStrings("rss", json.textAt(json.listAt(parsed.value, "right")[0], "mode"));
}

test "bar.layout writes a layout the shell reads back and rejects one it cannot" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const given = try json.parse(a,
		\\{"version":1,"bar":{"position":"top","centerAnchor":"clock","layout":{"left":[{"id":"workspaces"}],"center":[{"id":"clock"}],"right":[{"id":"cpu"},{"id":"memory"}]}}}
	);
	const file = try layoutFile(a, given.value);
	try std.testing.expect(std.mem.endsWith(u8, file, "}\n"));
	try std.testing.expect(std.mem.indexOf(u8, file, "\t\t\t\t{ \"id\": \"workspaces\" }\n") != null);

	const back = try json.parse(a, try normalize(a, file));
	try std.testing.expectEqual(@as(usize, 2), json.listAt(back.value, "right").len);
	try std.testing.expectEqualStrings("memory", json.textAt(json.listAt(back.value, "right")[1], "id"));

	const broken = try json.parse(a, "{\"version\":1,\"bar\":{}}");
	try std.testing.expectError(error.NoLayout, layoutFile(a, broken.value));
}

test "a broken layout is rejected" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	try std.testing.expectError(error.NoBar, normalize(arena.allocator(), "{\"version\":1}"));

	if (normalize(arena.allocator(), "nonsense")) |_| {
		return error.TestUnexpectedResult;
	} else |_| {}
}
