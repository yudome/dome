const std = @import("std");

pub const Allocator = std.mem.Allocator;
pub const Io = std.Io;

pub const max_file = 4 * 1024 * 1024;

pub fn readFile(io: Io, allocator: Allocator, path: []const u8) ![]u8 {
	return readFileLimit(io, allocator, path, max_file);
}

pub fn readFileLimit(io: Io, allocator: Allocator, path: []const u8, limit: usize) ![]u8 {
	var file = try std.Io.Dir.cwd().openFile(io, path, .{});
	defer file.close(io);

	var buffer: [8192]u8 = undefined;
	var reader = file.reader(io, &buffer);

	var list: std.ArrayList(u8) = .empty;
	errdefer list.deinit(allocator);

	var chunk: [8192]u8 = undefined;
	while (true) {
		const count = try reader.interface.readSliceShort(&chunk);

		if (count == 0) break;
		if (list.items.len + count > limit) return error.StreamTooLong;

		try list.appendSlice(allocator, chunk[0..count]);
	}

	return list.toOwnedSlice(allocator);
}

pub fn readFileOr(io: Io, allocator: Allocator, path: []const u8) []u8 {
	return readFile(io, allocator, path) catch "";
}

pub fn exists(io: Io, path: []const u8) bool {
	_ = std.Io.Dir.cwd().statFile(io, path, .{}) catch return false;
	return true;
}

pub fn envFrom(block: []const u8, key: []const u8) ?[]const u8 {
	var it = std.mem.splitScalar(u8, block, 0);

	while (it.next()) |entry| {
		if (entry.len <= key.len) continue;
		if (!std.mem.startsWith(u8, entry, key)) continue;
		if (entry[key.len] != '=') continue;

		return entry[key.len + 1 ..];
	}

	return null;
}

var environ_block: ?[]const u8 = null;
var environ_lock: std.Io.Mutex = .init;

pub fn environ(io: Io, allocator: Allocator) ?[]const u8 {
	_ = allocator;
	environ_lock.lockUncancelable(io);
	defer environ_lock.unlock(io);

	if (environ_block == null) environ_block = readFile(io, std.heap.smp_allocator, "/proc/self/environ") catch null;

	return environ_block;
}

pub fn env(io: Io, allocator: Allocator, key: []const u8) ?[]const u8 {
	const block = environ(io, allocator) orelse return null;
	return envFrom(block, key);
}

pub fn envOr(io: Io, allocator: Allocator, key: []const u8, fallback: []const u8) []const u8 {
	return env(io, allocator, key) orelse fallback;
}

pub fn childEnviron(io: Io, arena: Allocator, dropped: []const []const u8, added: []const []const u8) ![*:null]const ?[*:0]const u8 {
	var all: std.ArrayListUnmanaged(?[*:0]const u8) = .empty;
	var entries = std.mem.splitScalar(u8, environ(io, arena) orelse "", 0);
	while (entries.next()) |entry| {
		const name = entry[0 .. std.mem.indexOfScalar(u8, entry, '=') orelse continue];
		for (dropped) |drop| {
			if (std.mem.eql(u8, name, drop)) break;
		} else try all.append(arena, (try arena.dupeSentinel(u8, entry, 0)).ptr);
	}
	for (added) |entry| try all.append(arena, (try arena.dupeSentinel(u8, entry, 0)).ptr);
	try all.append(arena, null);
	return @ptrCast(all.items.ptr);
}

pub fn args(io: Io, allocator: Allocator) ![][]const u8 {
	const block = try readFile(io, allocator, "/proc/self/cmdline");
	var out: std.ArrayList([]const u8) = .empty;
	var it = std.mem.splitScalar(u8, block, 0);

	while (it.next()) |entry| {
		if (entry.len == 0) break;
		try out.append(allocator, entry);
	}

	return out.toOwnedSlice(allocator);
}

pub fn home(io: Io, allocator: Allocator) []const u8 {
	return envOr(io, allocator, "HOME", "/home");
}

pub fn expand(allocator: Allocator, base: []const u8, dir: []const u8) ![]u8 {
	if (std.mem.startsWith(u8, dir, "~/")) return std.fmt.allocPrint(allocator, "{s}/{s}", .{ base, dir[2..] });

	return allocator.dupe(u8, dir);
}

pub fn repo(io: Io, allocator: Allocator) []const u8 {
	if (env(io, allocator, "DOTFILES_REPO")) |dir| {
		if (dir.len > 0) return dir;
	}

	return std.fmt.allocPrint(allocator, "{s}/dotfiles", .{home(io, allocator)}) catch "/home/dotfiles";
}

test "repo prefers a non-empty DOTFILES_REPO and falls back to home dotfiles" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const io = std.testing.io;

	const saved = environ_block;
	defer environ_block = saved;

	environ_block = "HOME=/home/user\x00DOTFILES_REPO=/srv/checkout\x00";
	try std.testing.expectEqualStrings("/srv/checkout", repo(io, a));

	environ_block = "HOME=/home/user\x00DOTFILES_REPO=\x00";
	try std.testing.expectEqualStrings("/home/user/dotfiles", repo(io, a));

	environ_block = "HOME=/home/user\x00";
	try std.testing.expectEqualStrings("/home/user/dotfiles", repo(io, a));
}

pub fn selfExe(io: Io, buffer: *[std.Io.Dir.max_path_bytes]u8) []const u8 {
	const len = std.Io.Dir.readLinkAbsolute(io, "/proc/self/exe", buffer) catch return "yudae";
	return buffer[0..len];
}

pub fn beside(io: Io, allocator: Allocator, name: []const u8) ![]u8 {
	var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	const path = try std.fmt.allocPrint(allocator, "{s}/{s}", .{ std.fs.path.dirname(selfExe(io, &buffer)) orelse ".", name });
	if (exists(io, path)) return path;
	allocator.free(path);
	return allocator.dupe(u8, name);
}

test "a program that is not beside this one is left to the search path" {
	const name = try beside(std.testing.io, std.testing.allocator, "yudae-no-such-binary");
	defer std.testing.allocator.free(name);
	try std.testing.expectEqualStrings("yudae-no-such-binary", name);
}

test "the running binary path is resolved, not left as /proc/self/exe" {
	var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	const path = selfExe(std.testing.io, &buffer);

	try std.testing.expect(path.len > 0);
	try std.testing.expect(std.mem.startsWith(u8, path, "/"));
	try std.testing.expect(!std.mem.eql(u8, path, "/proc/self/exe"));
}

pub fn runtimeDir(io: Io, allocator: Allocator) []const u8 {
	return env(io, allocator, "XDG_RUNTIME_DIR") orelse "/tmp";
}

pub fn socketPath(io: Io, allocator: Allocator) ![]u8 {
	return std.fmt.allocPrint(allocator, "{s}/yudaemond.sock", .{runtimeDir(io, allocator)});
}

pub fn stateHome(io: Io, allocator: Allocator) []const u8 {
	if (env(io, allocator, "XDG_STATE_HOME")) |dir| return dir;
	return std.fmt.allocPrint(allocator, "{s}/.local/state", .{home(io, allocator)}) catch "/tmp";
}

pub fn configHome(io: Io, allocator: Allocator) []const u8 {
	if (env(io, allocator, "XDG_CONFIG_HOME")) |dir| return dir;
	return std.fmt.allocPrint(allocator, "{s}/.config", .{home(io, allocator)}) catch "/tmp";
}

pub fn dataHome(io: Io, allocator: Allocator) []const u8 {
	if (env(io, allocator, "XDG_DATA_HOME")) |dir| return dir;
	return std.fmt.allocPrint(allocator, "{s}/.local/share", .{home(io, allocator)}) catch "/tmp";
}

pub fn cacheHome(io: Io, allocator: Allocator) []const u8 {
	if (env(io, allocator, "XDG_CACHE_HOME")) |dir| return dir;
	return std.fmt.allocPrint(allocator, "{s}/.cache", .{home(io, allocator)}) catch "/tmp";
}

pub fn writeFile(io: Io, path: []const u8, body: []const u8) !void {
	try std.Io.Dir.cwd().createDirPath(io, std.fs.path.dirname(path) orelse ".");

	var file = try std.Io.Dir.cwd().createFile(io, path, .{ .truncate = true });
	file.writeStreamingAll(io, body) catch {};
	file.close(io);
}

pub fn writeFileAtomic(io: Io, allocator: Allocator, path: []const u8, body: []const u8) !void {
	try std.Io.Dir.cwd().createDirPath(io, std.fs.path.dirname(path) orelse ".");
	const temp = try std.fmt.allocPrint(allocator, "{s}.tmp", .{path});
	defer allocator.free(temp);

	var file = try std.Io.Dir.cwd().createFile(io, temp, .{ .truncate = true });
	const written = file.writeStreamingAll(io, body);
	file.close(io);
	written catch |err| {
		std.Io.Dir.cwd().deleteFile(io, temp) catch {};
		return err;
	};

	try std.Io.Dir.cwd().rename(temp, std.Io.Dir.cwd(), path, io);
}

test "a file write makes the folders it needs" {
	const io = std.testing.io;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const path = try std.fmt.allocPrint(std.testing.allocator, ".zig-cache/tmp/{s}/a/b/name.txt", .{tmp.sub_path});
	defer std.testing.allocator.free(path);

	try writeFile(io, path, "hello\n");

	const body = try readFile(io, std.testing.allocator, path);
	defer std.testing.allocator.free(body);

	try std.testing.expectEqualStrings("hello\n", body);
}

test "env reads a known variable" {
	const block = "HOME=/home/a\x00PATH=/usr/bin\x00EMPTY=\x00";

	try std.testing.expectEqualStrings("/home/a", envFrom(block, "HOME").?);
	try std.testing.expectEqualStrings("/usr/bin", envFrom(block, "PATH").?);
	try std.testing.expectEqualStrings("", envFrom(block, "EMPTY").?);
	try std.testing.expect(envFrom(block, "HOM") == null);
	try std.testing.expect(envFrom(block, "HOMEX") == null);
}

pub const ProcessInfo = struct {
	pid: i32,
	comm: [16]u8 = undefined,
	comm_len: usize = 0,
	rss_kb: i64,
	shared_kb: i64 = 0,
	ticks: i64,
	parent: i32 = 0,
	started: i64 = 0,

	pub fn name(self: *const ProcessInfo) []const u8 {
		return self.comm[0..self.comm_len];
	}
};

pub fn readProcess(io: Io, allocator: Allocator, pid: i32) ?ProcessInfo {
	const stat_path = std.fmt.allocPrint(allocator, "/proc/{d}/stat", .{pid}) catch return null;
	defer allocator.free(stat_path);

	const stat = readFile(io, allocator, stat_path) catch return null;
	defer allocator.free(stat);

	const close = std.mem.lastIndexOfScalar(u8, stat, ')') orelse return null;
	const name_start = std.mem.indexOfScalar(u8, stat, '(') orelse return null;
	const comm = stat[name_start + 1 .. close];

	var name_out: [16]u8 = @splat(0);
	const name_len = @min(comm.len, name_out.len);

	for (0..name_len) |i| name_out[i] = comm[i];

	const ticks = parseTicks(stat);

	const statm_path = std.fmt.allocPrint(allocator, "/proc/{d}/statm", .{pid}) catch return null;
	defer allocator.free(statm_path);

	const statm = readFile(io, allocator, statm_path) catch return null;
	defer allocator.free(statm);

	var sizes = std.mem.tokenizeAny(u8, statm, " \n");
	_ = sizes.next();
	const resident = std.fmt.parseInt(i64, sizes.next() orelse "0", 10) catch 0;
	const shared = std.fmt.parseInt(i64, sizes.next() orelse "0", 10) catch 0;

	return .{
		.pid = pid,
		.comm = name_out,
		.comm_len = name_len,
		.rss_kb = resident * 4,
		.shared_kb = shared * 4,
		.ticks = ticks,
		.parent = @intCast(statField(stat, 1)),
		.started = statField(stat, 19),
	};
}

fn parentPid(io: Io, allocator: Allocator, pid: i32) i32 {
	var buffer: [64]u8 = undefined;
	const path = std.fmt.bufPrint(&buffer, "/proc/{d}/stat", .{pid}) catch return 0;
	const body = readFile(io, allocator, path) catch return 0;
	defer allocator.free(body);

	const close = std.mem.lastIndexOfScalar(u8, body, ')') orelse return 0;
	var fields = std.mem.tokenizeScalar(u8, body[close + 1 ..], ' ');
	_ = fields.next();
	return std.fmt.parseInt(i32, fields.next() orelse return 0, 10) catch 0;
}

pub fn descends(io: Io, allocator: Allocator, ancestor: i32, pid: i32) bool {
	if (ancestor <= 0) return false;
	var current = pid;
	var depth: usize = 0;
	while (current > 1 and depth < 64) : (depth += 1) {
		if (current == ancestor) return true;
		current = parentPid(io, allocator, current);
	}
	return false;
}

pub fn listProcesses(io: Io, allocator: Allocator) ![]ProcessInfo {
	var dir = std.Io.Dir.cwd().openDir(io, "/proc", .{ .iterate = true }) catch return &.{};
	defer dir.close(io);

	var out: std.ArrayList(ProcessInfo) = .empty;
	var it = dir.iterate();

	while (try it.next(io)) |entry| {
		const pid = std.fmt.parseInt(i32, entry.name, 10) catch continue;
		if (readProcess(io, allocator, pid)) |info| try out.append(allocator, info);
	}

	return out.toOwnedSlice(allocator);
}

pub fn threadTicks(io: Io, allocator: Allocator, pid: i32) i64 {
	const path = std.fmt.allocPrint(allocator, "/proc/{d}/task", .{pid}) catch return 0;
	defer allocator.free(path);

	var dir = std.Io.Dir.cwd().openDir(io, path, .{ .iterate = true }) catch return 0;
	defer dir.close(io);

	var total: i64 = 0;
	var it = dir.iterate();

	while (it.next(io) catch null) |entry| {
		_ = std.fmt.parseInt(i32, entry.name, 10) catch continue;

		const stat_path = std.fmt.allocPrint(allocator, "/proc/{d}/task/{s}/stat", .{ pid, entry.name }) catch continue;
		defer allocator.free(stat_path);

		const stat = readFile(io, allocator, stat_path) catch continue;
		defer allocator.free(stat);

		total += parseTicks(stat);
	}

	return total;
}

pub fn wakeups(io: Io, allocator: Allocator, pid: i32) i64 {
	const path = std.fmt.allocPrint(allocator, "/proc/{d}/task", .{pid}) catch return 0;
	defer allocator.free(path);

	var dir = std.Io.Dir.cwd().openDir(io, path, .{ .iterate = true }) catch return 0;
	defer dir.close(io);

	var total: i64 = 0;
	var it = dir.iterate();
	while (it.next(io) catch null) |entry| {
		_ = std.fmt.parseInt(u32, entry.name, 10) catch continue;
		const status_path = std.fmt.allocPrint(allocator, "{s}/{s}/status", .{ path, entry.name }) catch continue;
		defer allocator.free(status_path);
		const body = readFile(io, allocator, status_path) catch continue;
		defer allocator.free(body);
		var lines = std.mem.splitScalar(u8, body, '\n');
		while (lines.next()) |line| {
			if (!std.mem.startsWith(u8, line, "voluntary_ctxt_switches:")) continue;
			const value = std.mem.trim(u8, line["voluntary_ctxt_switches:".len..], " \t");
			total += std.fmt.parseInt(i64, value, 10) catch 0;
			break;
		}
	}
	return total;
}

pub fn parseTicks(stat: []const u8) i64 {
	const close = std.mem.lastIndexOfScalar(u8, stat, ')') orelse return 0;

	var fields = std.mem.tokenizeAny(u8, stat[close + 1 ..], " ");
	var index: usize = 0;
	var ticks: i64 = 0;

	while (fields.next()) |field| : (index += 1) {
		if (index == 11 or index == 12) ticks += std.fmt.parseInt(i64, field, 10) catch 0;
	}

	return ticks;
}

pub fn statField(stat: []const u8, wanted: usize) i64 {
	const close = std.mem.findScalarLast(u8, stat, ')') orelse return 0;
	var fields = std.mem.tokenizeScalar(u8, stat[close + 1 ..], ' ');
	for (0..wanted) |_| _ = fields.next() orelse return 0;
	return std.fmt.parseInt(i64, std.mem.trim(u8, fields.next() orelse return 0, "\n"), 10) catch 0;
}

pub fn devBytes(body: []const u8, iface: []const u8, download: bool) u64 {
	var total: u64 = 0;
	var lines = std.mem.splitScalar(u8, body, '\n');

	while (lines.next()) |raw| {
		const line = std.mem.trim(u8, raw, " \t\r");
		const colon = std.mem.indexOfScalar(u8, line, ':') orelse continue;
		const name = std.mem.trim(u8, line[0..colon], " \t");

		if (iface.len > 0 and !std.mem.eql(u8, name, iface)) continue;
		if (iface.len == 0 and (std.mem.eql(u8, name, "lo") or std.mem.startsWith(u8, name, "veth"))) continue;

		var fields = std.mem.tokenizeAny(u8, line[colon + 1 ..], " \t");
		var index: usize = 0;
		const wanted: usize = if (download) 0 else 8;

		while (fields.next()) |field| : (index += 1) {
			if (index == wanted) total += std.fmt.parseInt(u64, field, 10) catch 0;
		}
	}

	return total;
}

pub fn running(io: Io, allocator: Allocator, pid: i32) bool {
	if (pid <= 0) return false;
	var buffer: [64]u8 = undefined;
	const path = std.fmt.bufPrint(&buffer, "/proc/{d}/stat", .{pid}) catch return false;
	const body = readFile(io, allocator, path) catch return false;
	defer allocator.free(body);

	const close = std.mem.lastIndexOfScalar(u8, body, ')') orelse return false;
	if (close + 2 >= body.len) return false;
	return body[close + 2] != 'Z' and body[close + 2] != 'X';
}

pub fn rssKb(io: Io, allocator: Allocator, pid: i32) i64 {
	const info = readProcess(io, allocator, pid) orelse return 0;
	return info.rss_kb;
}

test "process info reads this process" {
	var threaded: std.Io.Threaded = .init(std.testing.allocator, .{});
	const io = threaded.io();

	var info = (readProcess(io, std.testing.allocator, @intCast(std.os.linux.getpid())) orelse return error.NoProcess);
	try std.testing.expect(info.rss_kb > 0);
	try std.testing.expect(info.name().len > 0);
}

test "a process descends from itself and its parent, not from a stranger" {
	const io = std.testing.io;
	const a = std.testing.allocator;
	const me: i32 = std.os.linux.getpid();
	const parent = parentPid(io, a, me);
	try std.testing.expect(descends(io, a, me, me));
	try std.testing.expect(parent <= 1 or descends(io, a, parent, me));
	try std.testing.expect(!descends(io, a, me, parent) and !descends(io, a, 0, me));
}
