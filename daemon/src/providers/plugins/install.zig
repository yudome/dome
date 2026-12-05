const std = @import("std");
const configmod = @import("../../lib/config/config.zig");
const exec = @import("../../lib/sys/exec.zig");
const proc = @import("../../lib/sys/proc.zig");
const manifest_mod = @import("../../lib/text/manifest.zig");
const build = @import("build.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const validId = @import("../../lib/text/ident.zig").validId;

pub const Cloned = struct {
	id: []const u8,
	dest: []const u8,
	body: []u8,
};

pub fn clone(io: Io, allocator: Allocator, arena: Allocator, data: []const u8, repo: []const u8, url: []const u8) !Cloned {
	if (url.len == 0 or url[0] == '-') return error.BadUrl;

	const base = try idFromUrl(arena, url);
	if (!validId(base)) return error.BadUrlId;

	const dest0 = try std.fmt.allocPrint(arena, "{s}/{s}", .{ data, base });
	if (proc.exists(io, dest0)) return error.AlreadyInstalled;
	try std.Io.Dir.cwd().createDirPath(io, data);

	const result = exec.run(io, allocator, &.{ "git", "clone", url, dest0 }) catch return error.CloneFailed;
	defer result.deinit(allocator);
	if (result.code != 0) return error.CloneFailed;

	var installed: []const u8 = dest0;
	errdefer std.Io.Dir.cwd().deleteTree(io, installed) catch {};

	const body = proc.readFile(io, allocator, try std.fmt.allocPrint(arena, "{s}/plugin.toml", .{dest0})) catch return error.NotAPlugin;
	errdefer allocator.free(body);

	const id = try manifestId(arena, body);
	if (!validId(id)) return error.BadManifestId;

	const repo_plugin = try std.fmt.allocPrint(arena, "{s}/{s}", .{ repo, id });
	if (proc.exists(io, repo_plugin)) return error.AlreadyInstalled;

	const dest = try std.fmt.allocPrint(arena, "{s}/{s}", .{ data, id });
	if (!std.mem.eql(u8, dest, dest0)) {
		if (proc.exists(io, dest)) return error.AlreadyInstalled;
		try std.Io.Dir.cwd().rename(dest0, std.Io.Dir.cwd(), dest, io);
		installed = dest;
	}

	return .{ .id = id, .dest = dest, .body = body };
}

pub fn pull(io: Io, allocator: Allocator, dir: []const u8) !void {
	const result = exec.run(io, allocator, &.{ "git", "-C", dir, "pull", "--ff-only" }) catch return error.UpdateFailed;
	defer result.deinit(allocator);
	if (result.code != 0) return error.UpdateFailed;
}

fn manifestId(arena: Allocator, body: []const u8) ![]const u8 {
	const cfg = configmod.Config.parse(arena, body) catch return error.BadManifest;
	return cfg.string("id", arena) orelse error.BadManifest;
}


fn idFromUrl(allocator: Allocator, url: []const u8) ![]u8 {
	var trimmed = std.mem.trimEnd(u8, url, "/");
	if (std.mem.endsWith(u8, trimmed, ".git")) trimmed = trimmed[0 .. trimmed.len - 4];
	const slash = std.mem.lastIndexOfScalar(u8, trimmed, '/') orelse std.mem.lastIndexOfScalar(u8, trimmed, ':') orelse return error.BadId;
	return allocator.dupe(u8, trimmed[slash + 1 ..]);
}


pub fn writeFileList(writer: *Writer, io: Io, allocator: Allocator, dir: []const u8) !void {
	var handle = try std.Io.Dir.cwd().openDir(io, dir, .{ .iterate = true });
	defer handle.close(io);

	var walker = try handle.walk(allocator);
	defer walker.deinit();

	try writer.writeByte('[');
	var count: usize = 0;

	while (try walker.next(io)) |entry| {
		if (entry.kind != .file or build.ignoredPath(entry.path)) continue;
		if (count == 200) break;

		if (count > 0) try writer.writeByte(',');
		try std.json.Stringify.encodeJsonString(entry.path, .{}, writer);
		count += 1;
	}

	try writer.writeByte(']');
}


test "a clone url yields the folder name" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	try std.testing.expectEqualStrings("blur", try idFromUrl(arena.allocator(), "https://x.org/a/blur.git/"));
	try std.testing.expectEqualStrings("blur", try idFromUrl(arena.allocator(), "git@x.org:blur"));
	try std.testing.expectError(error.BadUrl, clone(std.testing.io, std.testing.allocator, arena.allocator(), "/nope", "/nope", "-x"));
}
