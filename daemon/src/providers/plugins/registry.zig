const std = @import("std");
const exec = @import("../../lib/sys/exec.zig");
const proc = @import("../../lib/sys/proc.zig");
const manifest_mod = @import("../../lib/text/manifest.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

fn isDir(io: Io, path: []const u8) bool {
	var dir = std.Io.Dir.cwd().openDir(io, path, .{}) catch return false;
	dir.close(io);
	return true;
}

pub fn findDir(io: Io, arena: Allocator, repo: []const u8, data: []const u8, id: []const u8) ?[]const u8 {
	for ([_][]const u8{ repo, data }) |root| {
		const candidate = std.fmt.allocPrint(arena, "{s}/{s}", .{ root, id }) catch return null;
		if (isDir(io, candidate)) return candidate;
	}
	return null;
}

pub const Found = struct {
	dir: []const u8,
	manifest: manifest_mod.Manifest,
};

pub fn readManifest(io: Io, allocator: Allocator, arena: Allocator, repo: []const u8, data: []const u8, id: []const u8) !Found {
	const dir = findDir(io, arena, repo, data, id) orelse return error.MissingFolder;
	const body = try proc.readFile(io, allocator, try std.fmt.allocPrint(arena, "{s}/plugin.toml", .{dir}));
	defer allocator.free(body);
	return .{ .dir = dir, .manifest = try manifest_mod.parseManifest(arena, id, body) };
}

pub fn gitHead(io: Io, allocator: Allocator, arena: Allocator, dir: []const u8) []const u8 {
	const result = exec.run(io, allocator, &.{ "git", "-C", dir, "rev-parse", "HEAD" }) catch return "";
	defer result.deinit(allocator);
	if (result.code != 0) return "";

	return arena.dupe(u8, std.mem.trim(u8, result.out, " \t\r\n")) catch "";
}

pub fn recordCommit(io: Io, allocator: Allocator, arena: Allocator, path: []const u8, commit: []const u8) !void {
	if (commit.len == 0) return;
	try proc.writeFileAtomic(io, allocator, path, try std.fmt.allocPrint(arena, "{s}\n", .{commit}));
}

pub fn readCommit(io: Io, allocator: Allocator, arena: Allocator, path: []const u8) []const u8 {
	const body = proc.readFile(io, allocator, path) catch return "";
	defer allocator.free(body);
	return arena.dupe(u8, std.mem.trim(u8, body, " \t\r\n")) catch "";
}

test "findDir prefers the repository folder over the installed one" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const io = std.testing.io;
	try tmp.dir.createDirPath(io, "repo/x");
	try tmp.dir.createDirPath(io, "data/x");
	try tmp.dir.createDirPath(io, "data/y");
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	const repo = try std.fmt.allocPrint(a, "{s}/repo", .{root});
	const data = try std.fmt.allocPrint(a, "{s}/data", .{root});
	try std.testing.expectEqualStrings(try std.fmt.allocPrint(a, "{s}/x", .{repo}), findDir(io, a, repo, data, "x").?);
	try std.testing.expectEqualStrings(try std.fmt.allocPrint(a, "{s}/y", .{data}), findDir(io, a, repo, data, "y").?);
	try std.testing.expect(findDir(io, a, repo, data, "z") == null);
}
