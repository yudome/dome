const std = @import("std");

pub const stills = [_][]const u8{ ".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp", ".avif", ".jxl", ".tiff" };
pub const videos = [_][]const u8{ ".mp4", ".webm", ".mkv", ".mov" };

fn hasExt(name: []const u8, list: []const []const u8) bool {
	const dot = std.mem.lastIndexOfScalar(u8, name, '.') orelse return false;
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
