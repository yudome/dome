const std = @import("std");

pub fn satisfies(have: []const u8, requirement: []const u8) bool {
	const parsed_have = versionParts(have) orelse return false;
	var text = std.mem.trim(u8, requirement, " \t");
	var operator: enum { eq, ge, le, gt, lt } = .eq;

	const operators = [_]struct { text: []const u8, op: @TypeOf(operator) }{
		. { .text = ">=", .op = .ge },
		. { .text = "<=", .op = .le },
		. { .text = ">", .op = .gt },
		. { .text = "<", .op = .lt },
		. { .text = "=", .op = .eq },
	};
	for (operators) |candidate| {
		if (std.mem.startsWith(u8, text, candidate.text)) {
			operator = candidate.op;
			text = std.mem.trim(u8, text[candidate.text.len..], " \t");
			break;
		}
	}

	const parsed_want = versionParts(text) orelse return false;
	return switch (operator) {
		.eq => std.mem.eql(u64, &parsed_have, &parsed_want),
		.ge => std.mem.order(u64, &parsed_have, &parsed_want) != .lt,
		.le => std.mem.order(u64, &parsed_have, &parsed_want) != .gt,
		.gt => std.mem.order(u64, &parsed_have, &parsed_want) == .gt,
		.lt => std.mem.order(u64, &parsed_have, &parsed_want) == .lt,
	};
}

pub fn versionParts(text: []const u8) ?[3]u64 {
	var out = [_]u64{ 0, 0, 0 };
	var index: usize = 0;
	var it = std.mem.splitScalar(u8, text, '.');

	while (it.next()) |part| {
		if (index >= out.len) break;
		var digits: usize = 0;
		while (digits < part.len and std.ascii.isDigit(part[digits])) digits += 1;
		if (digits == 0) return null;
		out[index] = std.fmt.parseInt(u64, part[0..digits], 10) catch return null;
		index += 1;
	}

	return if (index == 0) null else out;
}

test "version requirements compare by parts" {
	try std.testing.expect(satisfies("0.51.2", ">=0.50"));
	try std.testing.expect(!satisfies("0.49.9", ">=0.50"));
	try std.testing.expect(versionParts("x") == null);
}
