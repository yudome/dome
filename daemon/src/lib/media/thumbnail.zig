const std = @import("std");
const image = @import("image.zig");
const png = @import("png.zig");
const proc = @import("../sys/proc.zig");
const entry = @import("../desktop/entry.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const px = 256;

extern fn wr_cover_scale(img: *const image.Raw, w: c_int, h: c_int, dst: [*]u8) c_int;

pub fn get(io: Io, arena: Allocator, cache: []const u8, path: []const u8, mtime_s: i64) ![]const u8 {
	if (std.mem.startsWith(u8, path, cache) or !image.supported(path)) return error.NoThumbnail;
	const uri = try entry.fileUri(arena, path);
	const stamp = try std.fmt.allocPrint(arena, "{d}", .{mtime_s});
	const dir = try std.fmt.allocPrint(arena, "{s}/large", .{cache});
	const file = try std.fmt.allocPrint(arena, "{s}/{s}", .{ dir, &name(uri) });
	if (proc.readFile(io, arena, file)) |body| {
		if (std.mem.eql(u8, png.text(body, "Thumb::MTime") orelse "", stamp)) return file;
	} else |_| {}

	const full = image.decodeSized(arena, path, px, px) catch return error.NoThumbnail;
	const size = fit(full.width, full.height);
	const small = try arena.alloc(u8, size[0] * size[1] * 4);
	const raw: image.Raw = .{ .px = full.rgba.ptr, .w = @intCast(full.width), .h = @intCast(full.height) };
	if (wr_cover_scale(&raw, @intCast(size[0]), @intCast(size[1]), small.ptr) != 0) return error.NoThumbnail;
	const body = try png.encodeTagged(arena, size[0], size[1], size[0] * 4, 4, small, &.{ .{ "Thumb::URI", uri }, .{ "Thumb::MTime", stamp } });

	const private: Io.File.Permissions = .fromMode(0o700);
	_ = try Io.Dir.cwd().createDirPathStatus(io, dir, private);
	var random: [8]u8 = undefined;
	io.random(&random);
	const part = try std.fmt.allocPrint(arena, "{s}/.{x}.part", .{ dir, &random });
	errdefer Io.Dir.cwd().deleteFile(io, part) catch {};
	try Io.Dir.cwd().writeFile(io, .{ .sub_path = part, .data = body, .flags = .{ .exclusive = true, .permissions = .fromMode(0o600) } });
	try Io.Dir.cwd().rename(part, Io.Dir.cwd(), file, io);
	return file;
}

fn name(uri: []const u8) [36]u8 {
	var digest: [16]u8 = undefined;
	std.crypto.hash.Md5.hash(uri, &digest, .{});
	return (std.fmt.bytesToHex(digest, .lower) ++ ".png").*;
}

fn fit(width: usize, height: usize) [2]usize {
	const longest = @max(width, height);
	if (longest <= px) return .{ width, height };
	return .{ @max(1, width * px / longest), @max(1, height * px / longest) };
}

test "a thumbnail lands where other programs look and is redone when the file changes" {
	const io = std.testing.io;
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	try std.testing.expectEqualStrings("c6ee772d9e49320e97ec29a7eb5b1697.png", &name("file:///home/jens/photos/me.png"));
	try std.testing.expectEqual([2]usize{ 256, 1 }, fit(5000, 3));

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	const pixels = try a.alloc(u8, 512 * 128 * 4);
	@memset(pixels, 200);
	try tmp.dir.writeFile(io, .{ .sub_path = "a b.png", .data = try png.encodeRgba(a, 512, 128, 512 * 4, 4, pixels) });
	const cache = try std.fmt.allocPrint(a, "{s}/thumbs", .{root});
	const source = try std.fmt.allocPrint(a, "{s}/a b.png", .{root});
	const made = try get(io, a, cache, source, 7);
	const back = try image.decode(a, made);
	try std.testing.expect(back.width == 256 and back.height == 64);
	try std.testing.expectEqualStrings("7", png.text(try proc.readFile(io, a, made), "Thumb::MTime").?);
	_ = try get(io, a, cache, source, 8);
	try std.testing.expectEqualStrings("8", png.text(try proc.readFile(io, a, made), "Thumb::MTime").?);
	try std.testing.expectError(error.NoThumbnail, get(io, a, cache, made, 1));
}
