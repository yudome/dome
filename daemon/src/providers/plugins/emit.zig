const std = @import("std");
const configmod = @import("../../lib/config/config.zig");

const escape = @import("../../lib/text/escape.zig");

const Writer = std.Io.Writer;

pub fn writeLuaValue(writer: *Writer, value: configmod.Value) !void {
	switch (value) {
		.string => |text| try escape.lua(writer, text),
		.integer => |number| try writer.print("{d}", .{number}),
		.float => |number| try writer.print("{d}", .{number}),
		.boolean => |flag| try writer.writeAll(if (flag) "true" else "false"),
		.array => |items| {
			try writer.writeByte('{');
			for (items, 0..) |item, index| {
				if (index > 0) try writer.writeAll(", ");
				try writeLuaValue(writer, item);
			}
			try writer.writeByte('}');
		},
		.table => |table| {
			try writer.writeAll("{ ");
			for (table.entries.items, 0..) |entry, index| {
				if (index > 0) try writer.writeAll(", ");
				try writer.writeAll("[");
				try escape.lua(writer, entry.key);
				try writer.writeAll("] = ");
				try writeLuaValue(writer, entry.value);
			}
			try writer.writeAll(" }");
		},
	}
}

pub fn writeTomlValue(writer: *Writer, value: configmod.Value) !void {
	switch (value) {
		.string => |text| try escape.toml(writer, text),
		.integer => |number| try writer.print("{d}", .{number}),
		.float => |number| try writer.print("{d}", .{number}),
		.boolean => |flag| try writer.writeAll(if (flag) "true" else "false"),
		.array => |items| {
			try writer.writeByte('[');
			for (items, 0..) |item, index| {
				if (index > 0) try writer.writeAll(", ");
				try writeTomlValue(writer, item);
			}
			try writer.writeByte(']');
		},
		.table => |table| {
			try writer.writeAll("{ ");
			for (table.entries.items, 0..) |entry, index| {
				if (index > 0) try writer.writeAll(", ");
				try writer.print("{s} = ", .{entry.key});
				try writeTomlValue(writer, entry.value);
			}
			try writer.writeAll(" }");
		},
	}
}
