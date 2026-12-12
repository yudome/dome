const std = @import("std");
const exec = @import("../sys/exec.zig");
const fmt = @import("fmt.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

pub const refresh_ms: i64 = 600_000;

pub fn offsetMs(io: Io, allocator: Allocator) ?i64 {
	const result = exec.run(io, allocator, &.{ "date", "+%z" }) catch return null;
	defer result.deinit(allocator);

	return parseZone(std.mem.trim(u8, result.out, " \t\r\n"));
}

pub fn parseZone(text: []const u8) ?i64 {
	if (text.len < 5) return null;

	const sign: i64 = if (text[0] == '-') -1 else 1;
	const hours = std.fmt.parseInt(i64, text[1..3], 10) catch return null;
	const minutes = std.fmt.parseInt(i64, text[3..5], 10) catch return null;

	return sign * (hours * 3_600_000 + minutes * 60_000);
}

pub fn epochDay(io: Io, offset: i64) i64 {
	return @divFloor(fmt.nowMs(io) + offset, 86_400_000);
}

pub fn strftime(allocator: Allocator, ms: i64, offset: i64, pattern: []const u8) ![]u8 {
	const seconds: u64 = @intCast(@max(0, @divFloor(ms + offset, 1000)));
	const epoch = std.time.epoch.EpochSeconds{ .secs = seconds };
	const day = epoch.getEpochDay();
	const year_day = day.calculateYearDay();
	const month_day = year_day.calculateMonthDay();
	const clock = epoch.getDaySeconds();

	var out: std.Io.Writer.Allocating = .init(allocator);
	errdefer out.deinit();

	var at: usize = 0;
	while (at < pattern.len) {
		if (pattern[at] != '%' or at + 1 == pattern.len) {
			try out.writer.writeByte(pattern[at]);
			at += 1;
			continue;
		}

		switch (pattern[at + 1]) {
			'Y' => try out.writer.print("{d:0>4}", .{year_day.year}),
			'm' => try out.writer.print("{d:0>2}", .{month_day.month.numeric()}),
			'd' => try out.writer.print("{d:0>2}", .{month_day.day_index + 1}),
			'H' => try out.writer.print("{d:0>2}", .{clock.getHoursIntoDay()}),
			'M' => try out.writer.print("{d:0>2}", .{clock.getMinutesIntoHour()}),
			'S' => try out.writer.print("{d:0>2}", .{clock.getSecondsIntoMinute()}),
			'%' => try out.writer.writeByte('%'),
			else => try out.writer.writeAll(pattern[at .. at + 2]),
		}
		at += 2;
	}

	return out.toOwnedSlice();
}

test "strftime fills the local clock and copies unknown specifiers" {
	const text = try strftime(std.testing.allocator, 1792884000000, -3 * 3_600_000, "%Y-%m-%d at %H.%M.%S %q %% ab%");
	defer std.testing.allocator.free(text);

	try std.testing.expectEqualStrings("2026-10-24 at 20.20.00 %q % ab%", text);
}

test "zone offsets parse with their sign" {
	try std.testing.expectEqual(@as(?i64, -3 * 3_600_000), parseZone("-0300"));
	try std.testing.expectEqual(@as(?i64, 5_400_000), parseZone("+0130"));
	try std.testing.expectEqual(@as(?i64, null), parseZone("UTC"));
}
