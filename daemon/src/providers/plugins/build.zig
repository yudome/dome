const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const exec = @import("../../lib/sys/exec.zig");
const proc = @import("../../lib/sys/proc.zig");
const manifest_mod = @import("../../lib/text/manifest.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Manifest = manifest_mod.Manifest;

const SourceFile = struct {
	path: []const u8,
	digest: [32]u8,
};

pub fn ignoredPath(path: []const u8) bool {
	return std.mem.indexOf(u8, path, ".git/") != null or
		std.mem.startsWith(u8, path, ".git") or
		std.mem.indexOf(u8, path, ".zig-cache/") != null;
}

fn tail(arena: Allocator, text: []const u8) ![]const u8 {
	const trimmed = std.mem.trim(u8, text, " \t\r\n");
	if (trimmed.len <= 1200) return arena.dupe(u8, trimmed);

	return arena.dupe(u8, trimmed[trimmed.len - 1200 ..]);
}

pub fn runStamped(io: Io, allocator: Allocator, hyprland: []const u8, failure: *[]const u8, arena: Allocator, manifest: Manifest, dir: []const u8, out: []const u8) !void {
	try run(io, allocator, failure, arena, manifest, dir, out);

	const expected = try stamp(io, allocator, hyprland, arena, dir);
	try proc.writeFileAtomic(io, allocator, try std.fmt.allocPrint(arena, "{s}/stamp", .{out}), expected);
}

pub fn run(io: Io, allocator: Allocator, failure: *[]const u8, arena: Allocator, manifest: Manifest, dir: []const u8, out: []const u8) !void {
	failure.* = &.{};
	std.Io.Dir.cwd().deleteTree(io, out) catch {};
	try std.Io.Dir.cwd().createDirPath(io, out);

	if (manifest.build.len == 0) return copyProvides(io, failure, arena, manifest, dir, out);

	var map = std.process.Environ.Map.init(allocator);
	defer map.deinit();
	try putEnviron(io, allocator, &map);
	try map.put("OUT", out);

	const result = exec.runWith(io, allocator, &.{ "sh", "-c", manifest.build }, .{ .cwd = dir, .env = &map }) catch |err| {
		failure.* = try std.fmt.allocPrint(arena, "{s}", .{@errorName(err)});
		return error.BuildFailed;
	};
	defer result.deinit(allocator);

	if (result.code != 0) {
		failure.* = try tail(arena, if (result.err.len > 0) result.err else result.out);
		return error.BuildFailed;
	}

	for (manifest.provides) |item| {
		const path = try std.fmt.allocPrint(arena, "{s}/{s}", .{ out, item });
		_ = std.Io.Dir.cwd().statFile(io, path, .{}) catch {
			failure.* = try std.fmt.allocPrint(arena, "build did not write {s}", .{item});
			return error.MissingProvides;
		};
	}
}

/// A plugin with no `build` ships its `provides` as they are.
fn copyProvides(io: Io, failure: *[]const u8, arena: Allocator, manifest: Manifest, dir: []const u8, out: []const u8) !void {
	for (manifest.provides) |item| {
		const from = try std.fs.path.join(arena, &.{ dir, item });
		const to = try std.fs.path.join(arena, &.{ out, item });
		if (std.fs.path.dirname(to)) |parent| try std.Io.Dir.cwd().createDirPath(io, parent);
		std.Io.Dir.cwd().copyFile(from, std.Io.Dir.cwd(), to, io, .{}) catch {
			failure.* = try std.fmt.allocPrint(arena, "missing {s}", .{item});
			return error.MissingProvides;
		};
	}
}

fn putEnviron(io: Io, allocator: Allocator, map: *std.process.Environ.Map) !void {
	const block = proc.environ(io, allocator) orelse return;
	var it = std.mem.splitScalar(u8, block, 0);

	while (it.next()) |entry| {
		const at = std.mem.indexOfScalar(u8, entry, '=') orelse continue;
		try map.put(entry[0..at], entry[at + 1 ..]);
	}
}

/// A plugin only loads into the Hyprland whose API hash it was built
/// against, and that hash carries these libraries' versions too: a distro
/// rebuild of the same Hyprland version against newer ones needs a rebuild.
pub fn stamp(io: Io, allocator: Allocator, hyprland: []const u8, arena: Allocator, dir: []const u8) ![]u8 {
	const digest = try hashSource(io, allocator, arena, dir);
	const hex = std.fmt.bytesToHex(digest, .lower);
	return std.fmt.allocPrint(arena, "{s}\n{s}\n{s}\n", .{ hyprland, abiVersions(io, allocator, arena), hex });
}

fn abiVersions(io: Io, allocator: Allocator, arena: Allocator) []const u8 {
	if (proc.env(io, allocator, "DOME_HYPRLAND")) |package| return package;
	const result = exec.run(io, allocator, &.{ "pkg-config", "--modversion", "aquamarine", "hyprutils", "hyprgraphics", "hyprcursor", "hyprlang" }) catch return "";
	defer result.deinit(allocator);
	if (result.code != 0) return "";

	const joined = arena.dupe(u8, std.mem.trim(u8, result.out, " \t\r\n")) catch return "";
	std.mem.replaceScalar(u8, joined, '\n', ' ');
	return joined;
}

fn hashSource(io: Io, allocator: Allocator, arena: Allocator, dir: []const u8) ![32]u8 {
	var handle = try std.Io.Dir.cwd().openDir(io, dir, .{ .iterate = true });
	defer handle.close(io);

	var walker = try handle.walk(allocator);
	defer walker.deinit();

	var files: std.ArrayListUnmanaged(SourceFile) = .empty;

	while (try walker.next(io)) |entry| {
		if (entry.kind != .file) continue;
		if (ignoredPath(entry.path)) continue;

		const body = try entry.dir.readFileAlloc(io, entry.basename, allocator, .limited(4 * 1024 * 1024));
		defer allocator.free(body);

		var digest: [32]u8 = undefined;
		std.crypto.hash.sha2.Sha256.hash(body, &digest, .{});

		try files.append(arena, .{ .path = try arena.dupe(u8, entry.path), .digest = digest });
	}

	sortmod.stable(SourceFile, files.items, {}, struct {
		fn less(_: void, a: SourceFile, b: SourceFile) bool {
			return std.mem.order(u8, a.path, b.path) == .lt;
		}
	}.less);

	var hash = std.crypto.hash.sha2.Sha256.init(.{});
	for (files.items) |file| {
		hash.update(file.path);
		hash.update(&.{0});
		hash.update(&file.digest);
	}

	return hash.finalResult();
}

test "a failed build reports its tail and ignored paths skip git" {
	try std.testing.expect(ignoredPath(".git/config") and !ignoredPath("src/main.cpp"));
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const long = try arena.allocator().alloc(u8, 2000);
	@memset(long, 'x');
	try std.testing.expectEqual(@as(usize, 1200), (try tail(arena.allocator(), long)).len);
}
