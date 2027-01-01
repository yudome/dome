const std = @import("std");

pub const stills = [_][]const u8{ ".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp", ".avif", ".jxl", ".tiff" };
pub const videos = [_][]const u8{ ".mp4", ".webm", ".mkv", ".mov" };

pub const Raw = extern struct {
	px: ?[*]u8 = null,
	w: c_int = 0,
	h: c_int = 0,
};

pub extern fn wr_decode(path: [*:0]const u8, want_w: c_int, want_h: c_int, out: *Raw) c_int;
pub extern fn wr_image_free(img: *Raw) void;
pub extern fn wr_cover_scale(img: *const Raw, w: c_int, h: c_int, dst: [*]u8) c_int;

pub const Decoded = struct {
	width: usize,
	height: usize,
	rgba: []u8,

	pub fn deinit(self: Decoded, allocator: std.mem.Allocator) void {
		allocator.free(self.rgba);
	}
};

pub fn decodeSized(allocator: std.mem.Allocator, path: []const u8, want_w: u32, want_h: u32) !Decoded {
	const zpath = try allocator.dupeSentinel(u8, path, 0);
	defer allocator.free(zpath);

	var raw: Raw = .{};
	if (wr_decode(zpath.ptr, @intCast(want_w), @intCast(want_h), &raw) != 0) return error.DecodeFailed;
	defer wr_image_free(&raw);

	if (raw.px == null or raw.w <= 0 or raw.h <= 0) return error.BadImage;
	const width: usize = @intCast(raw.w);
	const height: usize = @intCast(raw.h);

	return .{ .width = width, .height = height, .rgba = try allocator.dupe(u8, raw.px.?[0 .. width * height * 4]) };
}

pub fn decode(allocator: std.mem.Allocator, path: []const u8) !Decoded {
	return decodeSized(allocator, path, 0, 0);
}

fn hasExt(name: []const u8, list: []const []const u8) bool {
	const dot = std.mem.findScalarLast(u8, name, '.') orelse return false;
	for (list) |ext| {
		if (std.ascii.eqlIgnoreCase(name[dot..], ext)) return true;
	}
	return false;
}

pub fn isVideo(name: []const u8) bool {
	return hasExt(name, &videos);
}

pub fn supported(name: []const u8) bool {
	return hasExt(name, &stills) or isVideo(name);
}

test "one table tells stills from videos" {
	try std.testing.expect(supported("a.PNG") and supported("b.mkv") and !supported("c.txt") and !supported("noext"));
	try std.testing.expect(isVideo("x.WEBM") and !isVideo("x.png"));
}
