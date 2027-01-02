const std = @import("std");

const Allocator = std.mem.Allocator;

const Raw = extern struct {
	px: ?[*]u8 = null,
	len: usize = 0,
	w: c_int = 0,
	h: c_int = 0,
	transform: c_int = 0,
	mark: u64 = 0,
};

extern fn cap_output(name: [*:0]const u8, paint_cursors: c_int, timeout_ms: c_int, out: *Raw, err: [*]u8, err_len: c_int) c_int;
extern fn cap_toplevel(identifier: [*:0]const u8, title: [*:0]const u8, app_id: [*:0]const u8, since: u64, wait_ms: c_int, timeout_ms: c_int, out: *Raw, err: [*]u8, err_len: c_int) c_int;
extern fn cap_free(img: *Raw) void;

const RawLive = opaque {};
extern fn cap_live_open(name: [*:0]const u8, err: [*]u8, err_len: c_int) ?*RawLive;
extern fn cap_live_name(live: *const RawLive) [*:0]const u8;
extern fn cap_live_next(live: *RawLive, timeout_ms: c_int, out: *Raw) c_int;
extern fn cap_live_close(live: *RawLive) void;

pub const Live = struct {
	raw: *RawLive,

	pub const Shot = struct { px: [*]const u8, w: c_int, h: c_int };
	pub const Next = union(enum) { nothing, resized, picture: Shot };

	pub fn open(allocator: Allocator, name: []const u8) !Live {
		const zname = try allocator.dupeSentinel(u8, name, 0);
		defer allocator.free(zname);
		var err: [256]u8 = @splat(0);
		return .{ .raw = cap_live_open(zname.ptr, &err, err.len) orelse {
			logFailure(&err);
			return error.CaptureFailed;
		} };
	}

	pub fn shown(self: Live) []const u8 {
		return std.mem.span(cap_live_name(self.raw));
	}

	pub fn next(self: Live, timeout_ms: u31) !Next {
		var raw: Raw = .{};
		return switch (cap_live_next(self.raw, timeout_ms, &raw)) {
			0 => .nothing,
			1 => if (raw.transform != 0) error.UnsupportedTransform else .{ .picture = .{ .px = raw.px.?, .w = raw.w, .h = raw.h } },
			2 => .resized,
			else => error.CaptureEnded,
		};
	}

	pub fn close(self: Live) void {
		cap_live_close(self.raw);
	}
};

pub const Image = struct {
	width: usize,
	height: usize,
	pixels: []u8,
	mark: u64 = 0,

	pub fn deinit(self: Image, allocator: Allocator) void {
		allocator.free(self.pixels);
	}
};

pub fn output(allocator: Allocator, name: []const u8, paint_cursors: bool, timeout_ms: u32) !Image {
	const zname = try allocator.dupeSentinel(u8, name, 0);
	defer allocator.free(zname);

	var raw: Raw = .{};
	var err: [256]u8 = @splat(0);
	return finish(allocator, &raw, &err, cap_output(zname.ptr, @intFromBool(paint_cursors), @intCast(timeout_ms), &raw, &err, err.len));
}

pub const Newer = struct { since: u64 = 0, wait_ms: u31 = 0 };

pub fn toplevel(allocator: Allocator, identifier: []const u8, title: []const u8, app_id: []const u8, newer: Newer, timeout_ms: u32) !Image {
	const zidentifier = try allocator.dupeSentinel(u8, identifier, 0);
	defer allocator.free(zidentifier);
	const ztitle = try allocator.dupeSentinel(u8, title, 0);
	defer allocator.free(ztitle);
	const zapp = try allocator.dupeSentinel(u8, app_id, 0);
	defer allocator.free(zapp);

	var raw: Raw = .{};
	var err: [256]u8 = @splat(0);
	return finish(allocator, &raw, &err, cap_toplevel(zidentifier.ptr, ztitle.ptr, zapp.ptr, newer.since, newer.wait_ms, @intCast(timeout_ms), &raw, &err, err.len));
}

fn finish(allocator: Allocator, raw: *Raw, err: *const [256]u8, code: c_int) !Image {
	if (code != 0) {
		logFailure(err);
		return error.CaptureFailed;
	}
	defer cap_free(raw);
	return take(allocator, raw);
}

fn logFailure(err: *const [256]u8) void {
	const message = std.mem.sliceTo(err, 0);
	std.debug.print("capture: {s}\n", .{if (message.len > 0) message else "failed"});
}

fn take(allocator: Allocator, raw: *Raw) !Image {
	if (raw.px == null or raw.w <= 0 or raw.h <= 0) return error.BadImage;
	if (raw.transform != 0) return error.UnsupportedTransform;

	const width: usize = @intCast(raw.w);
	const height: usize = @intCast(raw.h);
	if (raw.len < width * height * 4) return error.BadImage;

	var image = try convert(allocator, raw.px.?[0 .. width * height * 4], width, height);
	image.mark = raw.mark;
	return image;
}

fn convert(allocator: Allocator, src: []const u8, width: usize, height: usize) !Image {
	if (src.len < width * height * 4) return error.BadImage;

	const pixels = try allocator.alloc(u8, width * height * 4);
	errdefer allocator.free(pixels);

	const mask: @Vector(16, i32) = .{ 2, 1, 0, -1, 6, 5, 4, -1, 10, 9, 8, -1, 14, 13, 12, -1 };
	const alpha: @Vector(16, u8) = @splat(255);
	const count = width * height;
	var i: usize = 0;
	while (i + 4 <= count) : (i += 4) {
		const at = i * 4;
		const chunk = @as(*align(1) const @Vector(16, u8), @ptrCast(src.ptr + at)).*;
		@as(*align(1) @Vector(16, u8), @ptrCast(pixels.ptr + at)).* = @shuffle(u8, chunk, alpha, mask);
	}
	while (i < count) : (i += 1) {
		const at = i * 4;
		pixels[at] = src[at + 2];
		pixels[at + 1] = src[at + 1];
		pixels[at + 2] = src[at];
		pixels[at + 3] = 255;
	}

	return .{ .width = width, .height = height, .pixels = pixels };
}

test "compositor bgra becomes opaque rgba" {
	const src = [_]u8{ 1, 2, 3, 0, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15 };
	const image = try convert(std.testing.allocator, &src, 2, 2);
	defer image.deinit(std.testing.allocator);

	try std.testing.expectEqual(@as(usize, 2), image.width);
	try std.testing.expectEqual(@as(usize, 2), image.height);
	try std.testing.expectEqualSlices(u8, &.{ 3, 2, 1, 255, 6, 5, 4, 255, 10, 9, 8, 255, 14, 13, 12, 255 }, image.pixels);
}

test "compositor bgra tail pixels become opaque rgba" {
	const src = [_]u8{ 1, 2, 3, 0, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19 };
	const image = try convert(std.testing.allocator, &src, 5, 1);
	defer image.deinit(std.testing.allocator);
	try std.testing.expectEqualSlices(u8, &.{ 3, 2, 1, 255, 6, 5, 4, 255, 10, 9, 8, 255, 14, 13, 12, 255, 18, 17, 16, 255 }, image.pixels);
}
