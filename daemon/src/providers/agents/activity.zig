const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const proc = @import("../../lib/sys/proc.zig");
const watch = @import("../../lib/sys/watch.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const Opencode = @import("opencode.zig").Opencode;

const Allocator = std.mem.Allocator;
const Io = std.Io;

const stale_ms: i64 = 600_000;
const recent_ms: i64 = 3_600_000;
const tail_bytes: u64 = 524_288;
const codex_days: usize = 7;
const fallback_ms: i64 = 30_000;
const scan_ms: i64 = 2000;

const Kind = enum { claude, codex };

const Seen = struct {
	working: bool,
	blocked: bool,
	mtime: i64,
	tracked: bool = true,
};

pub const Activity = struct {
	allocator: Allocator,
	io: Io,
	opencode: *Opencode,
	watcher: ?*watch.Watcher = null,
	known: std.StringHashMapUnmanaged(Seen) = .empty,
	hosted: std.StringHashMapUnmanaged(void) = .empty,

	pub fn create(allocator: Allocator, io: Io, opencode: *Opencode) !*Activity {
		const self = try allocator.create(Activity);
		self.* = .{ .allocator = allocator, .io = io, .opencode = opencode };
		return self;
	}

	pub fn start(self: *Activity) !void {
		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();
	}

	fn loop(self: *Activity) void {
		const home = proc.home(self.io, self.allocator);
		while (true) {
			var watcher = watch.Watcher.init() catch {
				self.scan(home);
				sleep.ms(scan_ms);
				continue;
			};
			defer watcher.close();
			self.watcher = &watcher;
			self.scan(home);
			if (self.watcher == null) {
				sleep.ms(scan_ms);
				continue;
			}
			self.watcher = null;
			const scanned_at = Io.Clock.awake.now(self.io).toMilliseconds();
			const until = scanned_at + self.waitMs();
			while (true) {
				const left = until - Io.Clock.awake.now(self.io).toMilliseconds();
				if (left <= 0 or (!watcher.pending() and !watcher.wait(@intCast(left)))) break;
				const name = watcher.next() catch break;
				if (watcher.directory or name.len == 0 or std.mem.endsWith(u8, name, ".jsonl") or self.known.contains(name)) {
					const now = Io.Clock.awake.now(self.io).toMilliseconds();
					const delay = @max(120, scanned_at + scan_ms - now);
					if (until > now) sleep.ms(@intCast(@min(until - now, delay)));
					break;
				}
			}
		}
	}

	fn waitMs(self: *Activity) i64 {
		const now = std.Io.Clock.real.now(self.io).toMilliseconds();
		var wait: i64 = fallback_ms;
		var it = self.known.valueIterator();
		while (it.next()) |seen| {
			if (!seen.tracked or !seen.working) continue;
			const left = seen.mtime + stale_ms - now;
			if (left <= 0) continue;
			wait = @min(wait, left);
		}
		return wait;
	}

	fn scan(self: *Activity, home: []const u8) void {
		var buf: [std.fs.max_path_bytes]u8 = undefined;
		const hooks = std.fmt.bufPrint(&buf, "{s}/yudae-claude", .{proc.runtimeDir(self.io, self.allocator)}) catch "";
		if (hooks.len > 0) self.watchDir(hooks);
		self.scanClaude(home);
		self.scanCodex(home);
	}

	fn watchDir(self: *Activity, path: []const u8) void {
		const watcher = self.watcher orelse return;
		var buf: [std.fs.max_path_bytes + 1]u8 = undefined;
		var dir = path;
		while (true) {
			const z = std.fmt.bufPrintSentinel(&buf, "{s}", .{dir}, 0) catch return;
			watcher.add(z) catch |err| {
				const parent = std.fs.path.dirname(dir) orelse "";
				if (err == error.FileNotFound and parent.len > 0 and parent.len < dir.len) {
					dir = parent;
					continue;
				}
				self.watcher = null;
				return;
			};
			return;
		}
	}

	fn report(self: *Activity, id: []const u8, title: []const u8, provider: []const u8, path: []const u8, kind: Kind) void {
		const stat = std.Io.Dir.cwd().statFile(self.io, path, .{}) catch return;
		const mtime: i64 = @intCast(@divTrunc(stat.mtime.nanoseconds, 1_000_000));
		const now = std.Io.Clock.real.now(self.io).toMilliseconds();
		const age = now - mtime;
		const seen = self.known.get(id);
		const last = if (seen) |value| (if (value.tracked) value else null) else null;
		const fresh = seen == null or seen.?.mtime != mtime;

		if (self.hosted.contains(id)) return;
		if (last == null and (age > recent_ms or !fresh)) return;

		if (last == null and kind == .claude and self.isHosted(path, stat.size)) {
			const key = self.allocator.dupe(u8, id) catch return;
			self.hosted.put(self.allocator, key, {}) catch self.allocator.free(key);
			return;
		}

		const working = if (age >= stale_ms)
			false
		else if (last != null and last.?.mtime == mtime)
			last.?.working
		else
			self.decide(path, stat.size, kind);

		const blocked = working and kind == .claude and self.hookBlocked(id);

		if (last == null and !working) return self.remember(id, .{ .working = false, .blocked = false, .mtime = mtime, .tracked = false });
		if (last != null and last.?.working == working and last.?.blocked == blocked) {
			self.known.getPtr(id).?.mtime = mtime;
			return;
		}

		self.remember(id, .{ .working = working, .blocked = blocked, .mtime = mtime });
		self.opencode.track(id, title, provider, @tagName(kind), working, blocked, mtime);
	}

	fn remember(self: *Activity, id: []const u8, value: Seen) void {
		if (self.known.getPtr(id)) |slot| {
			slot.* = value;
			return;
		}
		const key = self.allocator.dupe(u8, id) catch return;
		self.known.put(self.allocator, key, value) catch self.allocator.free(key);
	}

	fn hookBlocked(self: *Activity, id: []const u8) bool {
		const path = std.fmt.allocPrint(self.allocator, "{s}/yudae-claude/{s}", .{ proc.runtimeDir(self.io, self.allocator), id }) catch return false;
		defer self.allocator.free(path);

		const body = proc.readFile(self.io, self.allocator, path) catch return false;
		defer self.allocator.free(body);

		return std.mem.startsWith(u8, body, "blocked");
	}

	fn isHosted(self: *Activity, path: []const u8, size: u64) bool {
		const tail = self.readTail(path, size) orelse return false;
		defer self.allocator.free(tail);

		return hostedEntry(tail);
	}

	fn readTail(self: *Activity, path: []const u8, size: u64) ?[]u8 {
		var file = std.Io.Dir.cwd().openFile(self.io, path, .{}) catch return null;
		defer file.close(self.io);

		const length: usize = @intCast(@min(size, tail_bytes));
		const buffer = self.allocator.alloc(u8, length) catch return null;

		var scratch: [4096]u8 = undefined;
		var reader = file.reader(self.io, &scratch);
		reader.seekTo(size - length) catch {
			self.allocator.free(buffer);
			return null;
		};
		const count = reader.interface.readSliceShort(buffer) catch {
			self.allocator.free(buffer);
			return null;
		};

		return self.allocator.realloc(buffer, count) catch buffer[0..count];
	}

	fn decide(self: *Activity, path: []const u8, size: u64, kind: Kind) bool {
		const tail = self.readTail(path, size) orelse return false;
		defer self.allocator.free(tail);

		return switch (kind) {
			.claude => claudeWorking(tail),
			.codex => codexWorking(tail),
		};
	}

	fn scanClaude(self: *Activity, home: []const u8) void {
		const base = std.fmt.allocPrint(self.allocator, "{s}/.claude/projects", .{home}) catch return;
		defer self.allocator.free(base);

		self.watchDir(base);
		var projects = std.Io.Dir.cwd().openDir(self.io, base, .{ .iterate = true }) catch return;
		defer projects.close(self.io);

		const flat = std.mem.replaceOwned(u8, self.allocator, home, "/", "-") catch return;
		defer self.allocator.free(flat);
		const prefix = std.fmt.allocPrint(self.allocator, "{s}-", .{flat}) catch return;
		defer self.allocator.free(prefix);

		var outer = projects.iterate();
		while (outer.next(self.io) catch null) |project| {
			if (project.kind != .directory) continue;

			const folder = std.fmt.allocPrint(self.allocator, "{s}/{s}", .{ base, project.name }) catch continue;
			defer self.allocator.free(folder);

			var title: []const u8 = project.name;
			if (std.mem.startsWith(u8, title, prefix)) title = title[prefix.len..];
			title = std.mem.trimStart(u8, title, "-");
			if (title.len == 0) title = "home";

			self.watchDir(folder);
			var dir = std.Io.Dir.cwd().openDir(self.io, folder, .{ .iterate = true }) catch continue;
			defer dir.close(self.io);

			var inner = dir.iterate();
			while (inner.next(self.io) catch null) |item| {
				if (item.kind != .file or !std.mem.endsWith(u8, item.name, ".jsonl")) continue;

				const path = std.fmt.allocPrint(self.allocator, "{s}/{s}", .{ folder, item.name }) catch continue;
				defer self.allocator.free(path);
				self.report(item.name[0 .. item.name.len - 6], title, "claude", path, .claude);
			}
		}
	}

	fn scanCodex(self: *Activity, home: []const u8) void {
		const root = std.fmt.allocPrint(self.allocator, "{s}/.codex/sessions", .{home}) catch return;
		defer self.allocator.free(root);

		var days: std.ArrayListUnmanaged([]u8) = .empty;
		defer {
			for (days.items) |day| self.allocator.free(day);
			days.deinit(self.allocator);
		}

		self.collectDays(root, 0, &days);
		sortmod.stable([]u8, days.items, {}, newerFirst);

		for (days.items[0..@min(days.items.len, codex_days)]) |day| {
			self.watchDir(day);
			var dir = std.Io.Dir.cwd().openDir(self.io, day, .{ .iterate = true }) catch continue;
			defer dir.close(self.io);

			var it = dir.iterate();
			while (it.next(self.io) catch null) |item| {
				if (item.kind != .file or !std.mem.endsWith(u8, item.name, ".jsonl")) continue;

				const file = std.fmt.allocPrint(self.allocator, "{s}/{s}", .{ day, item.name }) catch continue;
				defer self.allocator.free(file);
				self.report(item.name[0 .. item.name.len - 6], "codex", "openai", file, .codex);
			}
		}
	}

	fn collectDays(self: *Activity, path: []const u8, level: usize, out: *std.ArrayListUnmanaged([]u8)) void {
		if (level == 3) {
			const copy = self.allocator.dupe(u8, path) catch return;
			out.append(self.allocator, copy) catch self.allocator.free(copy);
			return;
		}

		self.watchDir(path);
		var dir = std.Io.Dir.cwd().openDir(self.io, path, .{ .iterate = true }) catch return;
		defer dir.close(self.io);

		var it = dir.iterate();
		while (it.next(self.io) catch null) |item| {
			if (item.kind != .directory) continue;

			const next = std.fmt.allocPrint(self.allocator, "{s}/{s}", .{ path, item.name }) catch continue;
			defer self.allocator.free(next);
			self.collectDays(next, level + 1, out);
		}
	}
};

fn newerFirst(_: void, left: []u8, right: []u8) bool {
	return std.mem.order(u8, left, right) == .gt;
}

fn hostedEntry(tail: []const u8) bool {
	return std.mem.indexOf(u8, tail, "\"entrypoint\":\"sdk") != null;
}

fn claudeWorking(tail: []const u8) bool {
	var end = tail.len;

	while (end > 0) {
		const start = if (std.mem.lastIndexOfScalar(u8, tail[0..end], '\n')) |at| at + 1 else 0;
		const line = tail[start..end];
		end = if (start == 0) 0 else start - 1;

		if (std.mem.indexOf(u8, line, "\"subtype\":\"turn_duration\"") != null) return false;
		if (std.mem.indexOf(u8, line, "\"subtype\":\"local_command\"") != null) return false;

		if (std.mem.indexOf(u8, line, "\"type\":\"assistant\"") != null)
			return std.mem.indexOf(u8, line, "\"stop_reason\":\"end_turn\"") == null;

		if (std.mem.indexOf(u8, line, "\"type\":\"user\"") != null)
			return std.mem.indexOf(u8, line, "Request interrupted") == null and
				std.mem.indexOf(u8, line, "<local-command") == null and
				std.mem.indexOf(u8, line, "<command-name>") == null;
	}

	return false;
}

fn codexWorking(tail: []const u8) bool {
	const started = std.mem.lastIndexOf(u8, tail, "\"type\":\"task_started\"") orelse return false;
	const done = std.mem.lastIndexOf(u8, tail, "\"type\":\"task_complete\"") orelse 0;
	const aborted = std.mem.lastIndexOf(u8, tail, "\"type\":\"turn_aborted\"") orelse 0;

	return started > done and started > aborted;
}

test "claude is working until the turn ends" {
	try std.testing.expect(claudeWorking("{\"type\":\"user\",\"message\":\"hi\"}\n{\"type\":\"assistant\",\"message\":{\"stop_reason\":\"tool_use\"}}\n{\"type\":\"attachment\"}\n"));
	try std.testing.expect(!claudeWorking("{\"type\":\"assistant\",\"message\":{\"stop_reason\":\"end_turn\"}}\n{\"type\":\"mode\"}\n"));
	try std.testing.expect(!claudeWorking("{\"type\":\"assistant\"}\n{\"type\":\"user\",\"message\":\"[Request interrupted by user]\"}\n"));
}

test "a slash command is not work" {
	try std.testing.expect(!claudeWorking("{\"type\":\"user\",\"message\":\"<command-name>/reload-plugins</command-name>\"}\n{\"type\":\"system\",\"subtype\":\"local_command\"}\n"));
}

test "codex is working between started and complete" {
	try std.testing.expect(codexWorking("{\"type\":\"task_started\"}\n"));
	try std.testing.expect(!codexWorking("{\"type\":\"task_started\"}\n{\"type\":\"task_complete\"}\n"));
}

test "a claude session started by another agent is not an agent of its own" {
	try std.testing.expect(hostedEntry("{\"type\":\"user\",\"entrypoint\":\"sdk-ts\"}\n"));
	try std.testing.expect(!hostedEntry("{\"type\":\"user\",\"entrypoint\":\"cli\"}\n"));
}

test "an idle transcript is read again only after it changed" {
	const io = std.testing.io;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const path = try std.fmt.allocPrint(std.testing.allocator, ".zig-cache/tmp/{s}/a.jsonl", .{tmp.sub_path});
	defer std.testing.allocator.free(path);

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	var activity: Activity = .{ .allocator = arena.allocator(), .io = io, .opencode = undefined };

	const idle = "{\"type\":\"assistant\",\"stop_reason\":\"end_turn\"}\n";
	const hosted = "{\"type\":\"user\",\"entrypoint\":\"sdk-cli\"}\n";
	const now = std.Io.Clock.real.now(io).nanoseconds;

	try write(io, path, idle, now);
	activity.report("a", "a", "claude", path, .claude);
	try std.testing.expect(!activity.known.get("a").?.tracked);

	try write(io, path, hosted, now);
	activity.report("a", "a", "claude", path, .claude);
	try std.testing.expect(!activity.hosted.contains("a"));

	try write(io, path, hosted, now + std.time.ns_per_s);
	activity.report("a", "a", "claude", path, .claude);
	try std.testing.expect(activity.hosted.contains("a"));
}

test "history watches follow new projects, transcripts and days" {
	const io = std.testing.io;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const home = try tmp.dir.realPathFileAlloc(io, ".", a);
	var watcher = try watch.Watcher.init();
	defer watcher.close();
	var activity: Activity = .{ .allocator = a, .io = io, .opencode = undefined, .watcher = &watcher };
	activity.scanClaude(home);
	activity.scanCodex(home);

	for ([_][]const u8{ ".claude/projects/home", ".codex/sessions/2026/12/31", ".codex/sessions/2027/01/01" }, 0..) |dir, i| {
		try tmp.dir.createDirPath(io, dir);
		try std.testing.expect(watcher.wait(500));
		watcher.drain();
		activity.scanClaude(home);
		activity.scanCodex(home);
		var buf: [128]u8 = undefined;
		const path = try std.fmt.bufPrint(&buf, "{s}/session-{d}.jsonl", .{ dir, i });
		try tmp.dir.writeFile(io, .{ .sub_path = path, .data = "{}" });
		try std.testing.expect(watcher.wait(500));
		watcher.drain();
		activity.scanClaude(home);
		activity.scanCodex(home);
		try std.testing.expect(activity.known.contains(std.fs.path.stem(path)));
	}
}

fn write(io: Io, path: []const u8, body: []const u8, at: i96) !void {
	var file = try std.Io.Dir.cwd().createFile(io, path, .{});
	defer file.close(io);
	try file.writeStreamingAll(io, body);
	try file.setTimestamps(io, .{ .modify_timestamp = .{ .new = .{ .nanoseconds = at } } });
}
