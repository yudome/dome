const std = @import("std");

pub fn validId(id: []const u8) bool {
	if (id.len == 0 or id.len > 80) return false;
	var at: usize = 0;
	if (id[0] == '_') at = 1;
	if (at >= id.len or !std.ascii.isLower(id[at])) return false;
	at += 1;
	while (at < id.len) : (at += 1) {
		const byte = id[at];
		if (!std.ascii.isLower(byte) and !std.ascii.isDigit(byte) and byte != '-') return false;
	}

	return true;
}

test "ids start lower or underscore" {
	try std.testing.expect(validId("_a-b1") and !validId("A") and !validId(""));
}
