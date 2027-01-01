const std = @import("std");

const Allocator = std.mem.Allocator;
const flate = std.compress.flate;

const signature = [_]u8{ 0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a };

pub const Tag = struct { []const u8, []const u8 };

pub fn encodeRgba(allocator: Allocator, width: usize, height: usize, stride: usize, channels: usize, data: []const u8) ![]u8 {
	return encodeTagged(allocator, width, height, stride, channels, data, &.{});
}

pub fn encodeTagged(allocator: Allocator, width: usize, height: usize, stride: usize, channels: usize, data: []const u8, tags: []const Tag) ![]u8 {
	if (width == 0 or height == 0 or channels < 3 or channels > 4) return error.BadImage;
	if (stride < width * channels or data.len < stride * (height - 1) + width * channels) return error.BadImage;

	const raw = try allocator.alloc(u8, height * (1 + width * 4));
	defer allocator.free(raw);

	var at: usize = 0;
	for (0..height) |y| {
		raw[at] = 1;
		at += 1;

		var left: [4]u8 = @splat(0);
		for (0..width) |x| {
			const pixel = data[y * stride + x * channels ..];
			const alpha = if (channels == 4) pixel[3] else 255;

			raw[at] = pixel[0] -% left[0];
			raw[at + 1] = pixel[1] -% left[1];
			raw[at + 2] = pixel[2] -% left[2];
			raw[at + 3] = alpha -% left[3];
			left = .{ pixel[0], pixel[1], pixel[2], alpha };
			at += 4;
		}
	}

	var window: [flate.max_window_len]u8 = undefined;
	var compressed: std.Io.Writer.Allocating = try .initCapacity(allocator, 64 * 1024);
	defer compressed.deinit();

	var compress = try flate.Compress.init(&compressed.writer, &window, .zlib, .fastest);
	try compress.writer.writeAll(raw);
	try compress.finish();

	var out: std.ArrayList(u8) = .empty;
	errdefer out.deinit(allocator);

	try out.appendSlice(allocator, &signature);

	var header: [13]u8 = @splat(0);
	std.mem.writeInt(u32, header[0..4], @intCast(width), .big);
	std.mem.writeInt(u32, header[4..8], @intCast(height), .big);
	header[8] = 8;
	header[9] = 6;
	try chunk(allocator, &out, "IHDR", &header);
	for (tags) |tag| {
		const body = try std.mem.concat(allocator, u8, &.{ tag[0], "\x00", tag[1] });
		defer allocator.free(body);
		try chunk(allocator, &out, "tEXt", body);
	}
	try chunk(allocator, &out, "IDAT", compressed.written());
	try chunk(allocator, &out, "IEND", &.{});

	return out.toOwnedSlice(allocator);
}

fn chunk(allocator: Allocator, out: *std.ArrayList(u8), kind: *const [4]u8, body: []const u8) !void {
	var length: [4]u8 = undefined;
	std.mem.writeInt(u32, &length, @intCast(body.len), .big);
	try out.appendSlice(allocator, &length);

	var crc = std.hash.Crc32.init();
	crc.update(kind);
	crc.update(body);

	try out.appendSlice(allocator, kind);
	try out.appendSlice(allocator, body);

	var sum: [4]u8 = undefined;
	std.mem.writeInt(u32, &sum, crc.final(), .big);
	try out.appendSlice(allocator, &sum);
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

fn idat(png: []const u8) ![]const u8 {
	var chunks: Chunks = .{ .png = png };
	while (chunks.next()) |item| if (std.mem.eql(u8, item.kind, "IDAT")) return item.body;
	return error.NoIdat;
}

test "a png has its signature, a header and a closing chunk" {
	const pixels = [_]u8{ 255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9 };
	const out = try encodeRgba(std.testing.allocator, 2, 2, 6, 3, &pixels);
	defer std.testing.allocator.free(out);

	try std.testing.expectEqualSlices(u8, &signature, out[0..8]);
	try std.testing.expectEqualStrings("IHDR", out[12..16]);
	try std.testing.expectEqual(@as(u32, 2), std.mem.readInt(u32, out[16..20], .big));
	try std.testing.expectEqualStrings("IEND", out[out.len - 8 .. out.len - 4]);
}

test "the sub filter and zlib round trip back to the original pixels" {
	const width = 5;
	const height = 4;
	const pixels = [_]u8{
		0, 10, 20, 255, 30, 40, 50, 255, 60, 70, 80, 255, 90, 100, 110, 255, 120, 130, 140, 255,
		1, 2, 3, 4, 200, 199, 198, 197, 7, 8, 9, 10, 250, 240, 230, 220, 33, 44, 55, 66,
		255, 255, 255, 255, 0, 0, 0, 0, 128, 128, 128, 128, 64, 32, 16, 8, 5, 6, 7, 8,
		9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 255, 254, 253, 252, 251, 250, 249, 248, 247, 246,
	};

	const out = try encodeRgba(std.testing.allocator, width, height, width * 4, 4, &pixels);
	defer std.testing.allocator.free(out);

	var input: std.Io.Reader = .fixed(try idat(out));
	var window: [flate.max_window_len]u8 = undefined;
	var decompress: flate.Decompress = .init(&input, .zlib, &window);

	var decoded: std.Io.Writer.Allocating = .init(std.testing.allocator);
	defer decoded.deinit();
	_ = try decompress.reader.streamRemaining(&decoded.writer);

	const raw = decoded.written();
	try std.testing.expectEqual(height * (1 + width * 4), raw.len);

	var at: usize = 0;
	for (0..height) |y| {
		try std.testing.expectEqual(@as(u8, 1), raw[at]);
		at += 1;

		var left: [4]u8 = @splat(0);
		for (0..width) |x| {
			const source = y * width * 4 + x * 4;
			var restored: [4]u8 = undefined;

			for (0..4) |channel| {
				restored[channel] = raw[at + x * 4 + channel] +% left[channel];
				try std.testing.expectEqual(pixels[source + channel], restored[channel]);
			}

			left = restored;
		}

		at += width * 4;
	}
}
