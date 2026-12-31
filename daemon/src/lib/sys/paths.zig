const std = @import("std");
const proc = @import("proc.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

/// `$XDG_STATE_HOME/yudae`, for what survives a restart.
pub fn stateDir(io: Io, allocator: Allocator) []const u8 {
	return std.fmt.allocPrint(allocator, "{s}/yudae", .{proc.stateHome(io, allocator)}) catch "/nonexistent";
}

/// `$XDG_CACHE_HOME/yudae`, for what can be rebuilt.
pub fn cacheDir(io: Io, allocator: Allocator) []const u8 {
	return std.fmt.allocPrint(allocator, "{s}/yudae", .{proc.cacheHome(io, allocator)}) catch "/nonexistent";
}

/// `/var/tmp/yudae-lockscreen/<machine-id>`, the folder the greeter user can read.
pub fn profileDir(io: Io, allocator: Allocator) []const u8 {
	const raw = proc.readFile(io, allocator, "/etc/machine-id") catch return profile_fallback;
	defer allocator.free(raw);
	const id = std.mem.trim(u8, raw, " \n\r\t");
	if (id.len == 0) return profile_fallback;
	return std.fmt.allocPrint(allocator, "{s}/{s}", .{ profile_root, id }) catch profile_fallback;
}

const profile_root = "/var/tmp/yudae-lockscreen";
const profile_fallback = "/var/tmp/yudae-lockscreen/local";

/// A file under the state folder, `rel` being relative to it.
pub fn stateFile(io: Io, allocator: Allocator, rel: []const u8) []const u8 {
	if (std.fs.path.isAbsolute(rel)) return rel;
	return join(allocator, stateDir(io, allocator), rel);
}

/// A file under the cache folder, `rel` being relative to it.
pub fn cacheFile(io: Io, allocator: Allocator, rel: []const u8) []const u8 {
	if (std.fs.path.isAbsolute(rel)) return rel;
	return join(allocator, cacheDir(io, allocator), rel);
}

/// A file under `$XDG_DATA_HOME/yudae`, for what the user would miss.
pub fn dataFile(io: Io, allocator: Allocator, rel: []const u8) []const u8 {
	return std.fmt.allocPrint(allocator, "{s}/yudae/{s}", .{ proc.dataHome(io, allocator), rel }) catch "/nonexistent";
}

pub fn settingsDir(io: Io, allocator: Allocator) []const u8 {
	return pickSettings(allocator, proc.env(io, allocator, "DOME_SETTINGS") orelse "", proc.repo(io, allocator));
}

fn pickSettings(allocator: Allocator, set: []const u8, repo: []const u8) []const u8 {
	return if (set.len > 0) allocator.dupe(u8, set) catch "/nonexistent" else join(allocator, repo, "settings");
}

pub fn runsDir(io: Io, allocator: Allocator) []const u8 {
	return pickRuns(allocator, proc.env(io, allocator, "DOTFILES_VM_RUNS") orelse "", proc.repo(io, allocator), stateDir(io, allocator));
}

fn pickRuns(allocator: Allocator, set: []const u8, repo: []const u8, state: []const u8) []const u8 {
	if (set.len > 0) return allocator.dupe(u8, set) catch "/nonexistent";
	const repo_z = allocator.dupeSentinel(u8, repo, 0) catch return "/nonexistent";
	defer allocator.free(repo_z);
	return if (std.c.access(repo_z.ptr, std.c.W_OK) == 0) join(allocator, repo, "vm/runs") else join(allocator, state, "vms");
}

pub fn dataDirs(io: Io, allocator: Allocator) []const u8 {
	const set = proc.env(io, allocator, "XDG_DATA_DIRS") orelse "";
	return if (set.len > 0) set else "/usr/local/share:/usr/share:/run/current-system/sw/share";
}

pub fn shared(io: Io, allocator: Allocator, rel: []const u8) ?[]const u8 {
	return sharedIn(io, allocator, dataDirs(io, allocator), rel);
}

fn sharedIn(io: Io, allocator: Allocator, dirs: []const u8, rel: []const u8) ?[]const u8 {
	var parts = std.mem.tokenizeScalar(u8, dirs, ':');
	while (parts.next()) |dir| {
		const path = std.fmt.allocPrint(allocator, "{s}/{s}", .{ dir, rel }) catch return null;
		if (proc.exists(io, path)) return path;
		allocator.free(path);
	}
	return null;
}

test "settings and runs leave the repo when they are told to or the repo is read-only" {
	const io = std.testing.io;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const repo = try tmp.dir.realPathFileAlloc(io, ".", a);

	try std.testing.expectEqualStrings("/s", pickSettings(a, "/s", repo));
	try std.testing.expectEqualStrings(join(a, repo, "settings"), pickSettings(a, "", repo));
	try std.testing.expectEqualStrings("/r", pickRuns(a, "/r", repo, "/state"));
	try std.testing.expectEqualStrings(join(a, repo, "vm/runs"), pickRuns(a, "", repo, "/state"));
	try std.testing.expectEqualStrings("/state/vms", pickRuns(a, "", "/nonexistent", "/state"));
}

test "a shared file comes from the first data folder that has it" {
	const io = std.testing.io;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	try tmp.dir.createDirPath(io, "two/mime");
	const dirs = try std.fmt.allocPrint(a, "{s}/one:{s}/two", .{ root, root });
	try std.testing.expectEqualStrings(try std.fmt.allocPrint(a, "{s}/two/mime", .{root}), sharedIn(io, a, dirs, "mime").?);
	try std.testing.expect(sharedIn(io, a, dirs, "sounds") == null);
}

fn join(allocator: Allocator, dir: []const u8, rel: []const u8) []const u8 {
	return std.fmt.allocPrint(allocator, "{s}/{s}", .{ dir, rel }) catch "/nonexistent";
}

test "the profile folder carries the machine id" {
	const io = std.testing.io;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const dir = profileDir(io, arena.allocator());
	try std.testing.expect(std.mem.startsWith(u8, dir, "/var/tmp/yudae-lockscreen/"));
	try std.testing.expect(dir.len > "/var/tmp/yudae-lockscreen/".len);
}

test "state and cache files sit under their XDG home" {
	const io = std.testing.io;

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	const state = stateFile(io, allocator, "hypr/plugins.lua");
	const cache = cacheFile(io, allocator, "launcher/usage.txt");

	try std.testing.expect(std.fs.path.isAbsolute(state));
	try std.testing.expect(std.mem.indexOf(u8, state, "/yudae/hypr/plugins.lua") != null);
	try std.testing.expect(std.fs.path.isAbsolute(cache));
	try std.testing.expect(std.mem.indexOf(u8, cache, "/yudae/launcher/usage.txt") != null);
}
