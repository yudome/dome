const std = @import("std");

pub const Allocator = std.mem.Allocator;

pub fn nowMs(io: std.Io) i64 {
	return std.Io.Clock.real.now(io).toMilliseconds();
}

pub const Civil = struct {
	year: usize,
	month: usize,
	day: usize,
	weekday: usize,
	hour: usize,
	minute: usize,
	second: usize,

	pub fn of(ms: i64, offset: i64) Civil {
		const secs: u64 = @intCast(@max(0, @divFloor(ms + offset, 1000)));
		const epoch = std.time.epoch.EpochSeconds{ .secs = secs };
		const day = epoch.getEpochDay();
		const year_day = day.calculateYearDay();
		const month_day = year_day.calculateMonthDay();
		const clock = epoch.getDaySeconds();

		return .{
			.year = year_day.year,
			.month = month_day.month.numeric(),
			.day = month_day.day_index + 1,
			.weekday = @intCast(day.day % 7),
			.hour = clock.getHoursIntoDay(),
			.minute = clock.getMinutesIntoHour(),
			.second = clock.getSecondsIntoMinute(),
		};
	}
};

pub fn isoFromMs(allocator: Allocator, ms: i64) ![]u8 {
	const civil = Civil.of(ms, 0);

	return std.fmt.allocPrint(allocator, "{d:0>4}-{d:0>2}-{d:0>2}T{d:0>2}:{d:0>2}:{d:0>2}Z", .{
		civil.year,
		civil.month,
		civil.day,
		civil.hour,
		civil.minute,
		civil.second,
	});
}

/// The moment an ISO 8601 text names, with or without seconds, parts of them, and an offset.
pub fn msFromIso(text: []const u8) ?i64 {
	if (text.len < 16) return null;
	const at = struct {
		fn two(all: []const u8, from: usize) ?i64 {
			if (from + 2 > all.len) return null;
			return std.fmt.parseInt(u8, all[from .. from + 2], 10) catch null;
		}
	}.two;
	const year = std.fmt.parseInt(u16, text[0..4], 10) catch return null;
	const month = at(text, 5) orelse return null;
	const day = at(text, 8) orelse return null;
	const hour = at(text, 11) orelse return null;
	const minute = at(text, 14) orelse return null;
	if (month < 1 or month > 12 or day < 1 or day > 31) return null;
	const second = if (text.len >= 19 and text[16] == ':') at(text, 17) orelse return null else 0;
	var shift: i64 = 0;
	if (std.mem.findAnyPos(u8, text, 16, "+-")) |sign| {
		const hours = at(text, sign + 1) orelse return null;
		const digits = if (sign + 3 < text.len and text[sign + 3] == ':') sign + 4 else sign + 3;
		const minutes = at(text, digits) orelse 0;
		shift = (hours * 60 + minutes) * @as(i64, if (text[sign] == '-') -1 else 1);
	}

	return ((daysFromCivil(year, month, day) * 24 + hour) * 60 + minute - shift) * 60_000 + second * 1000;
}

/// The whole days, hours or minutes until a moment, in as few letters as fit.
pub fn untilText(arena: Allocator, ms: i64) ![]const u8 {
	const minutes = @divFloor(ms, 60_000);
	if (minutes <= 0) return "now";
	if (minutes >= 1440) return std.fmt.allocPrint(arena, "{d}d", .{@divFloor(minutes, 1440)});
	if (minutes >= 60) return std.fmt.allocPrint(arena, "{d}h", .{@divFloor(minutes, 60)});

	return std.fmt.allocPrint(arena, "{d}m", .{minutes});
}

pub fn seconds(ms: i64) f64 {
	return @as(f64, @floatFromInt(ms)) / 1000.0;
}

pub fn clampi(value: i64, low: i64, high: i64) i64 {
	return @min(@max(value, low), high);
}

pub const Date = struct {
	year: i64,
	month: i64,
	day: i64,
};

pub fn daysFromCivil(year: i64, month: i64, day: i64) i64 {
	const y = if (month <= 2) year - 1 else year;
	const era = @divFloor(y, 400);
	const yoe = y - era * 400;
	const mp = @mod(month + 9, 12);
	const doy = @divFloor(153 * mp + 2, 5) + day - 1;
	const doe = yoe * 365 + @divFloor(yoe, 4) - @divFloor(yoe, 100) + doy;

	return era * 146097 + doe - 719468;
}

pub fn dateFromDay(day: i64) Date {
	const year_day = (std.time.epoch.EpochDay{ .day = @intCast(day) }).calculateYearDay();
	const month_day = year_day.calculateMonthDay();

	return .{ .year = year_day.year, .month = month_day.month.numeric(), .day = month_day.day_index + 1 };
}

pub fn weekdayIndex(year: i64, month: i64, day: i64) usize {
	return @intCast(@mod(daysFromCivil(year, month, day) + 4, 7));
}

pub fn daysInMonth(year: i64, month: i64) i64 {
	if (month >= 12) return daysFromCivil(year + 1, 1, 1) - daysFromCivil(year, 12, 1);

	return daysFromCivil(year, month + 1, 1) - daysFromCivil(year, month, 1);
}

test "iso converts a known timestamp" {
	const allocator = std.testing.allocator;

	const out = try isoFromMs(allocator, 1792884000000);
	defer allocator.free(out);

	try std.testing.expectEqualStrings("2026-10-24T23:20:00Z", out);
}

test "iso text is read back with its offset" {
	try std.testing.expectEqual(@as(?i64, 1792884000000), msFromIso("2026-10-24T23:20:00Z"));
	try std.testing.expectEqual(@as(?i64, 1792884000000), msFromIso("2026-10-25T01:20:00.5+02:00"));
	try std.testing.expectEqual(@as(?i64, 1792884000000), msFromIso("2026-10-24T18:20:00-0500"));
	try std.testing.expectEqual(@as(?i64, 1792884000000), msFromIso("2026-10-24T23:20"));
	for ([_][]const u8{ "", "soon", "2026-13-24T23:20:00Z", "2026-10-24T2x:20:00Z" }) |bad| try std.testing.expectEqual(@as(?i64, null), msFromIso(bad));
}

test "time left keeps one unit" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	for ([_]struct { i64, []const u8 }{ .{ -5, "now" }, .{ 59_999, "now" }, .{ 60_000, "1m" }, .{ 3_599_999, "59m" }, .{ 3_600_000, "1h" }, .{ 86_399_999, "23h" }, .{ 86_400_000 * 3, "3d" } }) |case| {
		try std.testing.expectEqualStrings(case[1], try untilText(arena.allocator(), case[0]));
	}
}

test "civil dates round trip" {
	try std.testing.expectEqual(@as(i64, 0), daysFromCivil(1970, 1, 1));
	try std.testing.expectEqual(@as(i64, 20754), daysFromCivil(2026, 10, 28));
	try std.testing.expectEqual(3, weekdayIndex(2026, 10, 28));
	try std.testing.expectEqual(4, weekdayIndex(2026, 10, 1));
	try std.testing.expectEqual(1, weekdayIndex(2026, 9, 28));

	const date = dateFromDay(20754);
	try std.testing.expectEqual(@as(i64, 2026), date.year);
	try std.testing.expectEqual(@as(i64, 10), date.month);
	try std.testing.expectEqual(@as(i64, 28), date.day);

	try std.testing.expectEqual(@as(i64, 31), daysInMonth(2026, 10));
	try std.testing.expectEqual(@as(i64, 28), daysInMonth(2026, 2));
	try std.testing.expectEqual(@as(i64, 29), daysInMonth(2028, 2));
	try std.testing.expectEqual(@as(i64, 31), daysInMonth(2026, 12));
}

pub fn kbText(arena: Allocator, kb: i64) ![]const u8 {
	const value: f64 = @floatFromInt(kb);

	if (kb >= 1024 * 1024) return std.fmt.allocPrint(arena, "{d:.1} GB", .{value / 1024 / 1024});
	if (kb >= 1024) return std.fmt.allocPrint(arena, "{d:.1} MB", .{value / 1024});

	return std.fmt.allocPrint(arena, "{d} KB", .{kb});
}
