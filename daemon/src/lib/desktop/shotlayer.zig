const std = @import("std");

const Allocator = std.mem.Allocator;

pub const Ink = extern struct {
	r: u8,
	g: u8,
	b: u8,
};

pub const Output = extern struct {
	name: [*:0]const u8,
	logical_w: c_int,
	logical_h: c_int,
	scale120: c_int,
};

pub const Window = extern struct {
	identifier: [*:0]const u8,
	title: [*:0]const u8,
	app_id: [*:0]const u8,
	output: c_int,
	x: c_int,
	y: c_int,
	w: c_int,
	h: c_int,
};

pub const Request = extern struct {
	outputs: [*]const Output,
	n_outputs: c_int,
	windows: ?[*]const Window,
	n_windows: c_int,
	window_mode: c_int,
	font_px: c_int,
	font_path: [*:0]const u8,
	dim: Ink,
	edge: Ink,
	label: Ink,
	text: Ink,
	dim_alpha: c_int,
	timeout_ms: c_int,
};

pub const Rect = extern struct {
	x: c_int,
	y: c_int,
	w: c_int,
	h: c_int,
};

const Raw = extern struct {
	px: ?[*]u8,
	len: usize,
	w: c_int,
	h: c_int,
	cancelled: c_int,
	window: c_int,
	output: [64]u8,
};

extern fn shot_select(req: *const Request, out: *Raw, err: [*]u8, err_len: c_int) c_int;
extern fn shot_free(r: *Raw) void;
extern fn shot_scale_rect(x: c_int, y: c_int, w: c_int, h: c_int, scale120: c_int, out: *Rect) void;
extern fn shot_rect_at(rects: [*]const Rect, n: c_int, x: c_int, y: c_int) c_int;
extern fn shot_crop_rgba(src: [*]const u8, sw: c_int, sh: c_int, r: Rect, dst: [*]u8) c_int;

pub const Shot = struct {
	width: usize,
	height: usize,
	pixels: []u8,
	output: []u8,
	window: ?usize,

	pub fn deinit(self: Shot, allocator: Allocator) void {
		allocator.free(self.pixels);
		allocator.free(self.output);
	}
};

pub fn select(allocator: Allocator, req: *const Request) !?Shot {
	var raw: Raw = std.mem.zeroes(Raw);
	var err: [256]u8 = @splat(0);

	if (shot_select(req, &raw, &err, err.len) != 0) {
		const message = std.mem.sliceTo(&err, 0);
		std.debug.print("screenshot: {s}\n", .{if (message.len > 0) message else "region failed"});
		return error.RegionFailed;
	}
	defer shot_free(&raw);

	if (raw.cancelled != 0) return null;
	if (raw.px == null or raw.w <= 0 or raw.h <= 0) return error.BadImage;

	const width: usize = @intCast(raw.w);
	const height: usize = @intCast(raw.h);
	const len = width * height * 4;
	if (raw.len < len) return error.BadImage;

	const pixels = try allocator.dupe(u8, raw.px.?[0..len]);
	errdefer allocator.free(pixels);

	const output = try allocator.dupe(u8, std.mem.sliceTo(&raw.output, 0));
	const window: ?usize = if (raw.window >= 0) @intCast(raw.window) else null;

	return .{ .width = width, .height = height, .pixels = pixels, .output = output, .window = window };
}

test "logical pixels scale to a fractional native rect" {
	var rect: Rect = undefined;
	shot_scale_rect(100, 50, 200, 100, 200, &rect);

	try std.testing.expectEqual(@as(c_int, 167), rect.x);
	try std.testing.expectEqual(@as(c_int, 83), rect.y);
	try std.testing.expectEqual(@as(c_int, 333), rect.w);
	try std.testing.expectEqual(@as(c_int, 167), rect.h);
}

test "a crop swaps the compositor channels to rgba" {
	const bgra = [_]u8{
		1,  2,  3,  4,
		10, 20, 30, 40,
		5,  6,  7,  8,
		50, 60, 70, 80,
	};
	var out: [4]u8 = undefined;
	try std.testing.expectEqual(@as(c_int, 0), shot_crop_rgba(&bgra, 2, 2, .{ .x = 1, .y = 0, .w = 1, .h = 1 }, &out));
	try std.testing.expectEqualSlices(u8, &.{ 30, 20, 10, 255 }, &out);

	try std.testing.expectEqual(@as(c_int, -1), shot_crop_rgba(&bgra, 2, 2, .{ .x = 1, .y = 1, .w = 2, .h = 1 }, &out));
}

test "window hit testing picks the rectangle under the pointer" {
	const rects = [_]Rect{
		.{ .x = 0, .y = 0, .w = 100, .h = 100 },
		.{ .x = 120, .y = 40, .w = 50, .h = 60 },
	};

	try std.testing.expectEqual(@as(c_int, 0), shot_rect_at(&rects, rects.len, 99, 99));
	try std.testing.expectEqual(@as(c_int, 1), shot_rect_at(&rects, rects.len, 120, 40));
	try std.testing.expectEqual(@as(c_int, -1), shot_rect_at(&rects, rects.len, 100, 50));
}
