const std = @import("std");
const proc = @import("proc.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const fallback = "cache/.shell";

/// The repo-relative folder the shell caches its state in.
pub fn cache(io: Io, allocator: Allocator) []const u8 {
	return join(io, allocator, "");
}

/// A file under the cache folder, `rel` being repo-relative to it.
pub fn cacheFile(io: Io, allocator: Allocator, rel: []const u8) []const u8 {
	if (std.fs.path.isAbsolute(rel)) return rel;
	return join(io, allocator, rel);
}

fn join(io: Io, allocator: Allocator, rel: []const u8) []const u8 {
	const repo = proc.repo(io, allocator);

	if (configured(io, allocator, repo)) |dir| {
		defer allocator.free(dir);
		return format(allocator, repo, dir, rel);
	}

	return format(allocator, repo, fallback, rel);
}

fn format(allocator: Allocator, repo: []const u8, dir: []const u8, rel: []const u8) []const u8 {
	if (rel.len == 0) return std.fmt.allocPrint(allocator, "{s}/{s}", .{ repo, dir }) catch "/nonexistent";
	return std.fmt.allocPrint(allocator, "{s}/{s}/{s}", .{ repo, dir, rel }) catch "/nonexistent";
}

fn configured(io: Io, allocator: Allocator, repo: []const u8) ?[]u8 {
	const file = std.fmt.allocPrint(allocator, "{s}/shell/config/paths.toml", .{repo}) catch return null;
	defer allocator.free(file);

	const body = proc.readFileOr(io, allocator, file);
	defer if (body.len > 0) allocator.free(body);

	return cacheDirValue(allocator, body);
}

pub fn cacheDirValue(allocator: Allocator, body: []const u8) ?[]u8 {
	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |line| {
		const trimmed = std.mem.trim(u8, line, " \t\r");
		if (!std.mem.startsWith(u8, trimmed, "cacheDir")) continue;

		const eq = std.mem.indexOfScalarPos(u8, trimmed, "cacheDir".len, '=') orelse continue;
		const raw = std.mem.trim(u8, trimmed[eq + 1 ..], " \t\r");
		if (raw.len < 2 or raw[0] != '"') return null;

		const end = std.mem.indexOfScalarPos(u8, raw, 1, '"') orelse return null;
		if (end == 1) return null;
		return allocator.dupe(u8, raw[1..end]) catch null;
	}

	return null;
}

test "cacheDir reads the configured value and ignores comments" {
	const allocator = std.testing.allocator;
	const body =
		\\# where shell state lives
		\\cacheDir = "state/shell"
		\\other = 1
	;

	const value = cacheDirValue(allocator, body) orelse return error.Missing;
	defer allocator.free(value);

	try std.testing.expectEqualStrings("state/shell", value);
}

test "cacheDir falls back when the file has no cacheDir" {
	try std.testing.expect(cacheDirValue(std.testing.allocator, "cacheDir = \"\"\n") == null);
}
