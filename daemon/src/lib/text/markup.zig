const std = @import("std");

const Allocator = std.mem.Allocator;

pub const Run = struct {
	text: []const u8,
	bold: bool = false,
	italic: bool = false,
	underline: bool = false,
};

const Tag = struct { name: []const u8, closing: bool, end: usize };

/// The runs of a message. Text without a tag or an entity comes back as it is, in one run.
pub fn parse(arena: Allocator, body: []const u8) ![]const Run {
	var runs: std.ArrayListUnmanaged(Run) = .empty;
	if (body.len == 0) return runs.items;

	if (!marked(body)) {
		try runs.append(arena, .{ .text = body });
		return runs.items;
	}

	var words: std.ArrayListUnmanaged(u8) = .empty;
	var bold: usize = 0;
	var italic: usize = 0;
	var underline: usize = 0;
	var spaced = true;
	var at: usize = 0;

	while (at < body.len) {
		if (tagAt(body, at)) |tag| {
			at = tag.end;

			if (is(tag.name, &.{ "br", "p", "div", "li" })) {
				if (words.items.len > 0 or runs.items.len > 0) try words.append(arena, '\n');
				spaced = true;
				continue;
			}

			const depth = if (is(tag.name, &.{ "b", "strong" })) &bold else if (is(tag.name, &.{ "i", "em" })) &italic else if (is(tag.name, &.{ "u", "a" })) &underline else continue;
			try flush(arena, &runs, &words, bold, italic, underline);
			depth.* = if (tag.closing) depth.* -| 1 else depth.* + 1;
			continue;
		}

		if (entityAt(body, at)) |entity| {
			var buffer: [4]u8 = undefined;
			const len = std.unicode.utf8Encode(entity.code, &buffer) catch 0;
			try words.appendSlice(arena, buffer[0..len]);
			spaced = false;
			at = entity.end;
			continue;
		}

		const blank = std.ascii.isWhitespace(body[at]);
		if (!blank or !spaced) try words.append(arena, if (blank) ' ' else body[at]);
		spaced = blank;
		at += 1;
	}

	try flush(arena, &runs, &words, bold, italic, underline);
	return runs.items;
}

fn flush(arena: Allocator, runs: *std.ArrayListUnmanaged(Run), words: *std.ArrayListUnmanaged(u8), bold: usize, italic: usize, underline: usize) !void {
	if (words.items.len == 0) return;
	try runs.append(arena, .{ .text = try words.toOwnedSlice(arena), .bold = bold > 0, .italic = italic > 0, .underline = underline > 0 });
}

fn marked(body: []const u8) bool {
	for (0..body.len) |at| {
		if (tagAt(body, at) != null or entityAt(body, at) != null) return true;
	}

	return false;
}

fn is(name: []const u8, all: []const []const u8) bool {
	for (all) |one| {
		if (std.ascii.eqlIgnoreCase(name, one)) return true;
	}

	return false;
}

fn tagAt(body: []const u8, at: usize) ?Tag {
	if (body[at] != '<') return null;

	const closing = at + 1 < body.len and body[at + 1] == '/';
	const start = at + 1 + @intFromBool(closing);
	if (start >= body.len or !std.ascii.isAlphabetic(body[start])) return null;

	var stop = start;
	while (stop < body.len and std.ascii.isAlphanumeric(body[stop])) stop += 1;
	const end = std.mem.indexOfScalarPos(u8, body, stop, '>') orelse return null;

	return .{ .name = body[start..stop], .closing = closing, .end = end + 1 };
}

fn entityAt(body: []const u8, at: usize) ?struct { code: u21, end: usize } {
	if (body[at] != '&') return null;

	const end = std.mem.indexOfScalarPos(u8, body, at, ';') orelse return null;
	const name = body[at + 1 .. end];
	if (name.len == 0 or name.len > 8) return null;

	if (name[0] == '#') {
		const hex = name.len > 1 and (name[1] == 'x' or name[1] == 'X');
		const code = std.fmt.parseInt(u21, name[if (hex) 2 else 1..], if (hex) 16 else 10) catch return null;
		return .{ .code = if (std.unicode.utf8ValidCodepoint(code)) code else 0xfffd, .end = end + 1 };
	}

	const known = [_]struct { []const u8, u21 }{ .{ "amp", '&' }, .{ "lt", '<' }, .{ "gt", '>' }, .{ "quot", '"' }, .{ "apos", '\'' }, .{ "nbsp", 0xa0 } };
	for (known) |one| {
		if (std.mem.eql(u8, one[0], name)) return .{ .code = one[1], .end = end + 1 };
	}

	return null;
}

test "plain words stay as they are" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const runs = try parse(arena.allocator(), "2 < 3 & a  b\nnext");
	try std.testing.expectEqual(@as(usize, 1), runs.len);
	try std.testing.expectEqualStrings("2 < 3 & a  b\nnext", runs[0].text);
	try std.testing.expectEqual(@as(usize, 0), (try parse(arena.allocator(), "")).len);
}

test "tags become runs and entities become letters" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const runs = try parse(arena.allocator(), "At <b>nine</b>,\n the <i>blue <b>one</b></i> &amp; a &#x70;en<br/>Bye</b>");
	const want = [_]Run{ .{ .text = "At " }, .{ .text = "nine", .bold = true }, .{ .text = ", the " }, .{ .text = "blue ", .italic = true }, .{ .text = "one", .bold = true, .italic = true }, .{ .text = " & a pen\nBye" } };
	try std.testing.expectEqual(want.len, runs.len);
	for (want, runs) |a, b| {
		try std.testing.expectEqualStrings(a.text, b.text);
		try std.testing.expectEqual(.{ a.bold, a.italic }, .{ b.bold, b.italic });
	}
}

test "broken marks do not break the message" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const runs = try parse(arena.allocator(), "<b>open &lt;b &nope; &#xffffffff; <");
	try std.testing.expectEqual(@as(usize, 1), runs.len);
	try std.testing.expect(runs[0].bold);
	try std.testing.expectEqualStrings("open <b &nope; &#xffffffff; <", runs[0].text);
}
