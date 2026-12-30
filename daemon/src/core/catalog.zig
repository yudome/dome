const std = @import("std");
const sortmod = @import("../lib/sort.zig");
const json = @import("../lib/text/json.zig");

const Allocator = std.mem.Allocator;
const Writer = std.Io.Writer;

pub const Safety = enum { safe, confirm };

pub const Kind = enum { string, integer, number, boolean, object, array, any };

pub const Arg = struct {
	name: []const u8,
	kind: Kind,
	optional: bool = false,
	values: []const []const u8 = &.{},
	confirm_values: []const []const u8 = &.{},
	min: ?f64 = null,
	max: ?f64 = null,
};

pub const Spec = struct {
	name: []const u8,
	summary: []const u8,
	args: []const Arg,
	safety: Safety,
	hidden: bool = false,
	reads: bool = false,
};

pub fn s(name: []const u8) Arg {
	return .{ .name = name, .kind = .string };
}

pub fn i(name: []const u8) Arg {
	return .{ .name = name, .kind = .integer };
}

pub fn n(name: []const u8) Arg {
	return .{ .name = name, .kind = .number };
}

pub fn b(name: []const u8) Arg {
	return .{ .name = name, .kind = .boolean };
}

pub fn o(name: []const u8) Arg {
	return .{ .name = name, .kind = .object };
}

pub fn a(name: []const u8) Arg {
	return .{ .name = name, .kind = .array };
}

pub fn any(name: []const u8) Arg {
	return .{ .name = name, .kind = .any };
}

pub fn opt(arg: Arg) Arg {
	var out = arg;
	out.optional = true;
	return out;
}

pub fn e(name: []const u8, values: []const []const u8) Arg {
	return .{ .name = name, .kind = .string, .values = values };
}

pub fn ev(name: []const u8, values: []const []const u8, confirm_values: []const []const u8) Arg {
	return .{ .name = name, .kind = .string, .values = values, .confirm_values = confirm_values };
}

pub fn ir(name: []const u8, min: ?f64, max: ?f64) Arg {
	return .{ .name = name, .kind = .integer, .min = min, .max = max };
}

pub fn nr(name: []const u8, min: ?f64, max: ?f64) Arg {
	return .{ .name = name, .kind = .number, .min = min, .max = max };
}

pub fn Command(comptime T: type) type {
	return struct {
		spec: Spec,
		run: *const fn (self: *T, value: json.Value) void,
	};
}

pub fn Call(comptime T: type) type {
	return struct {
		spec: Spec,
		run: *const fn (self: *T, args: json.Value, allocator: Allocator) anyerror![]u8,
	};
}

pub fn specsOf(comptime entries: anytype) []const Spec {
	const count = entries.len;
	const result = comptime blk: {
		var list: [count]Spec = undefined;
		for (entries, 0..) |entry, index| list[index] = entry.spec;
		break :blk list;
	};
	return &result;
}

pub fn dispatchCommand(comptime T: type, self: *T, comptime entries: anytype, value: json.Value) void {
	if (comptime @hasDecl(T, "raw_command") and T.raw_command) {
		const text = json.text(value);
		inline for (entries) |entry| {
			if (std.mem.eql(u8, text, entry.spec.name)) entry.run(self, value);
		}
		return;
	}

	inline for (entries) |entry| {
		if (json.field(value, entry.spec.name) != null) entry.run(self, value);
	}
}

pub fn dispatchCall(comptime T: type, self: *T, comptime entries: anytype, method: []const u8, args: json.Value, allocator: Allocator) anyerror![]u8 {
	inline for (entries) |entry| {
		if (std.mem.eql(u8, method, entry.spec.name)) return entry.run(self, args, allocator);
	}
	return error.UnknownMethod;
}

pub fn hasCall(comptime entries: anytype, method: []const u8) bool {
	inline for (entries) |entry| {
		if (std.mem.eql(u8, method, entry.spec.name)) return true;
	}
	return false;
}

const Flat = struct {
	spec: Spec,
	name: []const u8,
};

fn byName(_: void, left: Flat, right: Flat) bool {
	return std.mem.lessThan(u8, left.name, right.name);
}

fn sameSpec(left: Spec, right: Spec) bool {
	if (!std.mem.eql(u8, left.name, right.name)) return false;
	if (!std.mem.eql(u8, left.summary, right.summary)) return false;
	if (left.safety != right.safety) return false;
	if (left.hidden != right.hidden or left.reads != right.reads) return false;
	if (left.args.len != right.args.len) return false;
	for (left.args, right.args) |left_arg, right_arg| {
		if (!std.mem.eql(u8, left_arg.name, right_arg.name)) return false;
		if (left_arg.kind != right_arg.kind) return false;
		if (left_arg.optional != right_arg.optional) return false;
		if (left_arg.min != right_arg.min or left_arg.max != right_arg.max) return false;
		if (left_arg.values.len != right_arg.values.len) return false;
		for (left_arg.values, right_arg.values) |x, y| {
			if (!std.mem.eql(u8, x, y)) return false;
		}
		if (left_arg.confirm_values.len != right_arg.confirm_values.len) return false;
		for (left_arg.confirm_values, right_arg.confirm_values) |x, y| {
			if (!std.mem.eql(u8, x, y)) return false;
		}
	}
	return true;
}

pub fn buildJson(providers: anytype, allocator: Allocator) ![]u8 {
	return build(providers, allocator, true);
}

pub fn buildVisibleJson(providers: anytype, allocator: Allocator) ![]u8 {
	return build(providers, allocator, false);
}

fn build(providers: anytype, allocator: Allocator, include_hidden: bool) ![]u8 {
	var list: std.ArrayListUnmanaged(Flat) = .empty;
	defer {
		for (list.items) |item| allocator.free(item.name);
		list.deinit(allocator);
	}

	for (providers) |provider| {
		const groups = [_][]const Spec{ provider.catalog_commands, provider.catalog_calls };
		for (groups) |specs| {
			for (specs) |spec| {
				if (!include_hidden and spec.hidden) continue;
				const name = try std.fmt.allocPrint(allocator, "{s}.{s}", .{ provider.key, spec.name });
				errdefer allocator.free(name);
				try list.append(allocator, .{ .spec = spec, .name = name });
			}
		}
	}

	sortmod.stable(Flat, list.items, {}, byName);

	var out: Writer.Allocating = .init(allocator);
	errdefer out.deinit();
	try out.writer.writeByte('[');
	var previous: ?Flat = null;
	var count: usize = 0;
	for (list.items) |item| {
		if (previous) |last| {
			if (std.mem.eql(u8, item.name, last.name)) {
				if (!sameSpec(item.spec, last.spec)) return error.DuplicateCommand;
				continue;
			}
		}
		if (count > 0) try out.writer.writeByte(',');
		try writeEntry(&out.writer, item.name, item.spec);
		previous = item;
		count += 1;
	}
	try out.writer.writeByte(']');
	return out.toOwnedSlice();
}

fn writeEntry(writer: *Writer, name: []const u8, spec: Spec) !void {
	try writer.writeAll("{\"name\":");
	try json.encodeText(writer, name);
	try writer.writeAll(",\"summary\":");
	try json.encodeText(writer, spec.summary);
	try writer.writeAll(",\"args\":");
	try writeArgs(writer, spec.args);
	try writer.writeAll(",\"safety\":");
	try json.encodeText(writer, @tagName(spec.safety));
	try writer.writeAll(",\"hidden\":");
	try writer.writeAll(if (spec.hidden) "true" else "false");
	try writer.writeAll(if (spec.reads) ",\"reads\":true" else ",\"reads\":false");
	try writer.writeByte('}');
}

pub fn needsConfirm(spec: Spec, args: json.Value) bool {
	var marked = false;
	for (spec.args) |arg| {
		if (arg.confirm_values.len == 0) continue;
		const value = json.textAt(args, arg.name);
		for (arg.confirm_values) |item| if (std.mem.eql(u8, item, value)) return true;
		for (arg.values) |item| marked = marked or std.mem.eql(u8, item, value);
	}
	return spec.safety == .confirm and !marked;
}

fn kindName(kind: Kind) []const u8 {
	return switch (kind) {
		.string => "string",
		.integer => "integer",
		.number => "number",
		.boolean => "boolean",
		.object => "object",
		.array => "array",
		.any => "any",
	};
}

fn writeArgs(writer: *Writer, args: []const Arg) !void {
	try writer.writeByte('{');
	for (args, 0..) |arg, index| {
		if (index > 0) try writer.writeByte(',');
		try json.encodeText(writer, arg.name);
		try writer.writeByte(':');
		try writer.writeByte('"');
		try writer.writeAll(kindName(arg.kind));
		if (arg.values.len > 0) {
			try writer.writeByte(':');
			for (arg.values, 0..) |value, at| {
				if (at > 0) try writer.writeByte('|');
				try writer.writeAll(value);
				if (arg.confirm_values.len > 0) {
					var confirm = false;
					for (arg.confirm_values) |marked| {
						if (std.mem.eql(u8, marked, value)) confirm = true;
					}
					try writer.writeAll(if (confirm) "=confirm" else "=safe");
				}
			}
		}
		if (arg.min) |min| {
			if (arg.max) |max| {
				try writer.print(":{d}..{d}", .{ min, max });
			} else {
				try writer.print(":>={d}", .{min});
			}
		} else if (arg.max) |max| {
			try writer.print(":<={d}", .{max});
		}
		if (arg.optional) try writer.writeByte('?');
		try writer.writeByte('"');
	}
	try writer.writeByte('}');
}

pub fn validate(allocator: Allocator, providers: anytype) !void {
	var seen: std.StringHashMapUnmanaged(Spec) = .empty;
	defer {
		var it = seen.iterator();
		while (it.next()) |entry| allocator.free(entry.key_ptr.*);
		seen.deinit(allocator);
	}
	for (providers) |provider| {
		const groups = [_][]const Spec{ provider.catalog_commands, provider.catalog_calls };
		for (groups) |specs| {
			for (specs) |spec| {
				if (spec.name.len == 0) return error.EmptyCommand;
				if (spec.summary.len == 0) return error.EmptySummary;
				for (spec.args) |arg| {
					if (arg.name.len == 0) return error.EmptyArg;
					if (arg.min != null and arg.max != null and arg.min.? > arg.max.?) return error.BadRange;
					for (arg.values) |value| if (value.len == 0) return error.EmptyEnum;
					for (arg.confirm_values) |marked| {
						var found = false;
						for (arg.values) |value| {
							if (std.mem.eql(u8, value, marked)) found = true;
						}
						if (!found) return error.UnknownEnumSafety;
					}
				}
				const name = try std.fmt.allocPrint(allocator, "{s}.{s}", .{ provider.key, spec.name });
				const entry = seen.getOrPut(allocator, name) catch |err| {
					allocator.free(name);
					return err;
				};
				if (entry.found_existing) {
					allocator.free(name);
					if (!sameSpec(entry.value_ptr.*, spec)) return error.DuplicateCommand;
					continue;
				}
				entry.value_ptr.* = spec;
			}
		}
	}
}
