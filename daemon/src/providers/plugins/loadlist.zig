const std = @import("std");
const configmod = @import("../../lib/config/config.zig");
const proc = @import("../../lib/sys/proc.zig");
const emit = @import("emit.zig");
const escape = @import("../../lib/text/escape.zig");
const manifest_mod = @import("../../lib/text/manifest.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const validId = @import("../../lib/text/ident.zig").validId;

pub const State = struct {
	config: configmod.Config,
	ids: []const []const u8,
	error_text: []const u8,
};


pub fn read(io: Io, allocator: Allocator, arena: Allocator, path: []const u8) !State {
	const body = proc.readFile(io, allocator, path) catch |err| switch (err) {
		error.FileNotFound => "",
		else => return err,
	};
	defer if (body.len > 0) allocator.free(body);

	const parsed = configmod.Config.parse(allocator, body) catch {
		return .{
			.config = try configmod.Config.parse(arena, ""),
			.ids = &.{},
			.error_text = "plugins.toml is not valid TOML",
		};
	};

	const ids = try parsed.strings("load", arena);
	parsed.deinit();

	return .{ .config = try configmod.Config.parse(arena, body), .ids = ids, .error_text = "" };
}

pub fn write(io: Io, allocator: Allocator, arena: Allocator, path: []const u8, load_config: configmod.Config, ids: []const []const u8) !void {
	var out: Writer.Allocating = .init(arena);

	try out.writer.writeAll("load = [");
	for (ids, 0..) |id, index| {
		if (index > 0) try out.writer.writeAll(", ");
		try escape.toml(&out.writer, id);
	}
	try out.writer.writeAll("]\n");

	for (load_config.root.entries.items) |entry| {
		if (std.mem.eql(u8, entry.key, "load")) continue;

		const table = switch (entry.value) {
			.table => |inner| inner,
			else => continue,
		};

		try out.writer.print("\n[{s}]\n", .{entry.key});
		for (table.entries.items) |item| {
			if (item.value == .table) continue;
			try out.writer.print("{s} = ", .{item.key});
			try emit.writeTomlValue(&out.writer, item.value);
			try out.writer.writeAll("\n");
		}
	}

	try proc.writeFileAtomic(io, allocator, path, out.written());
}

pub fn edit(io: Io, allocator: Allocator, arena: Allocator, path: []const u8, id: []const u8, add: bool, folder_ok: bool) !void {
	if (!validId(id)) return error.BadId;

	const state = read(io, allocator, arena, path) catch return error.BadConfig;
	if (state.error_text.len > 0) return error.BadConfig;

	var ids: std.ArrayListUnmanaged([]const u8) = .empty;
	for (state.ids) |existing| {
		if (add and std.mem.eql(u8, existing, id)) return;
		if (!add and std.mem.eql(u8, existing, id)) continue;
		ids.append(arena, existing) catch return error.OutOfMemory;
	}

	if (add) {
		if (!folder_ok) return error.MissingFolder;
		ids.append(arena, id) catch return error.OutOfMemory;
	}

	try write(io, allocator, arena, path, state.config, ids.items);
}

test "editing the load list keeps options and order" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const io = std.testing.io;
	try tmp.dir.writeFile(io, .{ .sub_path = "plugins.toml", .data = "load = [\"a\"]\n\n[a]\nsize = 3\n" });
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	const path = try std.fmt.allocPrint(a, "{s}/plugins.toml", .{root});
	try edit(io, std.testing.allocator, a, path, "b", true, true);
	try edit(io, std.testing.allocator, a, path, "a", false, true);
	const state = try read(io, std.testing.allocator, a, path);
	try std.testing.expectEqual(@as(usize, 1), state.ids.len);
	try std.testing.expectEqualStrings("b", state.ids[0]);
	try std.testing.expectError(error.MissingFolder, edit(io, std.testing.allocator, a, path, "c", true, false));
}
