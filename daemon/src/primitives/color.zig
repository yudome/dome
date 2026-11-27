const std = @import("std");

pub const Rgb = [3]u8;

pub fn parse(text: []const u8) ?Rgb {
	var value = std.mem.trim(u8, text, " \t\"';");

	if (value.len > 0 and value[0] == '#') value = value[1..];
	if (value.len != 6) return null;

	return .{
		std.fmt.parseInt(u8, value[0..2], 16) catch return null,
		std.fmt.parseInt(u8, value[2..4], 16) catch return null,
		std.fmt.parseInt(u8, value[4..6], 16) catch return null,
	};
}

pub fn mix(a: Rgb, b: Rgb, t: f64) Rgb {
	const k = std.math.clamp(t, 0, 1);

	return .{ step(a[0], b[0], k), step(a[1], b[1], k), step(a[2], b[2], k) };
}

pub fn danger(base: Rgb, warn: Rgb, alert: Rgb, warn_at: f64, danger_at: f64, pct: f64) Rgb {
	if (pct <= warn_at) return mix(base, warn, if (warn_at > 0) pct / warn_at else 1);
	if (pct >= danger_at) return alert;

	return mix(warn, alert, if (danger_at > warn_at) (pct - warn_at) / (danger_at - warn_at) else 1);
}

pub fn hex(buffer: *[7]u8, rgb: Rgb) []const u8 {
	return std.fmt.bufPrint(buffer, "#{x:0>2}{x:0>2}{x:0>2}", .{ rgb[0], rgb[1], rgb[2] }) catch "#000000";
}

fn step(from: u8, to: u8, t: f64) u8 {
	const a: f64 = @floatFromInt(from);
	const b: f64 = @floatFromInt(to);

	return @intFromFloat(@round(a + (b - a) * t));
}

test "colour math" {
	const base = parse("#7bd88f").?;
	const warn = parse("#d8b04a").?;
	const alert = parse("#e05252").?;
	var buffer: [7]u8 = undefined;

	try std.testing.expectEqual(parse("#b082e1").?, mix(parse("#a78bfa").?, alert, 0.15));
	try std.testing.expectEqual(base, danger(base, warn, alert, 80, 90, 0));
	try std.testing.expectEqual(alert, danger(base, warn, alert, 60, 85, 95));
	try std.testing.expectEqual(parse("#c9b756").?, danger(base, warn, alert, 30, 15, 25));
	try std.testing.expectEqualStrings("#ffffff", hex(&buffer, parse("\"#ffffff\"").?));
	try std.testing.expectEqual(@as(?Rgb, null), parse("#12345"));
}
