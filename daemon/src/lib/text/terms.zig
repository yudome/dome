const std = @import("std");

const max_term = 64;

pub const Terms = struct {
	text: []const u8,
	at: usize = 0,
	buffer: [max_term]u8 = undefined,

	pub fn next(self: *Terms) ?[]const u8 {
		var len: usize = 0;
		while (self.at < self.text.len) {
			const size = std.unicode.utf8ByteSequenceLength(self.text[self.at]) catch 0;
			const end = @min(self.at + @max(size, 1), self.text.len);
			const point: u21 = if (size == 0) ' ' else std.unicode.utf8Decode(self.text[self.at..end]) catch ' ';
			const alone = ideograph(point);
			if (alone and len > 0) return self.buffer[0..len];
			self.at = if (point == ' ' and size > 1) self.at + 1 else end;
			if (point >= 0x300 and point <= 0x36f) continue;
			if (!word(point)) {
				if (len > 0) return self.buffer[0..len];
				continue;
			}
			var bytes: [4]u8 = undefined;
			const count = std.unicode.utf8Encode(fold(point), &bytes) catch continue;
			if (len + count <= max_term) {
				@memcpy(self.buffer[len..][0..count], bytes[0..count]);
				len += count;
			}
			if (alone) return self.buffer[0..len];
		}
		return if (len > 0) self.buffer[0..len] else null;
	}
};

pub fn of(text: []const u8) Terms {
	return .{ .text = text };
}

fn word(point: u21) bool {
	if (point < 0x80) return std.ascii.isAlphanumeric(@intCast(point));
	return switch (point) {
		0x80...0xbf, 0xd7, 0xf7, 0x2000...0x206f, 0x3000...0x303f, 0xff00...0xff0f => false,
		else => true,
	};
}

fn ideograph(point: u21) bool {
	return switch (point) {
		0x3040...0x30ff, 0x3400...0x9fff, 0xf900...0xfaff => true,
		else => false,
	};
}

fn fold(point: u21) u21 {
	return switch (point) {
		'A'...'Z' => point + 32,
		0xc0...0xc5, 0xe0...0xe5 => 'a',
		0xc7, 0xe7 => 'c',
		0xc8...0xcb, 0xe8...0xeb => 'e',
		0xcc...0xcf, 0xec...0xef => 'i',
		0xd1, 0xf1 => 'n',
		0xd2...0xd6, 0xd8, 0xf2...0xf6, 0xf8 => 'o',
		0xd9...0xdc, 0xf9...0xfc => 'u',
		0xdd, 0xfd, 0xff => 'y',
		0xd0, 0xde => point + 32,
		0x391...0x3a9, 0x410...0x42f => point + 32,
		0x400...0x40f => point + 80,
		else => point,
	};
}

test "words fold case and accents, and broken text does not stop them" {
	const cases = [_]struct { []const u8, []const []const u8 }{
		.{ "Limpia el Correo, por favor.", &.{ "limpia", "el", "correo", "por", "favor" } },
		.{ "Año ORGANIZACIÓN cafe\u{301}", &.{ "ano", "organizacion", "cafe" } },
		.{ "a\xff\xc3b.pdf", &.{ "a", "b", "pdf" } },
		.{ "日本x", &.{ "日", "本", "x" } },
		.{ " \u{a0}— ", &.{} },
	};
	for (cases) |case| {
		var terms = of(case[0]);
		for (case[1]) |want| try std.testing.expectEqualStrings(want, terms.next().?);
		try std.testing.expect(terms.next() == null);
	}
	const run: [200]u8 = @splat('x');
	var long = of(&run);
	try std.testing.expectEqual(@as(usize, max_term), long.next().?.len);
	try std.testing.expect(long.next() == null);
}
