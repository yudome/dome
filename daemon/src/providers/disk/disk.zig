const std = @import("std");
const jobs = @import("../../services/jobs.zig");
const linux = std.os.linux;
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const proc = @import("../../lib/sys/proc.zig");
const paths = @import("../../lib/sys/paths.zig");
const fmt = @import("../../lib/text/fmt.zig");
const exec = @import("../../lib/sys/exec.zig");
const guardmod = @import("../../lib/fs/guard.zig");
const scanner = @import("../../lib/fs/scanner.zig");
const cache = @import("../../lib/fs/cache.zig");
const packages = @import("packages.zig");
const caches = @import("caches.zig");
const fsd = @import("helper.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const Status = enum { idle, scanning, ready, failed };

/// The last package or cache list the shell loaded, kept so search and sort never re-run pacman or du.
const List = struct {
	arena: ?std.heap.ArenaAllocator = null,
	rows: []const ListRow = &.{},
};

const ListRow = struct {
	key: []const u8,
	name: []const u8,
	detail: []const u8,
	size: u64,
	sizeText: []const u8,
	raw: json.Value,
};

const Tab = enum(u1) { packages, caches };

pub const Disk = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	state: Status = .idle,
	error_text: []u8 = &.{},
	cache_path: []u8 = &.{},
	marks_path: []u8 = &.{},
	cache: ?cache.Cache = null,
	root: []u8 = &.{},
	focus: []u8 = &.{},
	marks: std.ArrayList([]u8) = .empty,
	removed_paths: std.ArrayList([]u8) = .empty,
	scanning_root: []u8 = &.{},
	live_path: []u8 = &.{},
	live_at: i64 = 0,
	live_entries: std.ArrayList(LiveEntry) = .empty,
	watching: bool = false,
	job: jobs.Job = .{},
	lists: [2]List = .{ .{}, .{} },

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Disk {
		const self = try allocator.create(Disk);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.scratch = std.heap.ArenaAllocator.init(allocator),
		};

		self.cache_path = try std.fmt.allocPrint(allocator, "{s}/disk.bin", .{paths.cacheDir(io, allocator)});
		self.marks_path = try allocator.dupe(u8, paths.stateFile(io, allocator, "marks"));
		self.root = try allocator.dupe(u8, "/");
		self.focus = try allocator.dupe(u8, "/");

		self.loadMarks();
		self.loadCache();

		return self;
	}

	pub const calls = [_]catalog.Call(Disk){
		.{ .spec = .{ .name = "scan", .summary = "Start a full disk scan through the root helper", .args = &.{catalog.s("path")}, .safety = .safe }, .run = CallHandler("scan").run },
		.{ .spec = .{ .name = "view", .summary = "Focus a folder in the disk view", .args = &.{catalog.s("path")}, .safety = .safe }, .run = CallHandler("view").run },
		.{ .spec = .{ .name = "search", .summary = "Search the loaded disk cache", .args = &.{catalog.s("query")}, .safety = .safe }, .run = CallHandler("search").run },
		.{ .spec = .{ .name = "stat", .summary = "Stat a path in the disk view", .args = &.{catalog.s("path")}, .safety = .safe }, .run = CallHandler("stat").run },
		.{ .spec = .{ .name = "mark", .summary = "Mark a path in the disk view", .args = &.{catalog.s("path")}, .safety = .safe }, .run = CallHandler("mark").run },
		.{ .spec = .{ .name = "unmark", .summary = "Remove a disk view mark", .args = &.{catalog.s("path")}, .safety = .safe }, .run = CallHandler("unmark").run },
		.{ .spec = .{ .name = "trash", .summary = "Move a path to the trash", .args = &.{catalog.s("path")}, .safety = .confirm }, .run = CallHandler("trash").run },
		.{ .spec = .{ .name = "delete", .summary = "Delete a path permanently", .args = &.{catalog.s("path")}, .safety = .confirm }, .run = CallHandler("delete").run },
		.{ .spec = .{ .name = "remove", .summary = "Delete a path permanently", .args = &.{catalog.s("path")}, .safety = .confirm }, .run = CallHandler("remove").run },
		.{ .spec = .{ .name = "move", .summary = "Move a file or folder", .args = &.{ catalog.s("from"), catalog.s("to") }, .safety = .confirm }, .run = CallHandler("move").run },
		.{ .spec = .{ .name = "rename", .summary = "Rename a file or folder", .args = &.{ catalog.s("from"), catalog.s("to") }, .safety = .confirm }, .run = CallHandler("rename").run },
		.{ .spec = .{ .name = "copy", .summary = "Copy a file or folder", .args = &.{ catalog.s("from"), catalog.s("to") }, .safety = .confirm }, .run = CallHandler("copy").run },
		.{ .spec = .{ .name = "packages", .summary = "List installed packages", .args = &.{}, .safety = .safe }, .run = CallHandler("packages").run },
		.{ .spec = .{ .name = "uninstall", .summary = "Uninstall packages after confirmation", .args = &.{ catalog.a("names"), catalog.b("confirm") }, .safety = .confirm }, .run = CallHandler("uninstall").run },
		.{ .spec = .{ .name = "clean-packages", .summary = "Uninstall orphan packages after confirmation", .args = &.{catalog.b("confirm")}, .safety = .confirm }, .run = CallHandler("clean-packages").run },
		.{ .spec = .{ .name = "caches", .summary = "List cleanable caches", .args = &.{}, .safety = .safe }, .run = CallHandler("caches").run },
		.{ .spec = .{ .name = "rows", .summary = "Filter and sort the last loaded package or cache list", .args = &.{ catalog.e("tab", &.{ "packages", "caches" }), catalog.s("query"), catalog.e("sortKey", &.{ "name", "size" }), catalog.b("desc") }, .safety = .safe }, .run = CallHandler("rows").run },
		.{ .spec = .{ .name = "clean", .summary = "Clean a cache after confirmation", .args = &.{ catalog.s("id"), catalog.b("confirm") }, .safety = .confirm }, .run = CallHandler("clean").run },
		.{ .spec = .{ .name = "cleanSelection", .summary = "Delete, clean and uninstall selected items", .args = &.{ catalog.a("paths"), catalog.a("caches"), catalog.a("packages") }, .safety = .confirm }, .run = CallHandler("cleanSelection").run },
		.{ .spec = .{ .name = "watch", .summary = "Watch a folder for changes", .args = &.{ catalog.s("path"), catalog.ir("seconds", 1, 60) }, .safety = .safe }, .run = CallHandler("watch").run },
		.{ .spec = .{ .name = "app", .summary = "Open the disk usage app", .args = &.{}, .safety = .safe }, .run = CallHandler("app").run },
	};

	pub fn provider(self: *Disk) hubmod.Provider {
		return hubmod.Provider.of(Disk, "disk", self);
	}

	fn CallHandler(comptime method: []const u8) type {
		return struct {
			fn run(self: *Disk, args: json.Value, allocator: Allocator) anyerror![]u8 {
				return self.callVerb(method, args, allocator);
			}
		};
	}


	fn loadCache(self: *Disk) void {
		if (self.cache) |*old| old.deinit();
		self.cache = cache.load(self.io, self.allocator, self.cache_path) catch null;

		if (self.cache) |*loaded| {
			self.state = .ready;
			const root = loaded.root();
			if (self.root.len > 0) self.allocator.free(self.root);
			self.root = self.allocator.dupe(u8, root) catch &.{};
			if (self.focus.len > 0) self.allocator.free(self.focus);
			self.focus = self.allocator.dupe(u8, root) catch &.{};
		}
	}

	fn loadMarks(self: *Disk) void {
		const body = proc.readFile(self.io, self.allocator, self.marks_path) catch return;
		defer self.allocator.free(body);

		var lines = std.mem.splitScalar(u8, body, '\n');
		while (lines.next()) |line| {
			const path = std.mem.trim(u8, line, " \t\r");
			if (path.len == 0) continue;
			const kept = self.allocator.dupe(u8, path) catch continue;
			self.marks.append(self.allocator, kept) catch {
				self.allocator.free(kept);
			};
		}
	}

	fn saveMarks(self: *Disk) void {
		var out: std.Io.Writer.Allocating = .init(self.allocator);
		defer out.deinit();

		for (self.marks.items) |saved| {
			out.writer.writeAll(saved) catch continue;
			out.writer.writeAll("\n") catch continue;
		}

		proc.writeFileAtomic(self.io, self.allocator, self.marks_path, out.written()) catch {};
	}

	pub fn call(self: *Disk, method: []const u8, args: json.Value, alloc: Allocator) anyerror![]u8 {
		return catalog.dispatchCall(Disk, self, Disk.calls, method, args, alloc);
	}

	fn callVerb(self: *Disk, method: []const u8, args: json.Value, alloc: Allocator) anyerror![]u8 {
		if (std.mem.eql(u8, method, "scan")) return self.scan(args, alloc);
		if (std.mem.eql(u8, method, "view")) return self.setView(args, alloc);
		if (std.mem.eql(u8, method, "search")) return self.search(args, alloc);
		if (std.mem.eql(u8, method, "stat")) return self.stat(args, alloc);
		if (std.mem.eql(u8, method, "mark")) return self.mark(args, alloc, true);
		if (std.mem.eql(u8, method, "unmark")) return self.mark(args, alloc, false);
		if (std.mem.eql(u8, method, "trash")) return self.trash(args, alloc);
		if (std.mem.eql(u8, method, "delete") or std.mem.eql(u8, method, "remove")) return self.delete(args, alloc);
		if (std.mem.eql(u8, method, "move")) return self.move(args, alloc, false);
		if (std.mem.eql(u8, method, "rename")) return self.move(args, alloc, true);
		if (std.mem.eql(u8, method, "copy")) return self.copy(args, alloc);
		if (std.mem.eql(u8, method, "packages")) return self.listPackages(args, alloc);
		if (std.mem.eql(u8, method, "uninstall")) return self.uninstall(args, alloc);
		if (std.mem.eql(u8, method, "clean-packages")) return packages.clean(self.io, alloc, args, helperAvailable(self.io));
		if (std.mem.eql(u8, method, "caches")) return self.listCaches(args, alloc);
		if (std.mem.eql(u8, method, "rows")) return self.listView(args, alloc);
		if (std.mem.eql(u8, method, "clean")) return self.clean(args, alloc);
		if (std.mem.eql(u8, method, "cleanSelection")) return self.cleanSelection(args, alloc);
		if (std.mem.eql(u8, method, "watch")) return self.startWatch(args, alloc);
		if (std.mem.eql(u8, method, "app")) return self.openApp(alloc);
		return error.UnknownMethod;
	}

	fn scan(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		const requested = json.textAt(args, "path");
		const root = if (requested.len > 0) requested else "/";

		self.mutex.lockUncancelable(self.io);

		if (self.state == .scanning) {
			self.mutex.unlock(self.io);
			return error.ScanRunning;
		}

		if (!helperAvailable(self.io)) {
			self.state = .failed;
			self.setError("root required: yudae-fsd is not installed");
			self.mutex.unlock(self.io);
			self.hub.publish();
			return error.RootRequired;
		}

		if (self.scanning_root.len > 0) self.allocator.free(self.scanning_root);
		self.scanning_root = try self.allocator.dupe(u8, root);
		self.state = .scanning;
		self.setError("");

		const thread = std.Thread.spawn(.{}, scanThread, .{ self, self.scanning_root }) catch |err| {
			self.state = .failed;
			self.setError(@errorName(err));
			self.mutex.unlock(self.io);
			return error.SpawnFailed;
		};
		thread.detach();
		self.mutex.unlock(self.io);
		self.hub.publish();

		return std.fmt.allocPrint(alloc, "{{\"ok\":true,\"root\":{f},\"status\":\"scanning\"}}", .{std.json.fmt(root, .{})});
	}

	fn scanThread(self: *Disk, root: []const u8) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const allocator = arena.allocator();

		var failure: ?[]const u8 = null;
		var finished: ?cache.Cache = null;

		finished = self.scanViaHelper(allocator, root) catch |err| blk: {
			failure = errorText(err);
			break :blk null;
		};

		self.mutex.lockUncancelable(self.io);

		if (finished) |loaded| {
			self.clearLive();
			self.clearRemoved();
			if (self.cache) |*old| old.deinit();
			self.cache = loaded;
			self.state = .ready;
			self.setError("");

			if (self.root.len > 0) self.allocator.free(self.root);
			self.root = self.allocator.dupe(u8, root) catch &.{};
			if (self.focus.len > 0) self.allocator.free(self.focus);
			self.focus = self.allocator.dupe(u8, root) catch &.{};
		} else {
			self.state = .failed;
			self.setError(failure orelse "scan failed");
		}

		if (self.scanning_root.len > 0) {
			self.allocator.free(self.scanning_root);
			self.scanning_root = &.{};
		}
		self.mutex.unlock(self.io);
		self.hub.publish();
	}

	fn scanViaHelper(self: *Disk, allocator: Allocator, root: []const u8) !cache.Cache {
		const request = try std.fmt.allocPrint(allocator, "{{\"action\":\"scan\",\"root\":{f}}}", .{std.json.fmt(root, .{})});
		defer allocator.free(request);

		var reply = try fsd.request(allocator, request);
		defer reply.deinit();

		const remote = json.textAt(reply.value, "path");
		if (remote.len == 0) return error.NoReply;
		defer deleteAbsolute(allocator, remote);

		var helper_file = try std.Io.Dir.cwd().openFile(self.io, remote, .{});
		defer helper_file.close(self.io);

		const helper_stat = try helper_file.stat(self.io);
		const body = try allocator.alloc(u8, @intCast(helper_stat.size));
		_ = try helper_file.readPositionalAll(self.io, body, 0);

		var temp_buffer: [4096]u8 = undefined;
		const temp = try std.fmt.bufPrint(&temp_buffer, "{s}.tmp.{d}", .{ self.cache_path, linux.getpid() });

		if (std.fs.path.dirname(self.cache_path)) |dir| try std.Io.Dir.cwd().createDirPath(self.io, dir);
		var temp_file = try std.Io.Dir.cwd().createFile(self.io, temp, .{ .truncate = true, .permissions = @enumFromInt(0o600) });
		temp_file.writeStreamingAll(self.io, body) catch {
			temp_file.close(self.io);
			return error.WriteFailed;
		};
		temp_file.close(self.io);
		try std.Io.Dir.cwd().rename(temp, std.Io.Dir.cwd(), self.cache_path, self.io);

		return cache.load(self.io, allocator, self.cache_path);
	}

	fn setError(self: *Disk, text: []const u8) void {
		if (self.error_text.len > 0) self.allocator.free(self.error_text);
		self.error_text = self.allocator.dupe(u8, text) catch &.{};
	}

	fn setView(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		const path = json.textAt(args, "path");

		self.mutex.lockUncancelable(self.io);
		errdefer self.mutex.unlock(self.io);

		if (self.cache == null) return error.NoCache;
		const target = if (path.len > 0) path else self.cache.?.root();
		if (self.cache.?.find(target) == null) return error.NoPath;

		if (self.focus.len > 0) self.allocator.free(self.focus);
		self.focus = try self.allocator.dupe(u8, target);
		self.mutex.unlock(self.io);
		self.hub.publish();

		return std.fmt.allocPrint(alloc, "{{\"ok\":true,\"path\":{f}}}", .{std.json.fmt(target, .{})});
	}

	fn search(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		const query = json.textAt(args, "query");
		if (query.len == 0) return alloc.dupe(u8, "{\"ok\":true,\"results\":[]}");

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const loaded = self.cache orelse return error.NoCache;

		var matches: std.ArrayList(usize) = .empty;
		defer matches.deinit(alloc);

		for (loaded.nodes, 0..) |_, index| {
			const name = loaded.nameOf(@intCast(index));
			if (index == 0) continue;
			if (!containsIgnoreCase(name, query)) continue;
			if (self.isRemoved(try self.pathOf(alloc, loaded, @intCast(index)))) continue;
			if (matches.items.len >= 200) break;
			try matches.append(alloc, index);
		}

		std.mem.sort(usize, matches.items, loaded, bySize);

		var out: std.Io.Writer.Allocating = .init(alloc);
		try out.writer.writeAll("{\"ok\":true,\"results\":[");
		for (matches.items, 0..) |index, position| {
			if (position > 0) try out.writer.writeAll(",");
			const node = loaded.nodes[index];
			const path = try self.pathOf(alloc, loaded, @intCast(index));
			try out.writer.writeAll("{\"name\":");
			try json.encodeText(&out.writer, loaded.nameOf(@intCast(index)));
			try out.writer.writeAll(",\"path\":");
			try json.encodeText(&out.writer, path);
			try out.writer.print(",\"size\":{d},\"kind\":\"{s}\"}}", .{ node.size, kindName(node.kind) });
		}
		try out.writer.writeAll("]}");
		return out.written();
	}

	fn stat(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		const path = json.textAt(args, "path");
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const loaded = self.cache orelse return error.NoCache;

		const index = loaded.find(path) orelse return error.NoPath;
		const node = loaded.nodes[index];
		const full = try self.pathOf(alloc, loaded, index);
		if (self.isRemoved(full)) return error.NoPath;

		var out: std.Io.Writer.Allocating = .init(alloc);
		try out.writer.print("{{\"ok\":true,\"path\":{f},\"size\":{d},\"kind\":\"{s}\",\"mtime\":{d},\"children\":{d}}}", .{
			std.json.fmt(full, .{}),
			node.size,
			kindName(node.kind),
			node.mtime,
			childCount(loaded, index),
		});
		return out.written();
	}

	fn mark(self: *Disk, args: json.Value, alloc: Allocator, add: bool) ![]u8 {
		const path = json.textAt(args, "path");
		if (path.len == 0) return error.NoPath;

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		var index: usize = 0;
		while (index < self.marks.items.len) : (index += 1) {
			if (!std.mem.eql(u8, self.marks.items[index], path)) continue;
			if (!add) self.allocator.free(self.marks.swapRemove(index));
			self.saveMarks();
			return alloc.dupe(u8, "{\"ok\":true}");
		}

		if (add) {
			try self.marks.append(self.allocator, try self.allocator.dupe(u8, path));
			self.saveMarks();
		}

		return alloc.dupe(u8, "{\"ok\":true}");
	}

	fn trash(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		const path = json.textAt(args, "path");
		if (path.len == 0) return error.NoPath;

		const home = proc.home(self.io, self.allocator);
		const trash_dir = try std.fmt.allocPrint(alloc, "{s}/.local/share/Trash", .{home});
		const files = try std.fmt.allocPrint(alloc, "{s}/files", .{trash_dir});
		const info = try std.fmt.allocPrint(alloc, "{s}/info", .{trash_dir});

		try std.Io.Dir.cwd().createDirPath(self.io, files);
		try std.Io.Dir.cwd().createDirPath(self.io, info);

		const base = std.fs.path.basename(path);
		var stamp: usize = 0;
		var destination: []const u8 = undefined;
		var info_path: []const u8 = undefined;

		while (stamp < 1000) : (stamp += 1) {
			const name = if (stamp == 0) base else try std.fmt.allocPrint(alloc, "{s}.{d}", .{ base, stamp });
			destination = try std.fmt.allocPrint(alloc, "{s}/{s}", .{ files, name });
			info_path = try std.fmt.allocPrint(alloc, "{s}/{s}.trashinfo", .{ info, name });
			if (!proc.exists(self.io, destination)) break;
		}

		try std.Io.Dir.cwd().rename(path, std.Io.Dir.cwd(), destination, self.io);

		var out: std.Io.Writer.Allocating = .init(alloc);
		try out.writer.print("[Trash Info]\nPath={s}\nDeletionDate={d}\n", .{ path, @divTrunc(fmt.nowMs(self.io), 1000) });
		try proc.writeFileAtomic(self.io, alloc, info_path, out.written());
		self.markRemoved(path);
		self.hub.publish();

		return std.fmt.allocPrint(alloc, "{{\"ok\":true,\"path\":{f}}}", .{std.json.fmt(destination, .{})});
	}

	fn delete(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		const path = json.textAt(args, "path");
		if (path.len == 0) return error.NoPath;

		var guard = try guardmod.Guard.init(self.allocator, self.io, &.{});
		defer guard.deinit(self.allocator);

		const root = if (self.root.len > 0) self.root else "/";
		guardmod.removeTree(path, &guard, root) catch |err| switch (err) {
			error.Denied, error.RemoveFailed => {
				if (!helperAvailable(self.io)) return error.Denied;
				try self.helperRemove(alloc, path, root);
			},
			else => return err,
		};

		self.markRemoved(path);
		self.hub.publish();
		return std.fmt.allocPrint(alloc, "{{\"ok\":true,\"path\":{f}}}", .{std.json.fmt(path, .{})});
	}

	fn helperRemove(self: *Disk, alloc: Allocator, path: []const u8, root: []const u8) !void {
		_ = self;
		var out: std.Io.Writer.Allocating = .init(alloc);
		try out.writer.writeAll("{\"action\":\"remove\",\"path\":");
		try json.encodeText(&out.writer, path);
		try out.writer.writeAll(",\"root\":");
		try json.encodeText(&out.writer, root);
		try out.writer.writeAll("}");

		var reply = try fsd.request(alloc, out.written());
		reply.deinit();
	}

	fn helperMove(self: *Disk, alloc: Allocator, from: []const u8, to: []const u8) !void {
		_ = self;
		var out: std.Io.Writer.Allocating = .init(alloc);
		try out.writer.writeAll("{\"action\":\"move\",\"from\":");
		try json.encodeText(&out.writer, from);
		try out.writer.writeAll(",\"to\":");
		try json.encodeText(&out.writer, to);
		try out.writer.writeAll("}");

		var reply = try fsd.request(alloc, out.written());
		reply.deinit();
	}

	fn move(self: *Disk, args: json.Value, alloc: Allocator, rename: bool) ![]u8 {
		const from = json.textAt(args, "from");
		const to = json.textAt(args, "to");
		if (from.len == 0 or to.len == 0) return error.NoPath;
		_ = rename;

		std.Io.Dir.cwd().rename(from, std.Io.Dir.cwd(), to, self.io) catch |err| {
			if (!helperAvailable(self.io)) return err;
			try self.helperMove(alloc, from, to);
		};
		return std.fmt.allocPrint(alloc, "{{\"ok\":true,\"from\":{f},\"to\":{f}}}", .{ std.json.fmt(from, .{}), std.json.fmt(to, .{}) });
	}

	fn copy(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		const from = json.textAt(args, "from");
		const to = json.textAt(args, "to");
		if (from.len == 0 or to.len == 0) return error.NoPath;

		try copyPath(self.io, self.allocator, from, to);
		return std.fmt.allocPrint(alloc, "{{\"ok\":true,\"from\":{f},\"to\":{f}}}", .{ std.json.fmt(from, .{}), std.json.fmt(to, .{}) });
	}

	fn listPackages(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		_ = args;
		const body = try packages.render(self.io, alloc);
		self.keepList(.packages, body);
		return body;
	}

	fn uninstall(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		return packages.uninstall(self.io, alloc, args, helperAvailable(self.io));
	}

	fn listCaches(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		_ = args;
		const body = try caches.render(self.io, alloc);
		self.keepList(.caches, body);
		return body;
	}

	fn keepList(self: *Disk, tab: Tab, body: []const u8) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		const rows = listRows(arena.allocator(), tab, body) catch {
			arena.deinit();
			return;
		};
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const slot = &self.lists[@intFromEnum(tab)];
		if (slot.arena) |*old| old.deinit();
		slot.* = .{ .arena = arena, .rows = rows };
	}

	/// `{tab, query, sortKey: "name"|"size", desc}` over the last loaded list.
	fn listView(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		const tab = std.meta.stringToEnum(Tab, json.textAt(args, "tab")) orelse return error.UnknownTab;
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const rows = try viewRows(alloc, self.lists[@intFromEnum(tab)].rows, json.textAt(args, "query"), std.mem.eql(u8, json.textAt(args, "sortKey"), "name"), json.flag(args, "desc"));
		return std.fmt.allocPrint(alloc, "{f}", .{std.json.fmt(.{ .items = rows }, .{})});
	}

	fn clean(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		return caches.clean(self.io, alloc, args, helperAvailable(self.io));
	}

	/// `{paths: [..], caches: [{id, label}], packages: [..]}`: deletes, cleans and uninstalls in turn,
	/// publishing `job` progress after every step.
	fn cleanSelection(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		const body = try std.fmt.allocPrint(self.allocator, "{f}", .{std.json.fmt(args, .{})});
		errdefer self.allocator.free(body);
		const total = json.listAt(args, "paths").len + json.listAt(args, "caches").len + @intFromBool(json.listAt(args, "packages").len > 0);
		if (total == 0) return alloc.dupe(u8, "{\"ok\":true}");

		if (!self.job.begin(self.io, total)) return error.Busy;
		self.hub.publish();

		const thread = std.Thread.spawn(.{}, runClean, .{ self, body }) catch |err| {
			self.job.finish(self.io);
			return err;
		};
		thread.detach();
		return alloc.dupe(u8, "{\"ok\":true}");
	}

	fn runClean(self: *Disk, body: []u8) void {
		defer self.allocator.free(body);
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const args = (json.parse(a, body) catch return self.finishClean()).value;

		for (json.listAt(args, "paths")) |item| {
			const path = json.text(item);
			var one: std.json.ObjectMap = .empty;
			one.put(a, "path", .{ .string = path }) catch continue;
			self.cleanStep(std.fs.path.basename(path), self.delete(.{ .object = one }, a));
		}
		for (json.listAt(args, "caches")) |item| {
			var one: std.json.ObjectMap = .empty;
			one.put(a, "id", .{ .string = json.textAt(item, "id") }) catch continue;
			one.put(a, "confirm", .{ .bool = true }) catch continue;
			const label = json.textAt(item, "label");
			self.cleanStep(if (label.len > 0) label else json.textAt(item, "id"), self.clean(.{ .object = one }, a));
		}
		const names = json.field(args, "packages");
		if (names != null and json.list(names.?).len > 0) {
			var one: std.json.ObjectMap = .empty;
			one.put(a, "names", names.?) catch {};
			one.put(a, "confirm", .{ .bool = true }) catch {};
			self.cleanStep("Packages", self.uninstall(.{ .object = one }, a));
		}
		self.finishClean();
	}

	fn cleanStep(self: *Disk, label: []const u8, result: anyerror![]u8) void {
		const ok = if (result) |reply| std.mem.indexOf(u8, reply, "\"ok\":false") == null and std.mem.indexOf(u8, reply, "\"error\":\"") == null else |_| false;
		self.job.step(self.io, self.allocator, label, ok);
		self.hub.publish();
	}

	fn finishClean(self: *Disk) void {
		self.job.finish(self.io);
		self.hub.publish();
	}

	fn startWatch(self: *Disk, args: json.Value, alloc: Allocator) ![]u8 {
		if (!helperAvailable(self.io)) return error.HelperUnavailable;

		const path = if (json.textAt(args, "path").len > 0) json.textAt(args, "path") else self.focus;
		const seconds: i64 = @min(@max(json.integer(json.field(args, "seconds")), 1), 60);

		self.mutex.lockUncancelable(self.io);
		if (self.watching) {
			self.mutex.unlock(self.io);
			return error.WatchRunning;
		}
		self.watching = true;
		self.clearLive();
		if (self.live_path.len > 0) self.allocator.free(self.live_path);
		self.live_path = try self.allocator.dupe(u8, path);
		self.mutex.unlock(self.io);

		const thread = std.Thread.spawn(.{}, watchThread, .{ self, self.live_path, seconds }) catch {
			self.mutex.lockUncancelable(self.io);
			self.watching = false;
			self.mutex.unlock(self.io);
			return error.SpawnFailed;
		};
		thread.detach();

		return std.fmt.allocPrint(alloc, "{{\"ok\":true,\"path\":{f},\"seconds\":{d}}}", .{ std.json.fmt(path, .{}), seconds });
	}

	fn watchThread(self: *Disk, path: []const u8, seconds: i64) void {
		defer {
			self.mutex.lockUncancelable(self.io);
			self.watching = false;
			self.mutex.unlock(self.io);
			self.hub.publish();
		}

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const allocator = arena.allocator();

		var request: std.Io.Writer.Allocating = .init(allocator);
		request.writer.writeAll("{\"action\":\"watch\",\"path\":") catch return;
		json.encodeText(&request.writer, path) catch return;
		request.writer.print(",\"seconds\":{d}}}", .{seconds}) catch return;

		var reply = fsd.request(allocator, request.written()) catch return;
		defer reply.deinit();

		self.mutex.lockUncancelable(self.io);
		self.clearLive();
		self.live_at = fmt.nowMs(self.io);
		for (json.listAt(reply.value, "names")) |item| {
			const name = json.text(item);
			if (name.len == 0 or name.len > 255) continue;
			const entry = liveEntry(self.io, self.allocator, path, name) catch continue;
			self.live_entries.append(self.allocator, entry) catch {};
		}
		self.mutex.unlock(self.io);
	}

	fn clearLive(self: *Disk) void {
		for (self.live_entries.items) |entry| self.allocator.free(entry.name);
		self.live_entries.clearRetainingCapacity();
		self.live_at = 0;
	}

	fn markRemoved(self: *Disk, path: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const kept = self.allocator.dupe(u8, path) catch return;
		self.removed_paths.append(self.allocator, kept) catch self.allocator.free(kept);
	}

	fn clearRemoved(self: *Disk) void {
		for (self.removed_paths.items) |path| self.allocator.free(path);
		self.removed_paths.clearRetainingCapacity();
	}

	fn isRemoved(self: *const Disk, path: []const u8) bool {
		return isRemovedPath(self.removed_paths.items, path);
	}

	fn openApp(self: *Disk, alloc: Allocator) ![]u8 {
		var exe_buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
		exec.detach(self.io, &.{ "setsid", proc.selfExe(self.io, &exe_buffer), "app", "open", "disk" }) catch return error.SpawnFailed;

		return alloc.dupe(u8, "{\"ok\":true}");
	}

	fn pathOf(self: *Disk, alloc: Allocator, loaded: cache.Cache, index: u32) ![]const u8 {
		_ = self;
		if (index == 0) return alloc.dupe(u8, loaded.root());

		var names: std.ArrayList([]const u8) = .empty;
		defer names.deinit(alloc);

		var current = index;
		while (current != 0) {
			const node = loaded.nodes[current];
			try names.append(alloc, loaded.nameOf(current));
			current = node.parent;
			if (current == scanner.none) break;
		}

		var out: std.Io.Writer.Allocating = .init(alloc);
		const root = loaded.root();
		if (root.len > 0 and root[root.len - 1] == '/') {
			try out.writer.writeAll(root[0 .. root.len - 1]);
		} else {
			try out.writer.writeAll(root);
		}

		var position = names.items.len;
		while (position > 0) {
			position -= 1;
			try out.writer.writeAll("/");
			try out.writer.writeAll(names.items[position]);
		}

		return out.written();
	}

	pub fn render(self: *Disk, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);
		const allocator = self.scratch.allocator();

		const loaded: ?cache.Cache = if (self.cache) |*value| value.* else null;
		const root = if (loaded) |value| value.root() else self.root;
		const focus_path = if (self.focus.len > 0) self.focus else root;
		const usage = diskUsage(root);

		try writer.print("{{\"status\":\"{s}\",\"error\":{f},\"root\":{f},\"focus\":{f},\"cache\":{f}", .{
			@tagName(self.state),
			std.json.fmt(self.error_text, .{}),
			std.json.fmt(root, .{}),
			std.json.fmt(focus_path, .{}),
			std.json.fmt(self.cache_path, .{}),
		});

		try writer.print(",\"total\":{d},\"deviceTotal\":{d},\"used\":{d},\"free\":{d},\"scanned\":{d}", .{
			if (loaded) |value| value.total else 0,
			usage.total,
			usage.used,
			usage.free,
			if (loaded) |value| value.scanned_ms else 0,
		});

		try writer.writeAll(",\"usedText\":");
		try json.encodeText(writer, try humanSize(allocator, usage.used));
		try writer.writeAll(",\"freeText\":");
		try json.encodeText(writer, try humanSize(allocator, usage.free));
		try writer.writeAll(",\"crumbs\":");
		try writeCrumbs(writer, focus_path);

		try writer.writeAll(",\"marks\":[");
		for (self.marks.items, 0..) |saved, index| {
			if (index > 0) try writer.writeAll(",");
			try json.encodeText(writer, saved);
		}
		try writer.writeAll("],\"live\":{\"path\":");
		try json.encodeText(writer, self.live_path);
		try writer.print(",\"at\":{d},\"entries\":[", .{self.live_at});
		for (self.live_entries.items, 0..) |entry, index| {
			if (index > 0) try writer.writeAll(",");
			try writer.writeAll("{\"name\":");
			try json.encodeText(writer, entry.name);
			try writer.print(",\"size\":{d},\"kind\":\"{s}\",\"sizeText\":", .{ entry.size, kindName(entry.kind) });
			const text = try humanSize(allocator, entry.size);
			try json.encodeText(writer, text);
			try writer.writeAll("}");
		}
		try writer.writeAll("]},\"job\":");
		try self.job.write(self.io, writer);
		try writer.writeAll(",\"view\":");

		if (loaded) |value| {
			const index = value.find(focus_path) orelse 0;
			try renderView(writer, allocator, value, index, 1, 24, self.removed_paths.items);
		} else {
			try writer.writeAll("null");
		}

		try writer.writeAll("}");
	}
};

/// `/a/b` as `[/, a, b]`, each with the path it opens.
fn writeCrumbs(writer: *Writer, path: []const u8) !void {
	try writer.writeAll("[{\"label\":\"/\",\"value\":\"/\"}");
	var parts = std.mem.tokenizeScalar(u8, path, '/');
	while (parts.next()) |part| {
		try writer.writeAll(",{\"label\":");
		try json.encodeText(writer, part);
		try writer.writeAll(",\"value\":");
		try json.encodeText(writer, path[0..parts.index]);
		try writer.writeAll("}");
	}
	try writer.writeAll("]");
}

test "crumbs open every folder on the way down" {
	var buffer: [256]u8 = undefined;
	var writer = std.Io.Writer.fixed(&buffer);
	try writeCrumbs(&writer, "/usr/share");
	try std.testing.expectEqualStrings("[{\"label\":\"/\",\"value\":\"/\"},{\"label\":\"usr\",\"value\":\"/usr\"},{\"label\":\"share\",\"value\":\"/usr/share\"}]", writer.buffered());
}

/// Package rows are `name`, `version  repo[  orphan]`; cache rows are `label`, `path`. Each keeps its source as `raw`.
fn listRows(arena: Allocator, tab: Tab, body: []const u8) ![]const ListRow {
	const parsed = try json.parse(arena, body);
	var rows: std.ArrayList(ListRow) = .empty;
	const groups: []const []const u8 = if (tab == .packages) &.{ "list", "flatpak" } else &.{"list"};
	for (groups) |group| for (json.listAt(parsed.value, group)) |entry| {
		const size: u64 = @intCast(@max(json.integer(json.field(entry, "size")), 0));
		const size_text = try humanSize(arena, size);
		var raw: std.json.ObjectMap = .empty;
		if (entry == .object) {
			var it = entry.object.iterator();
			while (it.next()) |field| try raw.put(arena, field.key_ptr.*, field.value_ptr.*);
		}
		try raw.put(arena, "sizeText", .{ .string = size_text });
		const repo = json.textAt(entry, "repo");
		try rows.append(arena, if (tab == .packages) .{
			.key = json.textAt(entry, "name"),
			.name = json.textAt(entry, "name"),
			.detail = try std.fmt.allocPrint(arena, "{s}  {s}{s}", .{ json.textAt(entry, "version"), if (repo.len > 0) repo else json.textAt(entry, "origin"), if (json.flag(entry, "orphan")) "  orphan" else "" }),
			.size = size,
			.sizeText = size_text,
			.raw = .{ .object = raw },
		} else .{
			.key = json.textAt(entry, "id"),
			.name = json.textAt(entry, "label"),
			.detail = json.textAt(entry, "path"),
			.size = size,
			.sizeText = size_text,
			.raw = .{ .object = raw },
		});
	};
	return rows.items;
}

fn viewRows(alloc: Allocator, rows: []const ListRow, query: []const u8, by_name: bool, desc: bool) ![]ListRow {
	var out: std.ArrayList(ListRow) = .empty;
	const needle = std.mem.trim(u8, query, " ");
	for (rows) |row| {
		if (needle.len > 0 and std.ascii.findIgnoreCase(row.name, needle) == null and std.ascii.findIgnoreCase(row.detail, needle) == null) continue;
		try out.append(alloc, row);
	}
	const Order = struct {
		by_name: bool,
		desc: bool,
		fn less(order: @This(), a: ListRow, b: ListRow) bool {
			const before = if (order.by_name) std.ascii.lessThanIgnoreCase(a.name, b.name) else a.size < b.size;
			const after = if (order.by_name) std.ascii.lessThanIgnoreCase(b.name, a.name) else b.size < a.size;
			return if (order.desc) after else before;
		}
	};
	std.mem.sort(ListRow, out.items, Order{ .by_name = by_name, .desc = desc }, Order.less);
	return out.items;
}

test "list views filter by name or detail and sort either way" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const rows = try listRows(a, .packages, "{\"list\":[{\"name\":\"zlib\",\"version\":\"1\",\"repo\":\"core\",\"size\":10},{\"name\":\"Alpha\",\"version\":\"2\",\"repo\":\"extra\",\"size\":3000,\"orphan\":true}],\"flatpak\":[{\"name\":\"org.app\",\"version\":\"3\",\"origin\":\"flathub\",\"size\":5}]}");
	try std.testing.expectEqual(@as(usize, 3), rows.len);
	try std.testing.expectEqualStrings("2  extra  orphan", rows[1].detail);
	try std.testing.expectEqualStrings("3  flathub", rows[2].detail);

	const by_size = try viewRows(a, rows, "", false, true);
	try std.testing.expectEqualStrings("Alpha", by_size[0].name);
	const by_name = try viewRows(a, rows, "", true, false);
	try std.testing.expectEqualStrings("Alpha", by_name[0].name);
	try std.testing.expectEqualStrings("zlib", by_name[2].name);
	const hits = try viewRows(a, rows, "FLAT", true, false);
	try std.testing.expectEqual(@as(usize, 1), hits.len);
	try std.testing.expectEqualStrings("org.app", hits[0].key);
}

const LiveEntry = struct {
	name: []u8,
	size: u64,
	kind: scanner.Kind,
};

fn liveEntry(io: Io, allocator: Allocator, base: []const u8, name: []const u8) !LiveEntry {
	_ = io;
	const path = if (std.mem.eql(u8, base, "/"))
		try std.fmt.allocPrint(allocator, "/{s}", .{name})
	else
		try std.fmt.allocPrint(allocator, "{s}/{s}", .{ base, name });
	defer allocator.free(path);

	const z = try allocator.allocSentinel(u8, path.len, 0);
	@memcpy(z, path);
	defer allocator.free(z);

	var st: linux.Statx = undefined;
	const result = linux.statx(linux.AT.FDCWD, z.ptr, linux.AT.SYMLINK_NOFOLLOW, .{
		.TYPE = true,
		.MODE = true,
		.INO = true,
		.SIZE = true,
		.BLOCKS = true,
		.MTIME = true,
	}, &st);
	if (linux.errno(result) != .SUCCESS) return error.StatFailed;

	const kind: scanner.Kind = if (std.posix.S.ISDIR(st.mode)) .directory else if (std.posix.S.ISREG(st.mode)) .file else .other;
	return .{
		.name = try allocator.dupe(u8, name),
		.size = st.blocks * 512,
		.kind = kind,
	};
}

fn helperAvailable(io: Io) bool {
	return proc.exists(io, guardmod.fsdSocket());
}

fn deleteAbsolute(allocator: Allocator, path: []const u8) void {
	const z = allocator.allocSentinel(u8, path.len, 0) catch return;
	defer allocator.free(z);
	@memcpy(z, path);
	_ = linux.unlink(z.ptr);
}

fn errorText(err: anyerror) []const u8 {
	return switch (err) {
		error.AccessDenied, error.PermissionDenied, error.OpenFailed, error.Denied => "permission denied: scan a readable path or install yudae-fsd",
		error.HelperDenied => "polkit denied the scan or no agent is available",
		error.NoReply, error.ConnectFailed => "yudae-fsd did not answer",
		error.RootRequired => "root required: yudae-fsd is not installed",
		error.RingInit, error.SubmitFailed => "io_uring is not available for the scan",
		else => @errorName(err),
	};
}

const Usage = struct { used: u64 = 0, free: u64 = 0, total: u64 = 0 };

const StatFs = extern struct {
	kind: i64,
	bsize: i64,
	blocks: u64,
	bfree: u64,
	bavail: u64,
	files: u64,
	ffree: u64,
	fsid: [2]i32,
	namelen: i64,
	frsize: i64,
	flags: i64,
	spare: [4]i64,
};

fn diskUsage(path: []const u8) Usage {
	const allocator = std.heap.smp_allocator;
	const z = allocator.allocSentinel(u8, path.len, 0) catch return .{};
	defer allocator.free(z);
	@memcpy(z, path);

	var st: StatFs = undefined;
	const result = linux.syscall2(.statfs, @intFromPtr(z.ptr), @intFromPtr(&st));
	if (linux.errno(result) != .SUCCESS) return .{};

	const unit: u64 = if (st.frsize > 0) @intCast(st.frsize) else @intCast(st.bsize);
	return .{
		.total = st.blocks * unit,
		.free = st.bavail * unit,
		.used = (st.blocks - st.bfree) * unit,
	};
}

fn renderView(writer: *Writer, allocator: Allocator, loaded: cache.Cache, index: u32, depth: u32, top_n: u32, removed: []const []const u8) !void {
	const node = loaded.nodes[index];
	const path = try pathOfCache(allocator, loaded, index);

	if (depth == 0) {
		try writer.print("{{\"path\":{f},\"size\":{d},\"kind\":\"{s}\",\"children\":[]}}", .{
			std.json.fmt(path, .{}),
			node.size,
			kindName(node.kind),
		});
		return;
	}

	var children: std.ArrayList(Child) = .empty;
	defer children.deinit(allocator);

	var child = node.first_child;
	while (child != scanner.none) : (child = loaded.nodes[child].next_sibling) {
		try children.append(allocator, .{ .index = child, .size = loaded.nodes[child].size });
	}

	std.mem.sort(Child, children.items, {}, byChildSize);

	try writer.print("{{\"path\":{f},\"size\":{d},\"kind\":\"{s}\",\"children\":[", .{
		std.json.fmt(path, .{}),
		node.size,
		kindName(node.kind),
	});

	var emitted: usize = 0;
	for (children.items[0..@min(top_n, children.items.len)]) |entry| {
		const child_node = loaded.nodes[entry.index];
		const child_path = try pathOfCache(allocator, loaded, entry.index);
		if (isRemovedPath(removed, child_path)) continue;
		if (emitted > 0) try writer.writeAll(",");
		emitted += 1;
		const child_size = try humanSize(allocator, child_node.size);
		try writer.print("{{\"name\":{f},\"path\":{f},\"size\":{d},\"sizeText\":{f},\"kind\":\"{s}\",\"children\":{d}",
			.{ std.json.fmt(loaded.nameOf(entry.index), .{}), std.json.fmt(child_path, .{}), child_node.size, std.json.fmt(child_size, .{}), kindName(child_node.kind), childCount(loaded, entry.index) });

		if (depth > 1 and child_node.kind == .directory and child_node.first_child != scanner.none) {
			try writer.writeAll(",\"nested\":");
			try renderView(writer, allocator, loaded, entry.index, depth - 1, top_n, removed);
		}

		try writer.writeAll("}");
	}

	try writer.writeAll("]}");
}

const Child = struct { index: u32, size: u64 };

fn byChildSize(_: void, a: Child, b: Child) bool {
	return a.size > b.size;
}

fn bySize(loaded: cache.Cache, a: usize, b: usize) bool {
	return loaded.nodes[a].size > loaded.nodes[b].size;
}

fn childCount(loaded: cache.Cache, index: u32) u32 {
	var count: u32 = 0;
	var child = loaded.nodes[index].first_child;
	while (child != scanner.none) : (child = loaded.nodes[child].next_sibling) count += 1;
	return count;
}

fn humanSize(allocator: Allocator, size: u64) ![]const u8 {
	if (size >= 1024 * 1024 * 1024 * 1024) return std.fmt.allocPrint(allocator, "{d:.1} TB", .{@as(f64, @floatFromInt(size)) / (1024.0 * 1024.0 * 1024.0 * 1024.0)});
	if (size >= 1024 * 1024 * 1024) return std.fmt.allocPrint(allocator, "{d:.1} GB", .{@as(f64, @floatFromInt(size)) / (1024.0 * 1024.0 * 1024.0)});
	if (size >= 1024 * 1024) return std.fmt.allocPrint(allocator, "{d:.1} MB", .{@as(f64, @floatFromInt(size)) / (1024.0 * 1024.0)});
	if (size >= 1024) return std.fmt.allocPrint(allocator, "{d:.1} kB", .{@as(f64, @floatFromInt(size)) / 1024.0});
	return std.fmt.allocPrint(allocator, "{d} B", .{size});
}

fn kindName(kind: scanner.Kind) []const u8 {
	return switch (kind) {
		.directory => "dir",
		.file => "file",
		.other => "other",
	};
}

fn isRemovedPath(removed: []const []const u8, path: []const u8) bool {
	for (removed) |gone| {
		if (std.mem.eql(u8, path, gone) or guardmod.hasPrefix(path, gone)) return true;
	}
	return false;
}

fn pathOfCache(allocator: Allocator, loaded: cache.Cache, index: u32) ![]const u8 {
	if (index == 0) return allocator.dupe(u8, loaded.root());

	var names: std.ArrayList([]const u8) = .empty;
	defer names.deinit(allocator);

	var current = index;
	while (current != 0) {
		try names.append(allocator, loaded.nameOf(current));
		current = loaded.nodes[current].parent;
		if (current == scanner.none) break;
	}

	var out: std.Io.Writer.Allocating = .init(allocator);
	const root = loaded.root();
	if (root.len > 0 and root[root.len - 1] == '/') {
		try out.writer.writeAll(root[0 .. root.len - 1]);
	} else {
		try out.writer.writeAll(root);
	}

	var position = names.items.len;
	while (position > 0) {
		position -= 1;
		try out.writer.writeAll("/");
		try out.writer.writeAll(names.items[position]);
	}

	return out.written();
}

fn containsIgnoreCase(haystack: []const u8, needle: []const u8) bool {
	if (needle.len == 0) return true;
	if (needle.len > haystack.len) return false;

	var index: usize = 0;
	while (index + needle.len <= haystack.len) : (index += 1) {
		if (std.ascii.eqlIgnoreCase(haystack[index .. index + needle.len], needle)) return true;
	}
	return false;
}

fn copyPath(io: Io, allocator: Allocator, from: []const u8, to: []const u8) !void {
	const stat = try std.Io.Dir.cwd().statFile(io, from, .{});
	if (stat.kind != .directory) {
		try std.Io.Dir.cwd().copyFile(from, std.Io.Dir.cwd(), to, io, .{});
		return;
	}

	try std.Io.Dir.cwd().createDirPath(io, to);
	var dir = try std.Io.Dir.cwd().openDir(io, from, .{ .iterate = true });
	defer dir.close(io);

	var it = dir.iterate();
	while (try it.next(io)) |entry| {
		const source = try std.fmt.allocPrint(allocator, "{s}/{s}", .{ from, entry.name });
		defer allocator.free(source);
		const destination = try std.fmt.allocPrint(allocator, "{s}/{s}", .{ to, entry.name });
		defer allocator.free(destination);

		try copyPath(io, allocator, source, destination);
	}
}
