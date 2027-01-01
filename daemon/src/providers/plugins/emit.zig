const std = @import("std");
const configmod = @import("../../lib/config/config.zig");

const escape = @import("../../lib/text/escape.zig");

const Writer = std.Io.Writer;

fn writeValue(comptime lua: bool, writer: *Writer, value: configmod.Value) !void {
	switch (value) {
		.string => |text| {
			if (lua) try escape.lua(writer, text) else try escape.toml(writer, text);
		},
		.integer => |number| try writer.print("{d}", .{number}),
		.float => |number| try writer.print("{d}", .{number}),
		.boolean => |flag| try writer.writeAll(if (flag) "true" else "false"),
		.array => |items| {
			try writer.writeByte(if (lua) '{' else '[');
			for (items, 0..) |item, index| {
				if (index > 0) try writer.writeAll(", ");
				try writeValue(lua, writer, item);
			}
			try writer.writeByte(if (lua) '}' else ']');
		},
		.table => |table| {
			try writer.writeAll("{ ");
			for (table.entries.items, 0..) |entry, index| {
				if (index > 0) try writer.writeAll(", ");
				if (lua) {
					try writer.writeByte('[');
					try escape.lua(writer, entry.key);
					try writer.writeAll("] = ");
				} else {
					try writer.print("{s} = ", .{entry.key});
				}
				try writeValue(lua, writer, entry.value);
			}
			try writer.writeAll(" }");
		},
	}
}

pub fn writeLuaValue(writer: *Writer, value: configmod.Value) !void {
	return writeValue(true, writer, value);
}

pub fn writeTomlValue(writer: *Writer, value: configmod.Value) !void {
	return writeValue(false, writer, value);
}
