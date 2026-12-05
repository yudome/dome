const std = @import("std");

const Writer = std.Io.Writer;

pub fn lua(writer: *Writer, text: []const u8) !void {
	try writer.writeByte('"');
	for (text) |byte| {
		switch (byte) {
			'"', '\\' => {
				try writer.writeByte('\\');
				try writer.writeByte(byte);
			},
			'\n' => try writer.writeAll("\\n"),
			'\r' => try writer.writeAll("\\r"),
			else => try writer.writeByte(byte),
		}
	}
	try writer.writeByte('"');
}

pub fn zsh(writer: *Writer, text: []const u8) !void {
	try writer.writeByte('\'');
	for (text) |byte| {
		if (byte == '\'') {
			try writer.writeAll("'\\''");
		} else {
			try writer.writeByte(byte);
		}
	}
	try writer.writeByte('\'');
}

pub fn toml(writer: *Writer, text: []const u8) !void {
	try writer.writeByte('"');
	for (text) |byte| {
		switch (byte) {
			'"', '\\' => {
				try writer.writeByte('\\');
				try writer.writeByte(byte);
			},
			'\n' => try writer.writeAll("\\n"),
			'\r' => try writer.writeAll("\\r"),
			'\t' => try writer.writeAll("\\t"),
			else => try writer.writeByte(byte),
		}
	}
	try writer.writeByte('"');
}

test "escaped strings round trip their quotes" {
	var out: std.Io.Writer.Allocating = .init(std.testing.allocator);
	defer out.deinit();
	try lua(&out.writer, "a\"b");
	try toml(&out.writer, "a\tb");
	try zsh(&out.writer, "a'b");
	try std.testing.expectEqualStrings("\"a\\\"b\"\"a\\tb\"'a'\\''b'", out.written());
}
