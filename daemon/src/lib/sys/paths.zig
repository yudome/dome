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
