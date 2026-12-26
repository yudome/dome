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

const day_names = [_][]const u8{ "Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday" };
const month_names = [_][]const u8{ "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December" };

/// Whether a `writeStamp` pattern changes every second.
pub fn showsSeconds(pattern: []const u8) bool {
	return uses(pattern, "s");
}

fn uses(pattern: []const u8, letters: []const u8) bool {
	var quoted = false;
	for (pattern) |c| {
		if (c == '\'') quoted = !quoted;
		if (!quoted and std.mem.findScalar(u8, letters, c) != null) return true;
	}
	return false;
}

/// Writes local time with the letters of Qt's date formats, as `clockFormat` uses them:
/// `ddd MMM d h:mm AP`. Text between single quotes is copied.
pub fn writeStamp(w: *std.Io.Writer, ms: i64, offset: i64, pattern: []const u8) std.Io.Writer.Error!void {
	const seconds: u64 = @intCast(@max(0, @divFloor(ms + offset, 1000)));
	const epoch = std.time.epoch.EpochSeconds{ .secs = seconds };
	const day = epoch.getEpochDay();
	const year_day = day.calculateYearDay();
	const month_day = year_day.calculateMonthDay();
	const clock = epoch.getDaySeconds();
	const hour = clock.getHoursIntoDay();
	const twelve = uses(pattern, "aA");

	var at: usize = 0;
	while (at < pattern.len) {
		const c = pattern[at];
		var run: usize = 1;
		while (at + run < pattern.len and pattern[at + run] == c) run += 1;

		const most: usize = switch (c) {
			'd', 'M', 'y' => 4,
			'h', 'H', 'm', 's' => 2,
			else => 1,
		};
		run = @min(run, most);

		switch (c) {
			'd' => try part(w, run, month_day.day_index + 1, day_names[day.day % 7]),
			'M' => try part(w, run, month_day.month.numeric(), month_names[month_day.month.numeric() - 1]),
			'y' => switch (run) {
				4 => try w.print("{d:0>4}", .{year_day.year}),
				2, 3 => {
					run = 2;
					try w.print("{d:0>2}", .{year_day.year % 100});
				},
				else => try w.writeByte(c),
			},
			'h' => try part(w, run, if (twelve) (@as(u16, hour) + 11) % 12 + 1 else hour, ""),
			'H' => try part(w, run, hour, ""),
			'm' => try part(w, run, clock.getMinutesIntoHour(), ""),
			's' => try part(w, run, clock.getSecondsIntoMinute(), ""),
			'a', 'A' => {
				if (at + 1 < pattern.len and std.ascii.toLower(pattern[at + 1]) == 'p') run = 2;
				const late = hour >= 12;
				try w.writeAll(if (c == 'a') (if (late) "pm" else "am") else (if (late) "PM" else "AM"));
			},
			'\'' => {
				const plain = at + 1 < pattern.len and pattern[at + 1] == '\'';
				if (plain) try w.writeByte('\'');
				var next = at + 1;
				while (next < pattern.len) : (next += 1) {
					if (pattern[next] == '\'') {
						if (plain or next + 1 == pattern.len or pattern[next + 1] != '\'') break;
						next += 1;
					}
					try w.writeByte(pattern[next]);
				}
				run = @min(next + 1, pattern.len) - at;
			},
			else => try w.writeByte(c),
		}
		at += run;
	}
}

fn part(w: *std.Io.Writer, run: usize, value: u16, name: []const u8) std.Io.Writer.Error!void {
	switch (run) {
		1 => try w.print("{d}", .{value}),
		2 => try w.print("{d:0>2}", .{value}),
		3 => try w.writeAll(name[0..3]),
		else => try w.writeAll(name),
	}
}

test "a stamp follows the clock format" {
	const cases = [_]struct { []const u8, []const u8 }{
		.{ "ddd MMM d h:mm AP", "Sat Oct 24 8:20 PM" },
		.{ "dddd dd MMMM yyyy", "Saturday 24 October 2026" },
		.{ "HH:mm:ss dd.MM.yy", "20:20:05 24.10.26" },
		.{ "h 'o''clock' ap", "8 o'clock pm" },
		.{ "h:mm", "20:20" },
		.{ "''yy 'at' h", "'26 at 20" },
	};
	for (cases) |case| {
		var buffer: [64]u8 = undefined;
		var out: std.Io.Writer = .fixed(&buffer);
		try writeStamp(&out, 1792884005000, -3 * 3_600_000, case[0]);
		try std.testing.expectEqualStrings(case[1], out.buffered());
	}
	for ([_][]const u8{ "12 AM", "1 AM", "2 AM", "3 AM", "4 AM", "5 AM", "6 AM", "7 AM", "8 AM", "9 AM", "10 AM", "11 AM", "12 PM", "1 PM", "2 PM", "3 PM", "4 PM", "5 PM", "6 PM", "7 PM", "8 PM", "9 PM", "10 PM", "11 PM" }, 0..) |want, hour| {
		var buffer: [16]u8 = undefined;
		var out: std.Io.Writer = .fixed(&buffer);
		try writeStamp(&out, @intCast(hour * 3_600_000), 0, "h AP");
		try std.testing.expectEqualStrings(want, out.buffered());
	}
	try std.testing.expect(showsSeconds("h:mm:ss"));
	try std.testing.expect(!showsSeconds("h:mm 'secs'"));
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
