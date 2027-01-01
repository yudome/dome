const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const proc = @import("../../lib/sys/proc.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const inotify = @import("../../lib/sys/watch.zig");
const execmod = @import("../../lib/sys/exec.zig");
const json = @import("../../lib/text/json.zig");
const rank = @import("../../lib/text/rank.zig");
const catalogue = @import("../launcher/catalogue.zig");

const entrymod = @import("../../lib/desktop/entry.zig");
const trashmod = @import("../../lib/fs/trash.zig");
const launching = @import("../../services/launch.zig");
const programs = @import("../../services/programs.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const windowsmod = @import("windows.zig");
const filesmod = @import("../files/files.zig");

const settle_ms = 400;

extern "c" fn yudae_xdg_type(path: [*:0]const u8, out: [*]u8, len: usize) c_int;
extern "c" fn yudae_xdg_handlers(mime: [*:0]const u8, out: [*]u8, len: usize) c_int;
extern "c" fn yudae_xdg_set_default(mime: [*:0]const u8, id: [*:0]const u8) c_int;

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
	cache: json.Cache = .{},
	entries: std.ArrayListUnmanaged(Entry) = .empty,
	changed_ctx: ?*anyopaque = null,
	changed: ?*const fn (*anyopaque, bool) void = null,
	launch: ?Launch = null,
	windows: ?*windowsmod.Windows = null,
	files: ?*filesmod.Files = null,
	@"error": []u8 = &.{},

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Apps {
		const self = try allocator.create(Apps);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
		};

		return self;
	}

	pub const commands = [_]catalog.Command(Apps){
		.{ .spec = .{ .name = "open", .summary = "Launch an app by exact name, id or best match", .args = &.{catalog.s("open")}, .safety = .safe }, .run = cmdOpen },
	};

	pub const calls = [_]catalog.Call(Apps){
		.{ .spec = .{ .name = "launch", .summary = "Open a file, folder, address or app, and report whether a window appeared", .args = &.{ catalog.opt(catalog.s("target")), catalog.opt(catalog.s("app")), catalog.opt(catalog.s("action")), catalog.opt(catalog.b("exact")) }, .safety = .safe }, .run = callLaunch },
		.{ .spec = .{ .name = "handlers", .summary = "List the apps that open a file, address or type, the default first", .args = &.{ catalog.opt(catalog.s("target")), catalog.opt(catalog.s("type")) }, .safety = .safe, .reads = true }, .run = callHandlers },
		.{ .spec = .{ .name = "compose", .summary = "Open an email draft for the user to check and send", .args = &.{ catalog.opt(catalog.s("to")), catalog.opt(catalog.s("cc")), catalog.opt(catalog.s("subject")), catalog.opt(catalog.s("body")), catalog.opt(catalog.a("attach")) }, .safety = .safe }, .run = callCompose },
		.{ .spec = .{ .name = "startup", .summary = "List the apps chosen to start with the session", .args = &.{}, .safety = .safe, .reads = true }, .run = callStartup },
		.{ .spec = .{ .name = "autostart", .summary = "Start an app with the session, or stop doing so", .args = &.{ catalog.s("app"), catalog.b("on") }, .safety = .confirm }, .run = callAutostart },
		.{ .spec = .{ .name = "default", .summary = "Make an app the default for a type", .args = &.{ catalog.s("type"), catalog.s("app") }, .safety = .confirm }, .run = callDefault },
	};

	const Target = struct { path: []const u8 = "", uri: []const u8 = "", mime: []const u8 = "" };

	fn targetOf(self: *Apps, arena: Allocator, text: []const u8) !Target {
		if (std.mem.indexOfScalar(u8, text, 0) != null) return error.BadPath;
		if (schemeOf(text)) |scheme| if (!std.ascii.eqlIgnoreCase(scheme, "file")) {
			return .{ .uri = text, .mime = try std.fmt.allocPrint(arena, "x-scheme-handler/{s}", .{try std.ascii.allocLowerString(arena, scheme)}) };
		};
		var wanted = text;
		if (std.ascii.startsWithIgnoreCase(text, "file://")) {
			const rest = text[7..];
			wanted = try trashmod.unescape(arena, rest[std.mem.indexOfScalar(u8, rest, '/') orelse return error.BadPath ..]);
		} else if (siteLike(text)) return self.targetOf(arena, try std.fmt.allocPrint(arena, "https://{s}", .{text}));
		const files = &(self.files orelse return error.NoFiles).service;
		const path = Io.Dir.cwd().realPathFileAlloc(self.io, try files.resolve(arena, wanted), arena) catch return error.NotFound;
		if (files.hidden(path)) return error.Protected;
		var buffer: [256]u8 = undefined;
		const len = yudae_xdg_type(path.ptr, &buffer, buffer.len);
		return .{ .path = path, .uri = try entrymod.fileUri(arena, path), .mime = if (len > 0) try arena.dupe(u8, buffer[0..@intCast(len)]) else "application/octet-stream" };
	}

	const Handler = struct { id: []const u8, name: []const u8 };

	fn handlers(arena: Allocator, mime: []const u8) !struct { default: []const u8, apps: []const Handler } {
		const buffer = try arena.alloc(u8, 16 * 1024);
		const len = yudae_xdg_handlers(try arena.dupeSentinel(u8, mime, 0), buffer.ptr, buffer.len);
		var out: std.ArrayList(Handler) = .empty;
		var lines = std.mem.splitScalar(u8, buffer[0..@intCast(@max(0, len))], '\n');
		const first = lines.first();
		const default = first[0 .. std.mem.indexOfScalar(u8, first, '\t') orelse 0];
		lines.reset();
		while (lines.next()) |line| {
			const tab = std.mem.indexOfScalar(u8, line, '\t') orelse continue;
			if (tab > 0) try out.append(arena, .{ .id = line[0..tab], .name = line[tab + 1 ..] });
		}
		return .{ .default = default, .apps = out.items };
	}

	fn idOf(self: *Apps, arena: Allocator, name: []const u8) ![]const u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const index = matchApp(arena, self.entries.items, name) orelse return error.NoApp;
		return arena.dupe(u8, self.entries.items[index].id);
	}

	fn exactId(self: *Apps, arena: Allocator, name: []const u8) ![]const u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		return arena.dupe(u8, try exactApp(self.entries.items, name));
	}

	fn callLaunch(self: *Apps, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena = std.heap.ArenaAllocator.init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const windows = self.windows orelse return error.NoWindows;
		const text = std.mem.trim(u8, json.textAt(args, "target"), " \t\r\n");
		const name = std.mem.trim(u8, json.textAt(args, "app"), " \t\r\n");
		if (text.len == 0 and name.len == 0) return error.NothingToOpen;
		const target: Target = if (text.len > 0) try self.targetOf(a, text) else .{};
		const id = if (name.len > 0) if (json.flag(args, "exact")) try self.exactId(a, name) else try self.idOf(a, name) else blk: {
			const default = (try handlers(a, target.mime)).default;
			if (default.len == 0) return error.NoHandler;
			break :blk default;
		};
		const found = try launching.find(self.io, a, try launching.appDirs(self.io, a), id);
		if (found.entry.try_exec.len > 0 and !execmod.runnable(found.entry.try_exec, proc.env(self.io, a, "PATH") orelse "/usr/bin")) return error.NotInstalled;
		const argv = try launching.command(a, found, .{ .action = json.textAt(args, "action"), .path = target.path, .uri = target.uri }, programs.get(self.io, a, .terminal));
		const opened = try windows.open(a, argv);
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{ .app = found.id, .name = found.entry.name, .state = @tagName(opened.state), .window = opened.window, .title = opened.title }, .{})});
	}

	fn callCompose(self: *Apps, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena = std.heap.ArenaAllocator.init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const attach = json.listAt(args, "attach");
		if (attach.len == 0) {
			var map: std.json.ObjectMap = .empty;
			try map.put(a, "target", .{ .string = try mailto(a, args) });
			return self.callLaunch(.{ .object = map }, allocator);
		}
		const mail = (try handlers(a, "x-scheme-handler/mailto")).default;
		if (mail.len == 0) return error.NoHandler;
		for ([_][]const u8{ "thunderbird", "icedove", "evolution", "kmail" }) |known| {
			if (std.ascii.findIgnoreCase(mail, known) != null) break;
		} else return error.CannotAttach;
		var argv: std.ArrayList([]const u8) = .empty;
		try argv.appendSlice(a, &.{ "xdg-email", "--utf8" });
		for ([_][]const u8{ "cc", "subject", "body" }) |key| {
			const text = json.textAt(args, key);
			if (text.len > 0) try argv.appendSlice(a, &.{ try std.fmt.allocPrint(a, "--{s}", .{key}), text });
		}
		for (attach) |item| {
			const target = try self.targetOf(a, json.text(item));
			if (target.path.len == 0) return error.NotFound;
			try argv.appendSlice(a, &.{ "--attach", target.path });
		}
		const to = json.textAt(args, "to");
		if (std.mem.startsWith(u8, to, "-")) return error.BadAddress;
		if (to.len > 0) try argv.append(a, to);
		const opened = try (self.windows orelse return error.NoWindows).open(a, argv.items);
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{ .app = "xdg-email", .name = "Email", .state = @tagName(opened.state), .window = opened.window, .title = opened.title }, .{})});
	}

	fn callStartup(self: *Apps, _: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena = std.heap.ArenaAllocator.init(allocator);
		defer arena.deinit();
		return std.fmt.allocPrint(allocator, "{{\"apps\":{f}}}", .{std.json.fmt(try programs.startup(self.io, arena.allocator()), .{})});
	}

	fn callAutostart(self: *Apps, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena = std.heap.ArenaAllocator.init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const name = json.textAt(args, "app");
		if (json.flag(args, "on")) {
			const found = try launching.find(self.io, a, try launching.appDirs(self.io, a), try self.idOf(a, name));
			try programs.setStartup(self.io, a, found.id, found.path);
		} else {
			const id = for (try programs.startup(self.io, a)) |known| {
				if (std.ascii.eqlIgnoreCase(known, name)) break known;
			} else try self.idOf(a, name);
			try programs.setStartup(self.io, a, id, null);
		}
		return self.callStartup(.null, allocator);
	}

	fn callHandlers(self: *Apps, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena = std.heap.ArenaAllocator.init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const given = json.textAt(args, "type");
		const mime = if (given.len > 0) given else (try self.targetOf(a, json.textAt(args, "target"))).mime;
		const found = try handlers(a, mime);
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{ .type = mime, .default = found.default, .apps = found.apps }, .{})});
	}

	fn callDefault(self: *Apps, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena = std.heap.ArenaAllocator.init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const mime = json.textAt(args, "type");
		if (std.mem.indexOfScalar(u8, mime, '/') == null) return error.BadType;
		const id = try std.fmt.allocPrintSentinel(a, "{s}.desktop", .{try self.idOf(a, json.textAt(args, "app"))}, 0);
		if (yudae_xdg_set_default(try a.dupeSentinel(u8, mime, 0), id) != 0) return error.NotSaved;
		const now = (try handlers(a, mime)).default;
		if (!std.mem.eql(u8, now, id)) return error.Overridden;
		if (programs.roleOf(mime)) |role| {
			const found = try launching.find(self.io, a, try launching.appDirs(self.io, a), id);
			try programs.set(self.io, a, role, try execmod.line(a, found.entry.exec));
			if (hypr.ctl(self.io, self.allocator, &.{"reload"})) |result| result.deinit(self.allocator) else |_| {}
		}
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{ .type = mime, .default = now }, .{})});
	}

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
		if (changed) self.cache.clear(self.allocator);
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

	pub fn onChange(self: *Apps, ctx: *anyopaque, callback: *const fn (*anyopaque, bool) void) void {
		self.changed_ctx = ctx;
		self.changed = callback;
	}

	fn loop(self: *Apps) void {
		self.scan(false);

		var watcher = inotify.Watcher.init() catch {
			while (true) {
				sleep.ms(60_000);
				self.scan(true);
			}
		};

		var watched = self.watchDirs(&watcher);

		while (true) {
			if (watcher.wait(60_000)) {
				watcher.drain();

				while (true) {
					sleep.ms(settle_ms);
					if (!watcher.wait(0)) break;
					watcher.drain();
				}
			} else if (self.watchDirs(&watcher) == watched) continue;

			self.scan(true);
			watched = self.watchDirs(&watcher);
		}
	}

	fn watchDirs(self: *Apps, watcher: *inotify.Watcher) usize {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const dirs = launching.appDirs(self.io, arena.allocator()) catch return 0;
		if (dirs.len > 0) Io.Dir.cwd().createDirPath(self.io, dirs[0]) catch {};

		var count: usize = 0;
		for (dirs) |dir| {
			const z = arena.allocator().dupeSentinel(u8, dir, 0) catch continue;
			watcher.add(z) catch continue;
			count += 1;
		}
		return count;
	}

	fn scan(self: *Apps, rescan: bool) void {
		var found: std.ArrayListUnmanaged(Entry) = .empty;

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const dirs = launching.appDirs(self.io, arena.allocator()) catch return;

		var seen: Ids = .empty;
		defer dropIds(self.allocator, &seen);
		for (dirs) |dir| self.scanDir(dir, &found, &seen, 0);

		self.mutex.lockUncancelable(self.io);
		for (self.entries.items) |entry| self.freeEntry(entry);
		self.entries.deinit(self.allocator);
		self.entries = found;
		self.cache.clear(self.allocator);
		self.mutex.unlock(self.io);

		self.hub.publish();
		if (self.changed) |callback| callback(self.changed_ctx.?, rescan);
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

	fn scanDir(self: *Apps, path: []const u8, out: *std.ArrayListUnmanaged(Entry), seen: *Ids, depth: usize) void {
		var dir = std.Io.Dir.cwd().openDir(self.io, path, .{ .iterate = true }) catch return;
		defer dir.close(self.io);

		var it = dir.iterate();

		while (it.next(self.io) catch null) |item| {
			const child = std.fmt.allocPrint(self.allocator, "{s}/{s}", .{ path, item.name }) catch continue;
			defer self.allocator.free(child);

			if (item.kind == .directory) {
				if (depth < 5) self.scanDir(child, out, seen, depth + 1);
				continue;
			}

			if (item.kind != .file and item.kind != .sym_link) continue;
			if (!std.mem.endsWith(u8, item.name, ".desktop")) continue;

			const id = item.name[0 .. item.name.len - ".desktop".len];
			if (seen.contains(id)) continue;
			seen.put(self.allocator, self.allocator.dupe(u8, id) catch continue, {}) catch continue;
			if (self.parseEntry(child, item.name)) |entry| out.append(self.allocator, entry) catch self.freeEntry(entry);
		}
	}

	fn parseEntry(self: *Apps, path: []const u8, file_name: []const u8) ?Entry {
		const body = proc.readFile(self.io, self.allocator, path) catch return null;
		defer self.allocator.free(body);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const entry = entrymod.parse(arena.allocator(), body, launching.locale(self.io, arena.allocator())) catch return null;
		if (!entry.shown()) return null;

		const dot = std.mem.lastIndexOfScalar(u8, file_name, '.') orelse file_name.len;

		const command = execmod.line(self.allocator, entry.exec) catch return null;

		return .{
			.id = self.allocator.dupe(u8, file_name[0..dot]) catch return null,
			.name = self.allocator.dupe(u8, entry.name) catch return null,
			.icon = self.allocator.dupe(u8, entry.icon) catch return null,
			.exec = self.allocator.dupe(u8, command) catch return null,
			.command = command,
			.terminal = entry.terminal,
			.wmclass = self.allocator.dupe(u8, entry.wmclass) catch &.{},
			.comment = self.allocator.dupe(u8, entry.comment) catch &.{},
		};
	}

	pub fn render(self: *Apps, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		try self.cache.render(self, writer, encode);
	}

	fn encode(self: *Apps, writer: *Writer) !void {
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

fn exactApp(entries: []const Entry, name: []const u8) ![]const u8 {
	var found: ?[]const u8 = null;
	for (entries) |entry| {
		if (catalogue.isIgnored(entry.id) or catalogue.isDropped(entry.id)) continue;
		if (!eqlTrimmedIgnoreCase(entry.id, name) and !eqlTrimmedIgnoreCase(entry.name, name) and !eqlTrimmedIgnoreCase(entry.wmclass, name) and !eqlTrimmedIgnoreCase(catalogue.nameAlias(entry.id, entry.name), name)) continue;
		if (found != null) return error.NoApp;
		found = entry.id;
	}
	return found orelse error.NoApp;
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

const Ids = std.StringHashMapUnmanaged(void);

fn dropIds(allocator: Allocator, ids: *Ids) void {
	var keys = ids.keyIterator();
	while (keys.next()) |key| allocator.free(key.*);
	ids.deinit(allocator);
}

fn schemeOf(target: []const u8) ?[]const u8 {
	const colon = std.mem.indexOfScalar(u8, target, ':') orelse return null;
	if (colon < 2 or !std.ascii.isAlphabetic(target[0])) return null;
	for (target[0..colon]) |byte| if (!std.ascii.isAlphanumeric(byte) and std.mem.indexOfScalar(u8, "+-.", byte) == null) return null;
	return target[0..colon];
}

fn mailto(arena: Allocator, args: json.Value) ![]const u8 {
	var out: std.Io.Writer.Allocating = .init(arena);
	try out.writer.writeAll("mailto:");
	try entrymod.percent(&out.writer, json.textAt(args, "to"), "-_.~@,");
	var mark: u8 = '?';
	for ([_][]const u8{ "cc", "subject", "body" }) |key| {
		const text = json.textAt(args, key);
		if (text.len == 0) continue;
		try out.writer.print("{c}{s}=", .{ mark, key });
		try entrymod.percent(&out.writer, try std.mem.replaceOwned(u8, arena, text, "\n", "\r\n"), "-_.~");
		mark = '&';
	}
	return out.written();
}

test "a draft keeps its text apart from its fields" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const args = try json.parse(arena.allocator(), "{\"to\":\"a@b.c?bcc=x@y.z\",\"subject\":\"1 & 2\",\"body\":\"a\\nb\"}");
	try std.testing.expectEqualStrings("mailto:a@b.c%3Fbcc%3Dx@y.z?subject=1%20%26%202&body=a%0D%0Ab", try mailto(arena.allocator(), args.value));
}

fn siteLike(target: []const u8) bool {
	const host = target[0 .. std.mem.indexOfAny(u8, target, "/?#") orelse target.len];
	const dot = std.mem.lastIndexOfScalar(u8, host, '.') orelse return false;
	if (dot == 0 or host.len - dot < 3) return false;
	for (host[dot + 1 ..]) |byte| if (!std.ascii.isAlphabetic(byte)) return false;
	return std.mem.indexOfAny(u8, target, " \t\\") == null;
}

test "targets split into schemes, sites and paths" {
	try std.testing.expectEqualStrings("mailto", schemeOf("mailto:a@b.c").?);
	try std.testing.expect(schemeOf("/a:b") == null and schemeOf("c:x") == null and schemeOf("a b:c") == null);
	try std.testing.expect(siteLike("github.com/x?y") and !siteLike("notes") and !siteLike(".hidden") and !siteLike("a b.com"));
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
		self.cache.clear(self.allocator);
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

	var seen: Ids = .empty;
	defer dropIds(std.testing.allocator, &seen);
	self.scanDir(buffer[0..len], &out, &seen, 0);

	try std.testing.expectEqual(@as(usize, 2), out.items.len);

	var ids: [2][]const u8 = undefined;
	for (out.items, 0..) |entry, index| ids[index] = entry.id;

	sortmod.stable([]const u8, &ids, {}, struct {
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
	defer hub.deinit();

	const self = try Apps.create(allocator, io, &hub);
	defer {
		for (self.entries.items) |entry| self.freeEntry(entry);
		self.entries.deinit(allocator);
		if (self.@"error".len > 0) allocator.free(self.@"error");
		self.cache.clear(self.allocator);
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

	try std.testing.expectEqualStrings("firefox", try exactApp(self.entries.items, "mozilla firefox"));
	for ([_][]const u8{ "fire", "vi", "" }) |name| try std.testing.expectError(error.NoApp, exactApp(self.entries.items, name));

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
