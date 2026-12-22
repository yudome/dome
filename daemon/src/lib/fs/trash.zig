const std = @import("std");
const guardmod = @import("guard.zig");
const proc = @import("../sys/proc.zig");
const fmt = @import("../text/fmt.zig");
const localtime = @import("../text/localtime.zig");
const spotmod = @import("spot.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Spot = spotmod.Spot;

pub const Slot = struct {
	root: []const u8,
	base: []const u8,
	name: []const u8,

	pub fn file(self: Slot, arena: Allocator) ![]const u8 {
		return std.fmt.allocPrint(arena, "{s}/files/{s}", .{ self.root, self.name });
	}

	pub fn info(self: Slot, arena: Allocator) ![]const u8 {
		return std.fmt.allocPrint(arena, "{s}/info/{s}.trashinfo", .{ self.root, self.name });
	}
};

pub fn homeRoot(io: Io, arena: Allocator) ![]const u8 {
	return std.fmt.allocPrint(arena, "{s}/Trash", .{proc.dataHome(io, arena)});
}

pub fn plan(io: Io, arena: Allocator, mounts: *const guardmod.Guard, home: []const u8, path: []const u8, dev: u64, tag: []const u8) !Slot {
	const base = std.fs.path.basename(path);
	const room = 255 - ".trashinfo".len - tag.len - 1;
	const name = try std.fmt.allocPrint(arena, "{s}.{s}", .{ base[0..@min(base.len, room)], tag });
	try Io.Dir.cwd().createDirPath(io, std.fs.path.dirname(home).?);
	const here = try Spot.open(io, arena, home);
	defer here.close(io);
	const holder = try Spot.open(io, arena, std.fs.path.dirname(here.path).?);
	defer holder.close(io);
	if ((try holder.identity()).dev == dev) return .{ .root = here.path, .base = "", .name = name };
	const top = mounts.mountRoot(path);
	const separator: []const u8 = if (top.len == 1) "" else "/";
	return .{ .root = try std.fmt.allocPrint(arena, "{s}{s}.Trash-{d}", .{ top, separator, std.os.linux.getuid() }), .base = top, .name = name };
}

pub fn put(io: Io, arena: Allocator, from: Spot, slot: Slot) !void {
	for ([_][]const u8{ slot.root, try std.fmt.allocPrint(arena, "{s}/files", .{slot.root}), try std.fmt.allocPrint(arena, "{s}/info", .{slot.root}) }) |dir| {
		Io.Dir.cwd().createDir(io, dir, @enumFromInt(0o700)) catch |err| if (err != error.PathAlreadyExists) return error.NoTrash;
	}
	const to = Spot.exact(arena, try slot.file(arena)) catch return error.NoTrash;
	defer to.close(io);
	const info = Spot.exact(arena, try slot.info(arena)) catch return error.NoTrash;
	defer info.close(io);

	const now = fmt.nowMs(io);
	const listed = if (slot.base.len > 1) from.path[slot.base.len + 1 ..] else from.path;
	var body: Io.Writer.Allocating = .init(arena);
	try body.writer.writeAll("[Trash Info]\nPath=");
	try escape(&body.writer, listed);
	try body.writer.print("\nDeletionDate={s}\n", .{try localtime.strftime(arena, now, localtime.offsetAt(now), "%Y-%m-%dT%H:%M:%S")});
	{
		var file = info.dir.createFile(io, info.name, .{ .exclusive = true, .permissions = @enumFromInt(0o600) }) catch return error.AlreadyExists;
		defer file.close(io);
		errdefer info.dir.deleteFile(io, info.name) catch {};
		try file.writeStreamingAll(io, body.written());
	}
	from.moveTo(to) catch |err| {
		info.dir.deleteFile(io, info.name) catch {};
		return if (err == error.CrossDevice) error.NoTrash else err;
	};
}

pub fn restore(io: Io, arena: Allocator, file: []const u8, to_path: []const u8) !void {
	const from = try Spot.open(io, arena, file);
	defer from.close(io);
	const to = try Spot.open(io, arena, to_path);
	defer to.close(io);
	try from.moveTo(to);
	try forget(io, arena, from.path);
}

pub fn forget(io: Io, arena: Allocator, file: []const u8) !void {
	const files = std.fs.path.dirname(file) orelse return;
	if (!std.mem.eql(u8, std.fs.path.basename(files), "files")) return;
	const info = try std.fmt.allocPrint(arena, "{s}/info/{s}.trashinfo", .{ std.fs.path.dirname(files).?, std.fs.path.basename(file) });
	Io.Dir.cwd().deleteFile(io, info) catch {};
}

pub const Item = struct { file: []const u8, path: []const u8, deleted: []const u8 };

pub fn list(io: Io, arena: Allocator, root: []const u8, base: []const u8, out: *std.ArrayList(Item)) !void {
	const info = try std.fmt.allocPrint(arena, "{s}/info", .{root});
	var dir = Io.Dir.cwd().openDir(io, info, .{ .iterate = true }) catch return;
	defer dir.close(io);
	var names = dir.iterate();
	while (try names.next(io)) |entry| {
		if (!std.mem.endsWith(u8, entry.name, ".trashinfo")) continue;
		const body = dir.readFileAlloc(io, entry.name, arena, .limited(16 * 1024)) catch continue;
		var path: []const u8 = "";
		var deleted: []const u8 = "";
		var lines = std.mem.splitScalar(u8, body, '\n');
		while (lines.next()) |line| {
			if (std.mem.startsWith(u8, line, "Path=")) path = unescape(arena, line[5..]) catch "";
			if (std.mem.startsWith(u8, line, "DeletionDate=")) deleted = line[13..];
		}
		if (path.len == 0) continue;
		if (path[0] != '/') path = if (base.len > 0) try std.fmt.allocPrint(arena, "{s}/{s}", .{ if (base.len == 1) "" else base, path }) else continue;
		const file = try std.fmt.allocPrint(arena, "{s}/files/{s}", .{ root, entry.name[0 .. entry.name.len - ".trashinfo".len] });
		if (Io.Dir.cwd().statFile(io, file, .{ .follow_symlinks = false })) |_| {} else |_| continue;
		try out.append(arena, .{ .file = file, .path = path, .deleted = deleted });
	}
}

pub fn escape(writer: *Io.Writer, text: []const u8) !void {
	for (text) |byte| {
		if (std.ascii.isAlphanumeric(byte) or std.mem.indexOfScalar(u8, "/-_.~", byte) != null) try writer.writeByte(byte) else try writer.print("%{X:0>2}", .{byte});
	}
}

pub fn unescape(arena: Allocator, text: []const u8) ![]const u8 {
	var out: std.ArrayList(u8) = .empty;
	var at: usize = 0;
	while (at < text.len) : (at += 1) {
		if (text[at] != '%') {
			try out.append(arena, text[at]);
			continue;
		}
		if (at + 2 >= text.len) return error.BadEscape;
		try out.append(arena, try std.fmt.parseInt(u8, text[at + 1 ..][0..2], 16));
		at += 2;
	}
	return out.items;
}

test "trash paths escape every byte that is not plain and read back" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	var out: Io.Writer.Allocating = .init(arena.allocator());
	try escape(&out.writer, "/a b/ñ%\n");
	try std.testing.expectEqualStrings("/a%20b/%C3%B1%25%0A", out.written());
	try std.testing.expectEqualStrings("/a b/ñ%\n", try unescape(arena.allocator(), out.written()));
	try std.testing.expectError(error.BadEscape, unescape(arena.allocator(), "a%2"));
}
