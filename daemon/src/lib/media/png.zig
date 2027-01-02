const std = @import("std");

const Allocator = std.mem.Allocator;

const signature = [_]u8{ 0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a };

pub const Tag = struct { []const u8, []const u8 };

const CTag = extern struct {
	key: [*]const u8,
	key_len: usize,
	value: [*]const u8,
	value_len: usize,
};

extern fn dome_png_encode(data: [*]const u8, len: usize, width: usize, height: usize, stride: usize, channels: usize, tags: [*]const CTag, tag_count: usize, out: *?[*]u8, out_len: *usize) c_int;
extern fn dome_png_decode(data: [*]const u8, len: usize, out: *?[*]u8, out_w: *c_int, out_h: *c_int) c_int;
extern fn dome_image_free(ptr: [*]u8) void;

pub fn encodeRgba(allocator: Allocator, width: usize, height: usize, stride: usize, channels: usize, data: []const u8) ![]u8 {
	return encodeTagged(allocator, width, height, stride, channels, data, &.{});
}

pub fn encodeTagged(allocator: Allocator, width: usize, height: usize, stride: usize, channels: usize, data: []const u8, tags: []const Tag) ![]u8 {
	if (width == 0 or height == 0 or channels < 3 or channels > 4) return error.BadImage;
	if (stride < width * channels or data.len < stride * (height - 1) + width * channels) return error.BadImage;

	const ct = try allocator.alloc(CTag, tags.len);
	defer allocator.free(ct);
	for (tags, 0..) |tag, index| ct[index] = .{
		.key = tag[0].ptr,
		.key_len = tag[0].len,
		.value = tag[1].ptr,
		.value_len = tag[1].len,
	};

	var out: ?[*]u8 = null;
	var len: usize = 0;
	if (dome_png_encode(data.ptr, data.len, width, height, stride, channels, ct.ptr, tags.len, &out, &len) != 0) return error.BadImage;
	const ptr = out orelse return error.BadImage;
	const bytes = allocator.alloc(u8, len) catch |err| {
		dome_image_free(ptr);
		return err;
	};
	@memcpy(bytes, ptr[0..len]);
	dome_image_free(ptr);
	return bytes;
}

const Chunks = struct {
	png: []const u8,
	at: usize = signature.len,

	fn next(self: *Chunks) ?struct { kind: []const u8, body: []const u8 } {
		if (self.at + 12 > self.png.len) return null;
		const length = std.mem.readInt(u32, self.png[self.at..][0..4], .big);
		if (length > self.png.len - self.at - 12) {
			self.at = self.png.len;
			return null;
		}
		const kind = self.png[self.at + 4 ..][0..4];
		const body = self.png[self.at + 8 ..][0..length];
		self.at += 12 + length;
		return .{ .kind = kind, .body = body };
	}
};

pub fn text(png: []const u8, key: []const u8) ?[]const u8 {
	if (!std.mem.startsWith(u8, png, &signature)) return null;
	var chunks: Chunks = .{ .png = png };
	while (chunks.next()) |item| {
		if (!std.mem.eql(u8, item.kind, "tEXt")) continue;
		if (item.body.len <= key.len or !std.mem.startsWith(u8, item.body, key) or item.body[key.len] != 0) continue;
		return item.body[key.len + 1 ..];
	}
	return null;
}

test "a png has its signature, a header and a closing chunk" {
	const pixels = [_]u8{ 255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9 };
	const out = try encodeRgba(std.testing.allocator, 2, 2, 6, 3, &pixels);
	defer std.testing.allocator.free(out);

	try std.testing.expectEqualSlices(u8, &signature, out[0..8]);
	try std.testing.expectEqualStrings("IHDR", out[12..16]);
	try std.testing.expectEqualStrings("IEND", out[out.len - 8 .. out.len - 4]);
}

test "pixels, stride and tags round trip through the encoder" {
	const width = 5;
	const height = 4;
	const stride = width * 4 + 4;
	const pixels = [_]u8{
		0, 10, 20, 255, 30, 40, 50, 255, 60, 70, 80, 255, 90, 100, 110, 255, 120, 130, 140, 255, 1, 2, 3, 4,
		1, 2, 3, 4, 200, 199, 198, 197, 7, 8, 9, 10, 250, 240, 230, 220, 33, 44, 55, 66, 70, 80, 90, 100, 1, 2, 3, 4,
		255, 255, 255, 255, 0, 0, 0, 0, 128, 128, 128, 128, 64, 32, 16, 8, 5, 6, 7, 8, 9, 8, 7, 6, 1, 2, 3, 4,
		5, 4, 3, 2, 1, 0, 255, 254, 253, 252, 251, 250, 249, 248, 247, 246, 245, 244, 243, 242, 1, 2, 3, 4,
	};
	const tags = [_]Tag{
		.{ "Thumb::URI", "file:///a%20b" },
		.{ "Thumb::MTime", "12" },
	};
	const out = try encodeTagged(std.testing.allocator, width, height, stride, 4, &pixels, &tags);
	defer std.testing.allocator.free(out);

	try std.testing.expectEqualStrings("file:///a%20b", text(out, "Thumb::URI").?);
	try std.testing.expectEqualStrings("12", text(out, "Thumb::MTime").?);
	try std.testing.expect(text(out, "Missing") == null);

	var raw: ?[*]u8 = null;
	var ow: c_int = 0;
	var oh: c_int = 0;
	try std.testing.expectEqual(@as(c_int, 0), dome_png_decode(out.ptr, out.len, &raw, &ow, &oh));
	defer dome_image_free(raw.?);
	try std.testing.expectEqual(@as(c_int, width), ow);
	try std.testing.expectEqual(@as(c_int, height), oh);
	const got = raw.?[0 .. @as(usize, @intCast(ow)) * @as(usize, @intCast(oh)) * 4];
	var expected: [width * height * 4]u8 = undefined;
	for (0..height) |y| {
		@memcpy(expected[y * width * 4 ..][0 .. width * 4], pixels[y * stride ..][0 .. width * 4]);
	}
	try std.testing.expectEqualSlices(u8, &expected, got);
}
