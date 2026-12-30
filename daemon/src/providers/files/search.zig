const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const filesmod = @import("../../lib/fs/index.zig");
const findmod = @import("../../lib/fs/find.zig");
const recentmod = @import("recent.zig");
const buildmod = @import("../../lib/fs/build.zig");
const followmod = @import("../../lib/fs/follow.zig");
const mimemod = @import("../../lib/text/mime.zig");
const proc = @import("../../lib/sys/proc.zig");
const exec = @import("../../lib/sys/exec.zig");
const fmt = @import("../../lib/text/fmt.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const looper = @import("../../services/loop.zig");
const launch = @import("../../services/launch.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Loop = looper.Loop;
const Next = looper.Next;

pub const file_page = 24;
const file_scan_ms = 10 * 1000;

/// How file search reaches the launcher that shows its hits.
pub const Owner = struct {
	ctx: *anyopaque,
	/// When `id` (`file:<path>`) was last opened, 0 when never; called with the owner's lock held.
	lastUsed: *const fn (ctx: *anyopaque, id: []const u8) i64,
	/// Paths of every file the user opened; called with the owner's lock held.
	usedFiles: *const fn (ctx: *anyopaque, arena: Allocator) []const []const u8,
	/// `path` is gone; the owner drops it from its history.
	forget: *const fn (ctx: *anyopaque, path: []const u8) void,
	/// Hits changed; the owner republishes.
	changed: *const fn (ctx: *anyopaque) void,
};

/// One file the launcher can show.
pub const Hit = struct {
	id: []const u8,
	name: []const u8,
	detail: []const u8,
	icons: []const []const u8,
};

/// The file index, kept current by the root helper's follow stream and a rescan, searched
/// in pages with a warm cache for the first letters.
pub const Search = struct {
	allocator: Allocator,
	io: Io,
	owner: Owner,
	index_path: []const u8,
	log_path: []const u8,
	mime: mimemod.Mime,
	files: ?filesmod.Index = null,
	files_mutex: std.Io.Mutex = .init,
	files_building: std.atomic.Value(bool) = .init(false),
	files_scanned: std.atomic.Value(i64) = .init(0),
	following: std.atomic.Value(bool) = .init(false),
	files_fresh: std.atomic.Value(bool) = .init(false),
	recent: ?*recentmod.Recent = null,
	file_dirs: ?findmod.Dirs = null,
	file_pool: ?*findmod.Pool = null,
	file_hits: ?findmod.Cache = null,
	gone_mutex: std.Io.Mutex = .init,
	file_gone: std.StringHashMapUnmanaged(void) = .empty,
	check_mutex: std.Io.Mutex = .init,
	check_paths: std.ArrayList([]u8) = .empty,
	checker: Loop = .{ .interval_ms = 0 },
	warmer: Loop = .{ .interval_ms = 0 },
	warm_mutex: std.Io.Mutex = .init,
	warm_prefix: [2]u8 = undefined,
	warm_len: usize = 0,
	warm_epoch: std.atomic.Value(u32) = .init(0),
	files_wanted: std.atomic.Value(u32) = .init(0),
	files_gen: std.atomic.Value(u64) = .init(0),
	page_mutex: std.Io.Mutex = .init,
	file_cache: std.heap.ArenaAllocator,
	file_query: []const u8 = "",
	file_rows: []const Hit = &.{},
	file_limit: usize = 0,
	file_pages: usize = 1,
	file_generation: u64 = 0,
	file_valid: bool = false,

	pub fn init(allocator: Allocator, io: Io, owner: Owner, index_path: []const u8, log_path: []const u8) Search {
		return .{
			.allocator = allocator,
			.io = io,
			.owner = owner,
			.index_path = index_path,
			.log_path = log_path,
			.mime = mimemod.Mime.init(allocator, io),
			.file_cache = std.heap.ArenaAllocator.init(allocator),
		};
	}

	/// Starts the stat checker and the cache warmer.
	pub fn start(self: *Search) void {
		self.file_pool = findmod.Pool.create(self.allocator, self.io) catch null;
		if (std.Thread.spawn(.{}, checkFiles, .{self})) |checker| checker.detach() else |_| {}
		if (std.Thread.spawn(.{}, warmFiles, .{self})) |warmer| warmer.detach() else |_| {}
	}

	/// Loads the saved index, starts the recent-files log and follows changes; run off the main thread.
	pub fn preload(self: *Search) void {
		self.loadFiles();
		if (recentmod.Recent.create(self.allocator, self.io, proc.home(self.io, self.allocator), self.log_path)) |recent| {
			if (recent.start()) self.recent = recent else |_| {}
		} else |_| {}
		self.refreshFiles();
		if (std.Thread.spawn(.{}, followFiles, .{self})) |thread| thread.detach() else |_| {}
	}

	/// One page more of hits for `search`, or the cached ones when nothing changed.
	pub fn page(self: *Search, search: []const u8) ![]const Hit {
		self.page_mutex.lockUncancelable(self.io);
		defer self.page_mutex.unlock(self.io);
		return self.cachedFiles(search);
	}

	/// Asks for another page when the last one was full; true when it grew.
	pub fn more(self: *Search) bool {
		self.page_mutex.lockUncancelable(self.io);
		defer self.page_mutex.unlock(self.io);
		const grow = self.file_valid and self.file_rows.len == self.file_limit;
		if (grow) self.file_pages += 1;
		return grow;
	}

	/// The owner's history changed, so cached ranks are stale.
	pub fn bump(self: *Search) void {
		_ = self.files_gen.fetchAdd(1, .release);
	}

	pub fn dropCaches(self: *Search) void {
		self.files_mutex.lockUncancelable(self.io);
		defer self.files_mutex.unlock(self.io);
		if (self.files) |*index| index.dropCache();
	}

	pub fn opened(self: *Search) void {
		self.mime.warm();
		self.refreshFiles();
	}

	pub fn rebuild(self: *Search) void {
		if (std.Thread.spawn(.{}, rebuildThread, .{self})) |thread| thread.detach() else |_| {}
	}

	fn rebuildThread(self: *Search) void {
		while (self.files_building.swap(true, .acq_rel)) sleep.ms(50);
		defer self.files_building.store(false, .release);
		self.files_fresh.store(true, .release);
		self.buildFiles();
	}

	fn isGone(self: *Search, path: []const u8) bool {
		self.gone_mutex.lockUncancelable(self.io);
		defer self.gone_mutex.unlock(self.io);
		return self.file_gone.contains(path);
	}

	fn fileGeneration(self: *Search) u64 {
		const recent: u64 = if (self.recent) |found| found.version.load(.acquire) else 0;
		return self.files_gen.load(.acquire) +% recent;
	}

	fn cachedFiles(self: *Search, search: []const u8) ![]const Hit {
		if (!std.mem.eql(u8, search, self.file_query)) self.file_pages = 1;
		const limit = file_page * self.file_pages;
		const generation = self.fileGeneration();
		if (self.file_valid and generation == self.file_generation and limit == self.file_limit and std.mem.eql(u8, search, self.file_query)) return self.file_rows;
		self.file_valid = false;
		_ = self.file_cache.reset(.retain_capacity);
		const cache = self.file_cache.allocator();
		self.file_query = try cache.dupe(u8, search);
		self.file_rows = try self.findFiles(cache, search, limit);
		self.file_generation = generation;
		self.file_limit = limit;
		self.file_valid = true;
		return self.file_rows;
	}

	fn pathHit(self: *Search, arena: Allocator, path: []const u8, needle: []const u8, home: []const u8, fresh: bool) !FileHit {
		const id = try std.fmt.allocPrint(arena, "file:{s}", .{path});
		return .{
			.path = path,
			.id = id,
			.quality = findmod.quality(std.fs.path.basename(path), needle),
			.home = std.mem.startsWith(u8, path, home) and path.len > home.len and path[home.len] == '/',
			.used = self.owner.lastUsed(self.owner.ctx, id),
			.depth = std.mem.count(u8, path, "/"),
			.fresh = fresh,
		};
	}

	pub fn findFiles(self: *Search, arena: Allocator, search: []const u8, limit: usize) ![]Hit {
		var needle_buf: [256]u8 = undefined;
		const needle = filesmod.fold(&needle_buf, search);
		const ascii = filesmod.isAscii(needle);
		const home = proc.home(self.io, arena);

		var extras: std.ArrayList(FileHit) = .empty;
		var fresh: std.ArrayList([]const u8) = .empty;
		if (self.recent) |recent| try recent.search(arena, search, &fresh);
		for (fresh.items) |path| try extras.append(arena, try self.pathHit(arena, path, needle, home, true));
		for (self.owner.usedFiles(self.owner.ctx, arena)) |path| {
			var folded: [256]u8 = undefined;
			if (!filesmod.matches(std.fs.path.basename(path), needle, ascii, &folded)) continue;
			try extras.append(arena, try self.pathHit(arena, try arena.dupe(u8, path), needle, home, false));
		}

		var first: std.ArrayList(FileHit) = .empty;
		var second: std.ArrayList(FileHit) = .empty;
		try first.appendSlice(arena, extras.items);
		try second.appendSlice(arena, extras.items);

		_ = self.files_wanted.fetchAdd(1, .acq_rel);
		self.files_mutex.lockUncancelable(self.io);
		_ = self.files_wanted.fetchSub(1, .acq_rel);
		defer self.files_mutex.unlock(self.io);
		if (self.files) |*index| if (self.file_dirs) |*dirs| if (self.file_pool != null) {
			const pool = self.file_pool.?;
			const cached = if (limit == file_page and self.file_hits != null) self.file_hits.?.get(search) else null;
			const found = cached orelse try findmod.top(arena, pool, index, dirs, search, limit);
			if (cached == null and limit == file_page) if (self.file_hits) |*hits| hits.put(search, found) catch {};
			var buffer: [std.fs.max_path_bytes]u8 = undefined;
			for ([_][]const findmod.Hit{ found.distinct, found.all }, [_]*std.ArrayList(FileHit){ &first, &second }) |hits, list| {
				for (hits) |hit| {
					const path = try arena.dupe(u8, index.path(&buffer, hit.id()));
					const id = try std.fmt.allocPrint(arena, "file:{s}", .{path});
					try list.append(arena, .{ .path = path, .id = id, .quality = hit.quality(), .home = hit.home(), .used = self.owner.lastUsed(self.owner.ctx, id), .depth = hit.depth(), .fresh = false, .dir = hit.dir });
				}
			}
		};
		sortmod.stable(FileHit, first.items, {}, FileHit.less);
		sortmod.stable(FileHit, second.items, {}, FileHit.less);

		var rows: std.ArrayList(Hit) = .empty;
		var names: std.StringHashMapUnmanaged(void) = .empty;
		var paths: std.StringHashMapUnmanaged(void) = .empty;
		for ([_][]const FileHit{ first.items, second.items }, [_]bool{ true, false }) |list, distinct| {
			for (list) |hit| {
				if (rows.items.len == limit) break;
				const name = std.fs.path.basename(hit.path);
				if (distinct and names.contains(name)) continue;
				if (self.isGone(hit.path)) continue;
				if ((try paths.getOrPut(arena, hit.path)).found_existing) continue;
				const dir = hit.dir orelse (statDir(arena, hit.path) orelse continue);
				try names.put(arena, name, {});
				try rows.append(arena, .{
					.id = hit.id,
					.name = name,
					.icons = self.mime.icons(arena, hit.path, dir),
					.detail = std.fs.path.dirname(hit.path) orelse "/",
				});
			}
		}
		self.queueCheck(rows.items);
		if (limit == file_page and search.len <= self.warm_prefix.len) self.queueWarm(search);
		return rows.items;
	}

	fn queueWarm(self: *Search, prefix: []const u8) void {
		self.warm_mutex.lockUncancelable(self.io);
		@memcpy(self.warm_prefix[0..prefix.len], prefix);
		self.warm_len = prefix.len;
		self.warm_mutex.unlock(self.io);
		_ = self.warm_epoch.fetchAdd(1, .release);
		self.warmer.wake();
	}

	fn warmFiles(self: *Search) void {
		self.warmer.runQueue(Search, self, warmStep);
	}

	fn warmStep(self: *Search) void {
		var query: [3]u8 = undefined;
		const seen = self.warm_epoch.load(.acquire);
		self.warm_mutex.lockUncancelable(self.io);
		const len = self.warm_len;
		@memcpy(query[0..len], self.warm_prefix[0..len]);
		self.warm_mutex.unlock(self.io);

		for (findmod.Cache.warm) |char| {
			if (self.warm_epoch.load(.acquire) != seen) return;
			query[len] = char;
			self.warmOne(query[0 .. len + 1]);
		}
	}

	fn warmOne(self: *Search, query: []const u8) void {
		while (self.files_wanted.load(.acquire) > 0) sleep.ms(1);
		self.files_mutex.lockUncancelable(self.io);
		defer self.files_mutex.unlock(self.io);
		const index = if (self.files) |*found| found else return;
		const dirs = if (self.file_dirs) |*found| found else return;
		const pool = self.file_pool orelse return;
		const hits = if (self.file_hits) |*found| found else return;
		if (hits.get(query) != null) return;
		var scratch = std.heap.ArenaAllocator.init(self.allocator);
		defer scratch.deinit();
		const result = findmod.topUnless(scratch.allocator(), pool, index, dirs, query, file_page, &self.files_wanted) catch return;
		hits.put(query, result) catch {};
	}

	fn queueCheck(self: *Search, rows: []const Hit) void {
		self.check_mutex.lockUncancelable(self.io);
		for (self.check_paths.items) |path| self.allocator.free(path);
		self.check_paths.clearRetainingCapacity();
		for (rows) |row| {
			const path = self.allocator.dupe(u8, row.id["file:".len..]) catch continue;
			self.check_paths.append(self.allocator, path) catch self.allocator.free(path);
		}
		self.check_mutex.unlock(self.io);
		self.checker.wake();
	}

	fn checkFiles(self: *Search) void {
		self.checker.runQueue(Search, self, checkStep);
	}

	fn checkStep(self: *Search) void {
		self.check_mutex.lockUncancelable(self.io);
		var paths = self.check_paths;
		self.check_paths = .empty;
		self.check_mutex.unlock(self.io);
		defer {
			for (paths.items) |path| self.allocator.free(path);
			paths.deinit(self.allocator);
		}

		var changed = false;
		var scratch: [std.fs.max_path_bytes]u8 = undefined;
		for (paths.items) |path| {
			var fixed = std.heap.FixedBufferAllocator.init(&scratch);
			const dir = statDir(fixed.allocator(), path) orelse {
				const key = self.allocator.dupe(u8, path) catch continue;
				self.gone_mutex.lockUncancelable(self.io);
				const entry = self.file_gone.getOrPut(self.allocator, key) catch null;
				if (entry == null or entry.?.found_existing) self.allocator.free(key);
				self.gone_mutex.unlock(self.io);
				self.owner.forget(self.owner.ctx, path);
				changed = true;
				continue;
			};
			if (!dir and self.mime.learn(path)) changed = true;
		}
		if (!changed) return;
		_ = self.files_gen.fetchAdd(1, .release);
		self.owner.changed(self.owner.ctx);
	}

	fn refreshFiles(self: *Search) void {
		if (self.following.load(.acquire) and self.files != null) return;
		if (fmt.nowMs(self.io) - self.files_scanned.load(.acquire) < file_scan_ms) return;
		if (self.files_building.swap(true, .acq_rel)) return;

		const thread = std.Thread.spawn(.{}, syncFiles, .{self}) catch {
			self.files_building.store(false, .release);
			return;
		};
		thread.detach();
	}

	fn loadFiles(self: *Search) void {
		var loaded = filesmod.load(self.io, self.index_path) catch return;
		const dirs = findmod.Dirs.init(self.allocator, &loaded, proc.home(self.io, self.allocator)) catch {
			loaded.deinit();
			return;
		};
		const hits = findmod.Cache.init(self.allocator);

		self.files_mutex.lockUncancelable(self.io);
		const old = self.files;
		const old_dirs = self.file_dirs;
		const old_hits = self.file_hits;
		self.files = loaded;
		self.file_dirs = dirs;
		self.file_hits = hits;
		self.files_mutex.unlock(self.io);
		self.gone_mutex.lockUncancelable(self.io);
		var missing = self.file_gone.keyIterator();
		while (missing.next()) |key| self.allocator.free(key.*);
		self.file_gone.clearRetainingCapacity();
		self.gone_mutex.unlock(self.io);
		_ = self.files_gen.fetchAdd(1, .release);
		if (old) |stale| {
			var gone = stale;
			gone.deinit();
		}
		if (old_dirs) |stale| {
			var gone = stale;
			gone.deinit(self.allocator);
		}
		if (old_hits) |stale| {
			var gone = stale;
			gone.deinit();
		}
	}

	fn syncFiles(self: *Search) void {
		defer self.files_building.store(false, .release);
		defer self.files_scanned.store(fmt.nowMs(self.io), .release);
		const index = if (self.files) |*loaded| loaded else return self.buildFiles();
		const recent = self.recent orelse return self.buildFiles();
		const changed = buildmod.changes(self.allocator, index, proc.home(self.io, self.allocator), recent) catch return self.buildFiles();
		if (changed > 0) self.owner.changed(self.owner.ctx);
	}

	fn followFiles(self: *Search) void {
		var follower: Follower = .{ .search = self };
		var loop: Loop = .{ .interval_ms = 60 * 1000 };
		loop.run(Follower, &follower, followStep);
	}

	fn followStep(follower: *Follower) Next {
		const self = follower.search;
		followmod.listen(&.{ "/", proc.home(self.io, self.allocator) }, follower) catch {};
		self.following.store(false, .release);
		follower.drop();
		return .ok;
	}

	fn buildFiles(self: *Search) void {
		const path = self.index_path;
		const started = fmt.nowMs(self.io);
		const mode = if (self.files_fresh.swap(false, .acq_rel)) "fresh" else "reuse";
		var scratch = std.heap.ArenaAllocator.init(self.allocator);
		defer scratch.deinit();
		const exe = std.fmt.allocPrint(scratch.allocator(), "/proc/{d}/exe", .{std.os.linux.getpid()}) catch return;
		const argv = launch.scoped(self.io, scratch.allocator(), &.{ exe, "files-index", "/", proc.home(self.io, scratch.allocator()), path, mode }) catch return;
		const result = exec.run(self.io, self.allocator, argv) catch return;
		result.deinit(self.allocator);

		self.loadFiles();
		if (self.recent) |recent| recent.prune(started);
		self.owner.changed(self.owner.ctx);
	}
};

const FileHit = struct {
	dir: ?bool = null,
	path: []const u8,
	id: []const u8,
	quality: u8,
	home: bool,
	used: i64,
	depth: usize,
	fresh: bool,

	fn less(_: void, a: FileHit, b: FileHit) bool {
		if ((a.quality == 0) != (b.quality == 0)) return a.quality == 0;
		if (a.used != b.used) return a.used > b.used;
		if (a.quality != b.quality) return a.quality < b.quality;
		if (a.home != b.home) return a.home;
		if (a.fresh != b.fresh) return a.fresh;
		if (a.depth != b.depth) return a.depth < b.depth;
		return std.mem.lessThan(u8, a.path, b.path);
	}
};

const Follower = struct {
	search: *Search,
	pending: std.ArrayList([]u8) = .empty,

	pub fn ready(self: *Follower) void {
		self.search.following.store(true, .release);
	}

	pub fn partial(self: *Follower) void {
		self.search.following.store(false, .release);
		self.search.files_scanned.store(0, .release);
	}

	pub fn dir(self: *Follower, path: []const u8) void {
		const copy = self.search.allocator.dupe(u8, path) catch return;
		self.pending.append(self.search.allocator, copy) catch self.search.allocator.free(copy);
	}

	pub fn overflow(self: *Follower) void {
		self.search.files_scanned.store(0, .release);
		self.search.following.store(false, .release);
		self.search.refreshFiles();
		self.search.following.store(true, .release);
	}

	pub fn flush(self: *Follower) void {
		const search = self.search;
		defer self.drop();
		while (search.files_building.swap(true, .acq_rel)) sleep.ms(20);
		defer search.files_building.store(false, .release);
		const index = if (search.files) |*loaded| loaded else return;
		const recent = search.recent orelse return;
		const home = proc.home(search.io, search.allocator);
		for (self.pending.items) |path| {
			buildmod.apply(search.allocator, index, path, home, recent) catch return search.buildFiles();
		}
		search.owner.changed(search.owner.ctx);
	}

	fn drop(self: *Follower) void {
		for (self.pending.items) |path| self.search.allocator.free(path);
		self.pending.clearRetainingCapacity();
	}
};

fn statDir(arena: Allocator, path: []const u8) ?bool {
	const z = arena.dupeSentinel(u8, path, 0) catch return null;
	var st: std.os.linux.Statx = undefined;
	if (std.os.linux.errno(std.os.linux.statx(std.os.linux.AT.FDCWD, z, 0, .{ .TYPE = true }, &st)) != .SUCCESS) return null;
	return std.posix.S.ISDIR(st.mode);
}

const TestOwner = struct {
	paths: []const []const u8,
	changed: usize = 0,

	fn lastUsed(_: *anyopaque, _: []const u8) i64 {
		return 1;
	}
	fn usedFiles(ctx: *anyopaque, _: Allocator) []const []const u8 {
		const self: *TestOwner = @ptrCast(@alignCast(ctx));
		return self.paths;
	}
	fn forget(_: *anyopaque, _: []const u8) void {}
	fn changedThunk(ctx: *anyopaque) void {
		const self: *TestOwner = @ptrCast(@alignCast(ctx));
		self.changed += 1;
	}
};

test "opened files are found by name without an index, and a short page does not grow" {
	const io = std.testing.io;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	var created = try tmp.dir.createFile(io, "notes-draft.txt", .{});
	created.close(io);
	var buffer: [std.fs.max_path_bytes]u8 = undefined;
	const dir = buffer[0..try tmp.dir.realPath(io, &buffer)];
	const path = try std.fs.path.join(std.testing.allocator, &.{ dir, "notes-draft.txt" });
	defer std.testing.allocator.free(path);

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	var owner: TestOwner = .{ .paths = &.{path} };
	var search: Search = .init(arena.allocator(), io, .{ .ctx = &owner, .lastUsed = TestOwner.lastUsed, .usedFiles = TestOwner.usedFiles, .forget = TestOwner.forget, .changed = TestOwner.changedThunk }, "", "");

	const page = try search.page("notes");
	try std.testing.expectEqual(@as(usize, 1), page.len);
	try std.testing.expectEqualStrings("notes-draft.txt", page[0].name);
	try std.testing.expectEqualStrings(dir, page[0].detail);
	try std.testing.expect(!search.more());
	try std.testing.expectEqual(@as(usize, 0), (try search.page("nothing-like-it")).len);
}
