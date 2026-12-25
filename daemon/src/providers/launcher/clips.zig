const std = @import("std");
const localtime = @import("../../lib/text/localtime.zig");
const rank = @import("../../lib/text/rank.zig");

pub const page_bytes = 8000;

const containsIgnoreCase = rank.containsIgnoreCase;

pub fn imageMagic(body: []const u8) ?[]const u8 {
	if (body.len > 8 and std.mem.eql(u8, body[0..8], &[_]u8{ 0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a })) return "png";
	if (body.len > 3 and body[0] == 0xff and body[1] == 0xd8 and body[2] == 0xff) return "jpg";
	if (body.len > 6 and (std.mem.startsWith(u8, body, "GIF87a") or std.mem.startsWith(u8, body, "GIF89a"))) return "gif";
	if (body.len > 12 and std.mem.startsWith(u8, body, "RIFF") and std.mem.eql(u8, body[8..12], "WEBP")) return "webp";
	if (body.len > 2 and body[0] == 'B' and body[1] == 'M') return "bmp";

	return null;
}

pub fn imageFormat(preview: []const u8) []const u8 {
	if (!std.mem.startsWith(u8, preview, "[[")) return "";
	if (std.mem.indexOf(u8, preview, "binary data") == null) return "";

	const formats = [_][]const u8{ "png", "jpeg", "jpg", "gif", "webp", "bmp", "ico", "tiff", "tif" };

	for (formats) |format| {
		if (containsIgnoreCase(preview, format)) return format;
	}

	return "";
}

pub fn pageEnd(text: []const u8, start: usize) usize {
	const limit = @min(start + page_bytes, text.len);
	if (limit == text.len) return limit;

	const window = text[start..limit];
	if (std.mem.lastIndexOfScalar(u8, window, '\n')) |at| return start + at + 1;
	if (std.mem.lastIndexOfScalar(u8, window, ' ')) |at| return start + at + 1;

	var end = limit;
	while (end > start and (text[end] & 0xC0) == 0x80) end -= 1;

	return if (end > start) end else limit;
}

pub fn pageText(page: []const u8) []const u8 {
	var end = page.len;
	if (end > 0 and page[end - 1] == '\n') end -= 1;
	if (end > 0 and page[end - 1] == '\r') end -= 1;

	return page[0..end];
}

pub fn wordCount(text: []const u8) i64 {
	var count: i64 = 0;
	var words = std.mem.tokenizeAny(u8, text, " \t\r\n");

	while (words.next()) |_| count += 1;

	return count;
}

pub fn sourceOf(sources: []const u8, id: []const u8) []const u8 {
	var lines = std.mem.splitScalar(u8, sources, '\n');

	while (lines.next()) |line| {
		const at = std.mem.indexOfScalar(u8, line, ' ') orelse continue;
		if (!std.mem.eql(u8, std.mem.trim(u8, line[0..at], " \t"), id)) continue;

		return std.mem.trim(u8, line[at + 1 ..], " \t\r");
	}

	return "";
}

pub const clock = "h:mm AP";

/// When something was copied, by the calendar day it was: today, yesterday or a date.
pub fn copiedText(arena: std.mem.Allocator, at: i64, now: i64, pattern: []const u8) ![]const u8 {
	const offset = localtime.offsetAt(at);
	const day = std.time.ms_per_day;
	const days = @divFloor(now + localtime.offsetAt(now), day) - @divFloor(at + offset, day);

	var out: std.Io.Writer.Allocating = .init(arena);
	if (days <= 0) try out.writer.writeAll("Copied Today ") else if (days == 1) try out.writer.writeAll("Copied Yesterday ") else try localtime.writeStamp(&out.writer, at, offset, "'Copied 'MMM d ");
	try localtime.writeStamp(&out.writer, at, offset, pattern);
	return out.toOwnedSlice();
}

test "a copy says its day and time" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const noon = 1_766_102_400_000 - localtime.offsetAt(1_766_102_400_000) + 12 * std.time.ms_per_hour - @mod(1_766_102_400_000, std.time.ms_per_day);
	const text = try copiedText(arena.allocator(), noon, noon + std.time.ms_per_hour, clock);
	try std.testing.expectEqualStrings("Copied Today 12:00 PM", text);
	try std.testing.expectEqualStrings("Copied Yesterday 12:00 PM", try copiedText(arena.allocator(), noon, noon + std.time.ms_per_day, clock));
	try std.testing.expect(std.mem.startsWith(u8, try copiedText(arena.allocator(), noon, noon + 3 * std.time.ms_per_day, clock), "Copied Dec 1"));
}

test "pages end on lines, then spaces, and never inside a character" {
	var lines: [page_bytes + 100]u8 = undefined;
	@memset(&lines, 'a');
	lines[100] = '\n';
	try std.testing.expectEqual(@as(usize, 101), pageEnd(&lines, 0));
	try std.testing.expectEqualStrings("aa", pageText("aa\r\n"));

	@memset(&lines, 'a');
	lines[page_bytes - 10] = ' ';
	try std.testing.expectEqual(@as(usize, page_bytes - 9), pageEnd(&lines, 0));

	var wide: [page_bytes + 10]u8 = undefined;
	var index: usize = 0;
	while (index + 3 <= wide.len) : (index += 3) @memcpy(wide[index .. index + 3], "日");
	const end = pageEnd(wide[0..index], 0);
	try std.testing.expect(end > 0 and end % 3 == 0);

	try std.testing.expectEqual(@as(usize, 5), pageEnd("short", 0));
}

test "words are counted across any whitespace" {
	try std.testing.expectEqual(@as(i64, 0), wordCount(" \n\t"));
	try std.testing.expectEqual(@as(i64, 4), wordCount("one  two\nthree\tfour\n"));
}

test "clip sources and times are read by id" {
	const body = "12 Alacritty\n13 1730000000\n";

	try std.testing.expectEqualStrings("Alacritty", sourceOf(body, "12"));
	try std.testing.expectEqualStrings("1730000000", sourceOf(body, "13"));
	try std.testing.expectEqualStrings("", sourceOf(body, "14"));
}

test "clipboard previews know images from text" {
	try std.testing.expectEqualStrings("png", imageFormat("[[ binary data 100x100 png 4.2 KiB ]]"));
	try std.testing.expectEqualStrings("", imageFormat("just some text"));
	try std.testing.expectEqualStrings("helium", sourceOf("1622 Alacritty\n1625 helium\n", "1625"));
	try std.testing.expectEqualStrings("Alacritty", sourceOf("1622 Alacritty\n1625 helium\n", "1622"));
	try std.testing.expectEqualStrings("", sourceOf("1622 Alacritty\n", "9"));
}
