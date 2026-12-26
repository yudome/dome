const std = @import("std");
const fmt = @import("fmt.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

pub const refresh_ms: i64 = 600_000;

const Tm = extern struct { sec: c_int, min: c_int, hour: c_int, mday: c_int, mon: c_int, year: c_int, wday: c_int, yday: c_int, isdst: c_int, gmtoff: c_long, zone: ?[*:0]const u8 };
extern "c" fn tzset() void;
extern "c" fn localtime_r(time: *const c_long, out: *Tm) ?*Tm;

pub fn offsetMs(io: Io, _: Allocator) ?i64 {
	return offsetAt(fmt.nowMs(io));
}

pub fn offsetAt(ms: i64) i64 {
	var out: Tm = undefined;
	tzset();
	const seconds: c_long = @intCast(@divFloor(ms, 1000));
	const local = localtime_r(&seconds, &out) orelse return 0;
	return @as(i64, local.gmtoff) * 1000;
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

test "the zone offset is a whole number of minutes within a day" {
	const offset = offsetAt(1_766_102_400_000);
	try std.testing.expectEqual(@as(i64, 0), @rem(offset, 60_000));
	try std.testing.expect(@abs(offset) <= 15 * 3_600_000);
}
