const std = @import("std");

pub fn parse(input: []const u8) ?i64 {
	const text = std.mem.trim(u8, input, " \t");

	var digits: usize = 0;
	while (digits < text.len and std.ascii.isDigit(text[digits])) digits += 1;
	if (digits == 0) return null;

	const amount = std.fmt.parseInt(i64, text[0..digits], 10) catch return null;
	if (amount <= 0) return null;

	const unit = std.mem.trim(u8, text[digits..], " \t");
	const scale: i64 = if (std.ascii.eqlIgnoreCase(unit, "s")) 1
		else if (std.ascii.eqlIgnoreCase(unit, "m")) 60
		else if (std.ascii.eqlIgnoreCase(unit, "h")) 3600
		else return null;

	return amount * scale;
}

test "a span is a count and one unit" {
	try std.testing.expectEqual(@as(i64, 30), parse("30s").?);
	try std.testing.expectEqual(@as(i64, 600), parse(" 10m ").?);
	try std.testing.expectEqual(@as(i64, 7200), parse("2 h").?);
	try std.testing.expectEqual(@as(i64, 60), parse("60S").?);
	try std.testing.expect(parse("10") == null);
	try std.testing.expect(parse("10x") == null);
	try std.testing.expect(parse("0s") == null);
	try std.testing.expect(parse("m") == null);
	try std.testing.expect(parse("") == null);
}
