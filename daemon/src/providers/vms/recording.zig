const std = @import("std");
const sortmod = @import("../../lib/sort.zig");

const Allocator = std.mem.Allocator;

pub const Sample = struct { t: f64, value: f64 };

pub const Trace = struct {
	lines: []const u8,
	summary: []const u8,
};

const max_listed = 20;
const still_diff = 0.05;
const min_stall = 3;

/// Frames from ffmpeg's `metadata=print` output: a `frame:N pts:P pts_time:T` line, then
/// `lavfi.signalstats.YAVG=V`.
pub fn parse(allocator: Allocator, text: []const u8) ![]const Sample {
	var out: std.ArrayListUnmanaged(Sample) = .empty;
	var t: f64 = 0;
	var lines = std.mem.splitScalar(u8, text, '\n');
	while (lines.next()) |line| {
		if (std.mem.indexOf(u8, line, "pts_time:")) |at| {
			const rest = line[at + "pts_time:".len ..];
			const end = std.mem.indexOfAny(u8, rest, " \t\r") orelse rest.len;
			t = std.fmt.parseFloat(f64, rest[0..end]) catch t;
			continue;
		}
		const key = "lavfi.signalstats.YAVG=";
		const at = std.mem.indexOf(u8, line, key) orelse continue;
		const value = std.fmt.parseFloat(f64, std.mem.trim(u8, line[at + key.len ..], " \t\r")) catch continue;
		try out.append(allocator, .{ .t = t, .value = value });
	}
	return out.items;
}

/// Lines `time luma change` per frame (change is 0 for the first), and a JSON summary body:
/// frames, seconds, fps, luma min/median/max, flashes (luma steps over a quarter of the median)
/// and stalls (still runs between moving frames at least twice the content's usual repeat plus
/// one, and at least 3, so 30 fps content recorded at 60 fps is not a stall).
pub fn trace(allocator: Allocator, luma: []const Sample, diff: []const Sample) !Trace {
	var lines: std.Io.Writer.Allocating = .init(allocator);
	for (luma, 0..) |sample, index| {
		const change = if (index > 0 and index - 1 < diff.len) diff[index - 1].value else 0;
		try lines.writer.print("{d:.3} {d:.2} {d:.3}\n", .{ sample.t, sample.value, change });
	}

	var out: std.Io.Writer.Allocating = .init(allocator);
	const w = &out.writer;
	if (luma.len == 0) {
		try w.writeAll("\"frames\":0");
		return .{ .lines = lines.written(), .summary = out.written() };
	}

	const sorted = try allocator.dupe(f64, try values(allocator, luma));
	sortmod.stable(f64, sorted, {}, std.sort.asc(f64));
	const median = sorted[sorted.len / 2];
	const seconds = luma[luma.len - 1].t - luma[0].t;
	const fps = if (seconds > 0) @as(f64, @floatFromInt(luma.len - 1)) / seconds else 0;
	try w.print("\"frames\":{d},\"seconds\":{d:.2},\"fps\":{d:.1},\"luma\":{{\"min\":{d:.1},\"median\":{d:.1},\"max\":{d:.1}}},\"flashes\":[", .{ luma.len, seconds, fps, sorted[0], median, sorted[sorted.len - 1] });

	var listed: usize = 0;
	for (luma[1..], 1..) |sample, index| {
		const before = luma[index - 1].value;
		if (@abs(sample.value - before) <= median * 0.25 or listed == max_listed) continue;
		if (listed > 0) try w.writeAll(",");
		try w.print("{{\"t\":{d:.3},\"from\":{d:.1},\"to\":{d:.1}}}", .{ sample.t, before, sample.value });
		listed += 1;
	}
	try w.writeAll("],\"stalls\":[");

	const runs = try stillRuns(allocator, diff);
	const lengths = try allocator.alloc(usize, runs.len);
	for (runs, 0..) |entry, index| lengths[index] = entry.frames;
	sortmod.stable(usize, lengths, {}, std.sort.asc(usize));
	const usual = if (lengths.len > 0) lengths[lengths.len / 2] else 0;
	const limit = @max(min_stall, usual * 2 + 1);

	listed = 0;
	for (runs) |entry| {
		if (entry.frames < limit or listed == max_listed) continue;
		if (listed > 0) try w.writeAll(",");
		try w.print("{{\"t\":{d:.3},\"frames\":{d}}}", .{ entry.t, entry.frames });
		listed += 1;
	}
	try w.writeAll("]");
	return .{ .lines = lines.written(), .summary = out.written() };
}

const Run = struct { t: f64, frames: usize };

/// Runs of unchanged frames that sit between frames that changed.
fn stillRuns(allocator: Allocator, diff: []const Sample) ![]const Run {
	var out: std.ArrayListUnmanaged(Run) = .empty;
	var run: usize = 0;
	for (diff, 0..) |sample, index| {
		if (sample.value < still_diff) {
			run += 1;
			continue;
		}
		const started = index - run;
		if (run > 0 and started > 0) try out.append(allocator, .{ .t = diff[started].t, .frames = run });
		run = 0;
	}
	return out.items;
}

fn values(allocator: Allocator, samples: []const Sample) ![]f64 {
	const out = try allocator.alloc(f64, samples.len);
	for (samples, 0..) |sample, index| out[index] = sample.value;
	return out;
}

test "a recording trace parses ffmpeg frames and finds a flash" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const text =
		\\frame:0    pts:0       pts_time:0
		\\lavfi.signalstats.YAVG=30.0
		\\frame:1    pts:1       pts_time:0.0167
		\\lavfi.signalstats.YAVG=30.5
		\\frame:2    pts:2       pts_time:0.0333
		\\lavfi.signalstats.YAVG=16.0
		\\frame:3    pts:3       pts_time:0.05
		\\lavfi.signalstats.YAVG=30.2
	;
	const luma = try parse(a, text);
	try std.testing.expectEqual(@as(usize, 4), luma.len);
	try std.testing.expectEqual(@as(f64, 0.0333), luma[2].t);

	const diff = [_]Sample{ .{ .t = 0.0167, .value = 2 }, .{ .t = 0.0333, .value = 9 }, .{ .t = 0.05, .value = 9 } };
	const result = try trace(a, luma, &diff);
	try std.testing.expect(std.mem.indexOf(u8, result.summary, "\"frames\":4") != null);
	try std.testing.expect(std.mem.indexOf(u8, result.summary, "\"flashes\":[{\"t\":0.033,\"from\":30.5,\"to\":16.0},{\"t\":0.050,\"from\":16.0,\"to\":30.2}]") != null);
	try std.testing.expect(std.mem.indexOf(u8, result.summary, "\"stalls\":[]") != null);
	try std.testing.expect(std.mem.startsWith(u8, result.lines, "0.000 30.00 0.000\n0.017 30.50 2.000\n"));
}

test "a stall is a still run well past the content's own repeat" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	var diff: [60]Sample = undefined;
	for (&diff, 0..) |*sample, index| {
		const frozen = index >= 30 and index < 40;
		sample.* = .{ .t = @as(f64, @floatFromInt(index)) / 60.0, .value = if (!frozen and index % 3 == 0) 2 else 0 };
	}
	const luma = [_]Sample{ .{ .t = 0, .value = 20 }, .{ .t = 1, .value = 20 } };
	const result = try trace(a, &luma, &diff);
	try std.testing.expect(std.mem.indexOf(u8, result.summary, "\"stalls\":[{\"t\":0.467,\"frames\":14}]") != null);
}
