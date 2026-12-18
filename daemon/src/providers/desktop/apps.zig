const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const proc = @import("../../lib/sys/proc.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const inotify = @import("../../lib/sys/watch.zig");
const execmod = @import("../../lib/sys/exec.zig");
const json = @import("../../lib/text/json.zig");
const rank = @import("../../lib/text/rank.zig");
const catalogue = @import("../launcher/catalogue.zig");

const settle_ms = 400;

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

pub const Entry = struct {
	id: []u8,
	name: []u8,
	icon: []u8,
	exec: []u8,
	command: []u8,
	terminal: bool = false,
	wmclass: []u8 = &.{},
	comment: []u8 = &.{},
};

pub const EntryOut = struct {
	id: []const u8,
	name: []const u8,
	icon: []const u8,
	exec: []const u8,
	command: []const u8,
	terminal: bool,
	wmclass: []const u8,
	comment: []const u8,
};

pub const Launch = struct {
	ctx: *anyopaque,
	run: *const fn (*anyopaque, []const u8) void,
};

pub const Apps = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	entries: std.ArrayListUnmanaged(Entry) = .empty,
	changed_ctx: ?*anyopaque = null,
	changed: ?*const fn (*anyopaque) void = null,
	launch: ?Launch = null,
	@"error": []u8 = &.{},

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Apps {
		const self = try allocator.create(Apps);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.scratch = std.heap.ArenaAllocator.init(allocator),
		};

		return self;
	}

	pub const commands = [_]catalog.Command(Apps){
		.{ .spec = .{ .name = "open", .summary = "Launch an app by exact name, id or best match", .args = &.{catalog.s("open")}, .safety = .safe }, .run = cmdOpen },
	};

	pub fn provider(self: *Apps) hubmod.Provider {
		return hubmod.Provider.of(Apps, "apps", self);
	}

	pub fn onLaunch(self: *Apps, launch: Launch) void {
		self.launch = launch;
	}

	fn cmdOpen(self: *Apps, value: json.Value) void {
		if (json.field(value, "open") == null) return;
		self.open(json.textAt(value, "open"));
	}

	fn open(self: *Apps, query: []const u8) void {
		const needle = std.mem.trim(u8, query, " \t\r\n");
		var matched: ?[]u8 = null;

		if (needle.len > 0) {
			var arena = std.heap.ArenaAllocator.init(self.allocator);
			defer arena.deinit();

			self.mutex.lockUncancelable(self.io);
			if (matchApp(arena.allocator(), self.entries.items, needle)) |index| {
				matched = self.allocator.dupe(u8, self.entries.items[index].id) catch null;
			}
			self.mutex.unlock(self.io);
		}

		if (matched) |id| {
			defer self.allocator.free(id);
			if (self.launch) |launch| {
				self.setError("");
				launch.run(launch.ctx, id);
				return;
			}
			self.setError("app launcher unavailable");
			return;
		}

		if (needle.len == 0) {
			self.setError("empty app name");
			return;
		}

		const message = std.fmt.allocPrint(self.allocator, "no app matching \"{s}\"", .{needle}) catch return;
		defer self.allocator.free(message);
		self.setError(message);
	}

	fn setError(self: *Apps, message: []const u8) void {
		const copy: []u8 = if (message.len == 0) &.{} else self.allocator.dupe(u8, message) catch &.{};

		self.mutex.lockUncancelable(self.io);
		const changed = !std.mem.eql(u8, self.@"error", copy);
		if (self.@"error".len > 0) self.allocator.free(self.@"error");
		self.@"error" = copy;
		self.mutex.unlock(self.io);

		if (changed) self.hub.publish();
	}


	/// Hands the parsed entries to `callback` while the list is locked for the
	/// duration of the call. The slice is valid only inside the callback.
	pub fn view(self: *Apps, ctx: anytype, callback: fn (@TypeOf(ctx), []const Entry) void) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		callback(ctx, self.entries.items);
	}

	pub fn start(self: *Apps) !void {
		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();
	}

	pub fn onChange(self: *Apps, ctx: *anyopaque, callback: *const fn (*anyopaque) void) void {
		self.changed_ctx = ctx;
		self.changed = callback;
	}

	fn loop(self: *Apps) void {
		self.scan();

		var watcher = inotify.Watcher.init() catch {
			while (true) {
				sleep.ms(60_000);
				self.scan();
			}
		};

		self.watchDirs(&watcher);

		while (true) {
			if (!watcher.wait(60_000)) continue;

			watcher.drain();

			while (true) {
				sleep.ms(settle_ms);
				if (!watcher.wait(0)) break;
				watcher.drain();
			}

			self.scan();
			self.watchDirs(&watcher);

			if (self.changed) |callback| callback(self.changed_ctx.?);
		}
	}

	fn watchDirs(self: *Apps, watcher: *inotify.Watcher) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const dirs = self.appDirs(arena.allocator()) catch return;

		for (dirs) |dir| {
			const z = arena.allocator().allocSentinel(u8, dir.len, 0) catch continue;
			@memcpy(z, dir);
			watcher.add(z) catch {};
		}
	}

	fn appDirs(self: *Apps, allocator: Allocator) ![]const []const u8 {
		var out: std.ArrayListUnmanaged([]const u8) = .empty;

		const home = proc.home(self.io, self.allocator);

		try out.append(allocator, try std.fmt.allocPrint(allocator, "{s}/.local/share/applications", .{home}));
		try out.append(allocator, "/var/lib/flatpak/exports/share/applications");
		try out.append(allocator, try std.fmt.allocPrint(allocator, "{s}/.local/share/flatpak/exports/share/applications", .{home}));

		const data_dirs = proc.env(self.io, self.allocator, "XDG_DATA_DIRS") orelse "/usr/local/share:/usr/share";
		var parts = std.mem.splitScalar(u8, data_dirs, ':');

		while (parts.next()) |dir| {
			if (dir.len == 0) continue;

			try out.append(allocator, try std.fmt.allocPrint(allocator, "{s}/applications", .{dir}));
		}

		return out.items;
	}

	fn scan(self: *Apps) void {
		var found: std.ArrayListUnmanaged(Entry) = .empty;

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const dirs = self.appDirs(arena.allocator()) catch return;

		for (dirs) |dir| self.scanDir(dir, &found, 0);

		self.mutex.lockUncancelable(self.io);
		for (self.entries.items) |entry| self.freeEntry(entry);
		self.entries.deinit(self.allocator);
		self.entries = found;
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	fn freeEntry(self: *Apps, entry: Entry) void {
		self.allocator.free(entry.id);
		self.allocator.free(entry.name);
		self.allocator.free(entry.icon);
		self.allocator.free(entry.exec);
		self.allocator.free(entry.command);
		if (entry.wmclass.len > 0) self.allocator.free(entry.wmclass);
		if (entry.comment.len > 0) self.allocator.free(entry.comment);
	}

	fn scanDir(self: *Apps, path: []const u8, out: *std.ArrayListUnmanaged(Entry), depth: usize) void {
		var dir = std.Io.Dir.cwd().openDir(self.io, path, .{ .iterate = true }) catch return;
		defer dir.close(self.io);

		var it = dir.iterate();

		while (it.next(self.io) catch null) |item| {
			const child = std.fmt.allocPrint(self.allocator, "{s}/{s}", .{ path, item.name }) catch continue;
			defer self.allocator.free(child);

			if (item.kind == .directory) {
				if (depth < 5) self.scanDir(child, out, depth + 1);
				continue;
			}

			if (item.kind != .file and item.kind != .sym_link) continue;
			if (!std.mem.endsWith(u8, item.name, ".desktop")) continue;

			if (self.parseEntry(child, item.name)) |entry| {
				if (hasId(out.items, entry.id)) {
					self.freeEntry(entry);
					continue;
				}

				out.append(self.allocator, entry) catch continue;
			}
		}
	}

	fn parseEntry(self: *Apps, path: []const u8, file_name: []const u8) ?Entry {
		const body = proc.readFile(self.io, self.allocator, path) catch return null;
		defer self.allocator.free(body);

		var name: []const u8 = "";
		var icon: []const u8 = "";
		var exec: []const u8 = "";
		var comment: []const u8 = "";
		var wmclass: []const u8 = "";
		var terminal = false;
		var hidden = false;
		var in_entry = false;

		var lines = std.mem.splitScalar(u8, body, '\n');

		while (lines.next()) |raw| {
			const line = std.mem.trim(u8, raw, " \t\r");

			if (line.len == 0 or line[0] == '#' or line[0] == ';') continue;

			if (line[0] == '[') {
				in_entry = std.mem.eql(u8, line, "[Desktop Entry]");
				continue;
			}

			if (!in_entry) continue;

			const split = std.mem.indexOfScalar(u8, line, '=') orelse continue;
			const key = std.mem.trim(u8, line[0..split], " \t");
			const value = std.mem.trim(u8, line[split + 1 ..], " \t");

			if (std.mem.eql(u8, key, "Name")) name = value;
			if (std.mem.eql(u8, key, "Icon")) icon = value;
			if (std.mem.eql(u8, key, "Exec")) exec = value;
			if (std.mem.eql(u8, key, "Comment")) comment = value;
			if (std.mem.eql(u8, key, "StartupWMClass")) wmclass = value;
			if (std.mem.eql(u8, key, "Terminal")) terminal = std.mem.eql(u8, value, "true");
			if (std.mem.eql(u8, key, "NoDisplay") and std.mem.eql(u8, value, "true")) hidden = true;
			if (std.mem.eql(u8, key, "Hidden") and std.mem.eql(u8, value, "true")) hidden = true;
		}

		if (hidden or name.len == 0 or exec.len == 0) return null;

		const dot = std.mem.lastIndexOfScalar(u8, file_name, '.') orelse file_name.len;

		const command = execmod.line(self.allocator, exec) catch return null;

		return .{
			.id = self.allocator.dupe(u8, file_name[0..dot]) catch return null,
			.name = self.allocator.dupe(u8, name) catch return null,
			.icon = self.allocator.dupe(u8, icon) catch return null,
			.exec = self.allocator.dupe(u8, command) catch return null,
			.command = command,
			.terminal = terminal,
			.wmclass = self.allocator.dupe(u8, wmclass) catch &.{},
			.comment = self.allocator.dupe(u8, comment) catch &.{},
		};
	}

	pub fn render(self: *Apps, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);

		try writer.writeAll("{\"entries\":{");
		for (self.entries.items, 0..) |entry, i| {
			if (i > 0) try writer.writeAll(",");
			try writer.print("\"{s}\":", .{entry.id});
			try writer.print("{f}", .{std.json.fmt(EntryOut{
				.id = entry.id,
				.name = entry.name,
				.icon = entry.icon,
				.exec = entry.exec,
				.command = entry.command,
				.terminal = entry.terminal,
				.wmclass = entry.wmclass,
				.comment = entry.comment,
			}, .{})});
		}
		try writer.writeAll("},\"error\":");
		try json.encodeText(writer, self.@"error");
		try writer.writeAll("}");
	}
};

const Match = struct {
	index: usize,
	exact: bool,
	score: f64,
	name: []const u8,
};

fn betterMatch(a: Match, b: Match) bool {
	if (a.exact != b.exact) return a.exact;
	if (a.score != b.score) return a.score > b.score;
	return std.mem.lessThan(u8, a.name, b.name);
}

fn matchApp(arena: Allocator, entries: []const Entry, query: []const u8) ?usize {
	const needle = std.mem.trim(u8, query, " \t\r\n");
	if (needle.len == 0) return null;

	var best: ?Match = null;

	for (entries, 0..) |entry, index| {
		if (catalogue.isIgnored(entry.id)) continue;
		if (catalogue.isDropped(entry.id)) continue;

		const name = catalogue.nameAlias(entry.id, entry.name);
		const keywords = [_][]const u8{entry.id};
		const exact = eqlTrimmedIgnoreCase(entry.id, needle) or
			eqlTrimmedIgnoreCase(entry.name, needle) or
			eqlTrimmedIgnoreCase(entry.wmclass, needle);
		const score = rank.rowScore(arena, name, &keywords, needle);
		if (!exact and score == null) continue;

		const candidate: Match = .{
			.index = index,
			.exact = exact,
			.score = score orelse 0,
			.name = name,
		};

		if (best == null or betterMatch(candidate, best.?)) best = candidate;
	}

	return if (best) |choice| choice.index else null;
}

fn eqlTrimmedIgnoreCase(text: []const u8, needle: []const u8) bool {
	const trimmed = std.mem.trim(u8, text, " \t\r\n");
	return trimmed.len > 0 and std.ascii.eqlIgnoreCase(trimmed, needle);
}

fn hasId(entries: []const Entry, id: []const u8) bool {
	for (entries) |entry| {
		if (std.mem.eql(u8, entry.id, id)) return true;
	}

	return false;
}

const LaunchRecorder = struct {
	buf: [64]u8 = undefined,
	len: usize = 0,
	calls: usize = 0,

	fn run(ctx: *anyopaque, id: []const u8) void {
		const self: *LaunchRecorder = @ptrCast(@alignCast(ctx));
		self.calls += 1;
		const n = @min(id.len, self.buf.len);
		@memcpy(self.buf[0..n], id[0..n]);
		self.len = n;
	}

	fn last(self: *const LaunchRecorder) []const u8 {
		return self.buf[0..self.len];
	}
};

fn appendTestEntry(self: *Apps, spec: struct { id: []const u8, name: []const u8, wmclass: []const u8 = "" }) !void {
	try self.entries.append(self.allocator, .{
		.id = try self.allocator.dupe(u8, spec.id),
		.name = try self.allocator.dupe(u8, spec.name),
		.icon = try self.allocator.dupe(u8, "icon"),
		.exec = try self.allocator.dupe(u8, "exec"),
		.command = try self.allocator.dupe(u8, "exec"),
		.wmclass = if (spec.wmclass.len > 0) try self.allocator.dupe(u8, spec.wmclass) else &.{},
		.comment = &.{},
	});
}

fn sendOpen(apps: *Apps, a: Allocator, query: []const u8) !void {
	var map: std.json.ObjectMap = .empty;
	try map.put(a, "open", .{ .string = query });
	apps.cmdOpen(.{ .object = map });
}

test "the desktop scan walks nested dirs, skips hidden entries and stops at the depth limit" {
	const io = std.Io.Threaded.global_single_threaded.io();

	var hub: hubmod.Hub = .{ .allocator = std.testing.allocator, .io = io };
	const self = try Apps.create(std.testing.allocator, io, &hub);
	defer {
		for (self.entries.items) |entry| self.freeEntry(entry);
		self.entries.deinit(std.testing.allocator);
		self.scratch.deinit();
		std.testing.allocator.destroy(self);
	}

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const visible =
		"[Desktop Entry]\n" ++
		"Name=Top App\n" ++
		"Icon=top\n" ++
		"Exec=/bin/top %U\n";

	try tmp.dir.writeFile(io, .{ .sub_path = "Top.desktop", .data = visible });
	try tmp.dir.createDirPath(io, "sub/deeper/one/two/three/four");
	try tmp.dir.writeFile(io, .{ .sub_path = "sub/Nested.desktop", .data = visible });
	try tmp.dir.writeFile(io, .{ .sub_path = "sub/notes.txt", .data = "not a desktop file" });
	try tmp.dir.writeFile(io, .{ .sub_path = "sub/Hidden.desktop", .data =
		"[Desktop Entry]\n" ++
		"Name=Hidden App\n" ++
		"Exec=/bin/hidden\n" ++
		"Hidden=true\n" });
	try tmp.dir.writeFile(io, .{ .sub_path = "sub/deeper/one/two/three/four/Missed.desktop", .data = visible });

	var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	const len = try tmp.dir.realPath(io, &buffer);

	var out: std.ArrayListUnmanaged(Entry) = .empty;
	defer {
		for (out.items) |entry| self.freeEntry(entry);
		out.deinit(std.testing.allocator);
	}

	self.scanDir(buffer[0..len], &out, 0);

	try std.testing.expectEqual(@as(usize, 2), out.items.len);

	var ids: [2][]const u8 = undefined;
	for (out.items, 0..) |entry, index| ids[index] = entry.id;

	std.mem.sort([]const u8, &ids, {}, struct {
		fn less(_: void, a: []const u8, b: []const u8) bool {
			return std.mem.lessThan(u8, a, b);
		}
	}.less);

	try std.testing.expectEqualStrings("Nested", ids[0]);
	try std.testing.expectEqualStrings("Top", ids[1]);

	for (out.items) |entry| {
		try std.testing.expectEqualStrings("Top App", entry.name);
		try std.testing.expectEqualStrings("/bin/top", entry.command);
	}
}

test "the apps open command matches exact, fuzzy and ambiguous and reports no match" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	defer {
		hub.providers.deinit(allocator);
		if (hub.last_body) |body| allocator.free(body);
		allocator.free(hub.last_spans);
	}

	const self = try Apps.create(allocator, io, &hub);
	defer {
		for (self.entries.items) |entry| self.freeEntry(entry);
		self.entries.deinit(allocator);
		if (self.@"error".len > 0) allocator.free(self.@"error");
		self.scratch.deinit();
		allocator.destroy(self);
	}
	try hub.add(self.provider());

	try appendTestEntry(self, .{ .id = "foot", .name = "Foot Terminal", .wmclass = "foot" });
	try appendTestEntry(self, .{ .id = "firefox", .name = "Mozilla Firefox", .wmclass = "firefox" });
	try appendTestEntry(self, .{ .id = "image-viewer", .name = "Image Viewer" });
	try appendTestEntry(self, .{ .id = "davinci", .name = "Davinci" });
	try appendTestEntry(self, .{ .id = "gedit", .name = "Text Editor", .wmclass = "org.gnome.Example" });

	var recorder: LaunchRecorder = .{};
	self.onLaunch(.{ .ctx = &recorder, .run = LaunchRecorder.run });

	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	try sendOpen(self, a, "  FOOT  ");
	try std.testing.expectEqual(@as(usize, 1), recorder.calls);
	try std.testing.expectEqualStrings("foot", recorder.last());

	try sendOpen(self, a, "  mozilla firefox ");
	try std.testing.expectEqual(@as(usize, 2), recorder.calls);
	try std.testing.expectEqualStrings("firefox", recorder.last());

	try sendOpen(self, a, " ORG.GNOME.EXAMPLE ");
	try std.testing.expectEqual(@as(usize, 3), recorder.calls);
	try std.testing.expectEqualStrings("gedit", recorder.last());

	try sendOpen(self, a, "fire");
	try std.testing.expectEqual(@as(usize, 4), recorder.calls);
	try std.testing.expectEqualStrings("firefox", recorder.last());

	try sendOpen(self, a, "vi");
	try std.testing.expectEqual(@as(usize, 5), recorder.calls);
	try std.testing.expectEqualStrings("image-viewer", recorder.last());

	try sendOpen(self, a, " zzz ");
	try std.testing.expectEqual(@as(usize, 5), recorder.calls);
	var body = try hub.syncSnapshot(a);
	var section = json.field((try json.parse(a, body)).value, "apps").?;
	try std.testing.expectEqualStrings("no app matching \"zzz\"", json.textAt(section, "error"));

	try sendOpen(self, a, "foot");
	try std.testing.expectEqual(@as(usize, 6), recorder.calls);
	try std.testing.expectEqualStrings("foot", recorder.last());
	body = try hub.syncSnapshot(a);
	section = json.field((try json.parse(a, body)).value, "apps").?;
	try std.testing.expectEqualStrings("", json.textAt(section, "error"));
}
