const std = @import("std");
const image = @import("image.zig");

extern fn wr_is_video(path: [*:0]const u8) c_int;
extern fn wr_jpeg_scale(w: c_int, h: c_int, want_w: c_int, want_h: c_int) c_int;

pub fn isVideo(path: [*:0]const u8) bool {
	return wr_is_video(path) != 0;
}

pub fn decodeOnce(path: [*:0]const u8, w: c_int, h: c_int) ?[2]c_int {
	const decoded = image.decodeSized(std.heap.smp_allocator, std.mem.span(path), @intCast(@max(w, 0)), @intCast(@max(h, 0))) catch return null;
	defer decoded.deinit(std.heap.smp_allocator);
	return .{ @intCast(decoded.width), @intCast(decoded.height) };
}

const linear_lut: [256]f64 = blk: {
	@setEvalBranchQuota(100000);
	var table: [256]f64 = undefined;
	for (0..256) |index| {
		const c = @as(f64, @floatFromInt(index)) / 255.0;
		table[index] = if (c <= 0.04045) c / 12.92 else std.math.pow(f64, (c + 0.055) / 1.055, 2.4);
	}
	break :blk table;
};

fn lumaOf(rgba: []const u8, width: usize, rows: usize) ?f64 {
	const count = width * rows;
	if (count == 0 or rgba.len < count * 4) return null;
	var sum: f64 = 0;
	for (0..count) |index| {
		const dot = rgba[index * 4 ..];
		sum += 0.2126 * linear_lut[dot[0]] + 0.7152 * linear_lut[dot[1]] + 0.0722 * linear_lut[dot[2]];
	}
	return sum / @as(f64, @floatFromInt(count));
}

pub fn isBlack(luma: f64) bool {
	return (luma + 0.05) / 0.05 >= 1.05 / (luma + 0.05);
}

fn bandRows(band: u32, scale120: u32, height: u32) u32 {
	return @intCast(@min((@as(u64, band) * scale120 + 119) / 120, height));
}

extern fn wr_decode_at(path: [*:0]const u8, seconds: f64, out: *image.Raw) c_int;

pub fn barLuma(allocator: std.mem.Allocator, path: [*:0]const u8, seconds: f64, w: u32, h: u32, band: u32, scale120: u32) ?f64 {
	const rows = bandRows(band, scale120, h);
	if (rows == 0 or w == 0) return null;
	var picture: image.Raw = .{};
	const read = if (isVideo(path)) wr_decode_at(path, seconds, &picture) else image.wr_decode(path, @intCast(w), @intCast(h), &picture);
	defer image.wr_image_free(&picture);
	if (read != 0) return null;
	const covered = allocator.alloc(u8, @as(usize, w) * h * 4) catch return null;
	defer allocator.free(covered);
	if (image.wr_cover_scale(&picture, @intCast(w), @intCast(h), covered.ptr) != 0) return null;
	return lumaOf(covered, w, rows);
}

extern fn wr_thumb(path: [*:0]const u8, seconds: f64, px: c_int, quality: c_int, dest: [*:0]const u8) c_int;
extern fn wr_thumbs(path: [*:0]const u8, seconds: f64, small_px: c_int, large_px: c_int, quality: c_int, small_dest: [*:0]const u8, large_dest: [*:0]const u8) c_int;

pub fn thumb(path: [*:0]const u8, seconds: f64, px: c_int, quality: c_int, dest: [*:0]const u8) bool {
	return wr_thumb(path, seconds, px, quality, dest) == 0;
}

pub fn thumbs(path: [*:0]const u8, seconds: f64, small_px: c_int, large_px: c_int, quality: c_int, small_dest: [*:0]const u8, large_dest: [*:0]const u8) bool {
	return wr_thumbs(path, seconds, small_px, large_px, quality, small_dest, large_dest) == 0;
}

pub const FrameStats = extern struct { motion: f32, sharp: f32, bright: f32, contrast: f32, top: f32 };
pub const Pick = extern struct { frame: f64, settle_ms: c_int, curve: f32, frames: c_int, top: f32 };

extern fn wr_pick_index(stats: [*]const FrameStats, n: c_int, fps: f64, settle_ms: *c_int, curve: *f32) c_int;
extern fn wr_analyze(path: [*:0]const u8, out: *Pick) c_int;

pub fn analyse(path: [*:0]const u8) ?Pick {
	var out: Pick = undefined;
	if (wr_analyze(path, &out) != 0) return null;
	return out;
}

test "the still pick lands where motion decays, away from cuts and dark frames" {
	var frames: [150]FrameStats = undefined;
	for (&frames, 0..) |*s, i| {
		const f: f32 = @floatFromInt(i);
		s.* = .{ .motion = 0.05, .sharp = 0.05, .bright = 0.5, .contrast = 0.2, .top = 0.5 };
		if (i < 30) s.motion = 0.05;
		if (i >= 30 and i < 60) s.motion = 0.05 - (f - 30) * 0.0016;
		if (i >= 60 and i < 90) s.motion = 0.002;
		if (i >= 60 and i < 66) s.sharp = 0.08;
		if (i == 100) s.motion = 0.6;
		if (i >= 100) s.bright = 0.03;
	}
	var settle_ms: c_int = 0;
	var curve: f32 = 0;
	const pick = wr_pick_index(&frames, frames.len, 30, &settle_ms, &curve);
	try std.testing.expect(pick >= 58 and pick <= 66);
	try std.testing.expect(settle_ms >= 600 and settle_ms <= 2500);
	try std.testing.expect(curve >= 2);
}

extern fn wr_filmstrip(path: [*:0]const u8, n: c_int, px: c_int, prefix: [*:0]const u8, times: [*]f64, fps: *f64, duration: *f64) c_int;

pub const Strip = struct { count: usize, fps: f64, duration: f64 };

pub fn filmstrip(path: [*:0]const u8, px: c_int, prefix: [*:0]const u8, times: []f64) ?Strip {
	var fps: f64 = 0;
	var duration: f64 = 0;
	const count = wr_filmstrip(path, @intCast(times.len), px, prefix, times.ptr, &fps, &duration);
	if (count < 0) return null;
	return .{ .count = @intCast(count), .fps = fps, .duration = duration };
}

test "jpeg decode shrinks only while the image still covers the output" {
	try std.testing.expectEqual(@as(c_int, 2), wr_jpeg_scale(7680, 4320, 2560, 1440));
	try std.testing.expectEqual(@as(c_int, 4), wr_jpeg_scale(7680, 4320, 1920, 1080));
	try std.testing.expectEqual(@as(c_int, 1), wr_jpeg_scale(2560, 1440, 2560, 1440));
	try std.testing.expectEqual(@as(c_int, 1), wr_jpeg_scale(1920, 1080, 2560, 1440));
}

test "the ink rule matches awww: white bands want black ink, black bands want white" {
	try std.testing.expect(isBlack(1.0));
	try std.testing.expect(!isBlack(0.0));
	try std.testing.expect(isBlack(0.2));
	try std.testing.expect(!isBlack(0.17));
}

test "the band luma reads only the top rows" {
	const canvas = [_]u8{ 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255 };
	try std.testing.expectApproxEqAbs(@as(f64, 0.2126), lumaOf(&canvas, 4, 1).?, 1e-6);
	try std.testing.expectApproxEqAbs(@as(f64, 0.6063), lumaOf(&canvas, 4, 2).?, 1e-6);
	try std.testing.expect(lumaOf(&canvas, 4, 0) == null);
}

test "the band rows follow the output scale and stay inside the output" {
	try std.testing.expectEqual(@as(u32, 64), bandRows(40, 192, 2304));
	try std.testing.expectEqual(@as(u32, 40), bandRows(40, 120, 1080));
	try std.testing.expectEqual(@as(u32, 10), bandRows(40, 120, 10));
	try std.testing.expectEqual(@as(u32, 0), bandRows(0, 120, 1080));
}


test "both thumbnails come from one still decode" {
	const io = std.testing.io;
	const png = @import("png.zig");
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	var arena_state: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena_state.deinit();
	const a = arena_state.allocator();
	const pixels = try a.alloc(u8, 64 * 32 * 4);
	@memset(pixels, 180);
	try tmp.dir.writeFile(io, .{ .sub_path = "wall.png", .data = try png.encodeRgba(a, 64, 32, 64 * 4, 4, pixels) });
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	const src = try std.fmt.allocPrintSentinel(a, "{s}/wall.png", .{root}, 0);
	const small = try std.fmt.allocPrintSentinel(a, "{s}/thumb.jpg", .{root}, 0);
	const large = try std.fmt.allocPrintSentinel(a, "{s}/preview.jpg", .{root}, 0);
	try std.testing.expect(thumbs(src, 0, 16, 32, 80, small, large));
	try std.testing.expectEqual([2]c_int{ 16, 8 }, decodeOnce(small, 0, 0).?);
	try std.testing.expectEqual([2]c_int{ 32, 16 }, decodeOnce(large, 0, 0).?);
	const odd = try a.alloc(u8, 66 * 34 * 4);
	@memset(odd, 90);
	try tmp.dir.writeFile(io, .{ .sub_path = "odd.png", .data = try png.encodeRgba(a, 66, 34, 66 * 4, 4, odd) });
	const odd_src = try std.fmt.allocPrintSentinel(a, "{s}/odd.png", .{root}, 0);
	try std.testing.expect(thumbs(odd_src, 0, 16, 32, 80, small, large));
	try std.testing.expectEqual([2]c_int{ 16, 8 }, decodeOnce(small, 0, 0).?);
	try std.testing.expectEqual([2]c_int{ 32, 16 }, decodeOnce(large, 0, 0).?);
}
