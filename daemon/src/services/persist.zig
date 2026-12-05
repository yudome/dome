const std = @import("std");
const proc = @import("../lib/sys/proc.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Timestamp = std.Io.Timestamp;

pub const File = struct {
	body: []u8,
	mtime: ?Timestamp,

	pub fn deinit(self: File, allocator: Allocator) void {
		if (self.body.len > 0) allocator.free(self.body);
	}
};

pub fn load(io: Io, allocator: Allocator, path: []const u8) File {
	const body = proc.readFileOr(io, allocator, path);
	return .{ .body = body, .mtime = mtime(io, path) };
}

pub fn mtime(io: Io, path: []const u8) ?Timestamp {
	const stat = std.Io.Dir.cwd().statFile(io, path, .{}) catch return null;
	return stat.mtime;
}

pub fn changed(io: Io, path: []const u8, seen: Timestamp) bool {
	const at = mtime(io, path) orelse return false;
	return at.nanoseconds != seen.nanoseconds;
}

pub fn save(io: Io, allocator: Allocator, path: []const u8, body: []const u8) !?Timestamp {
	try proc.writeFileAtomic(io, allocator, path, body);
	return mtime(io, path);
}

pub fn lines(allocator: Allocator, items: []const []u8) ![]u8 {
	var out: std.ArrayList(u8) = .empty;
	errdefer out.deinit(allocator);

	for (items) |item| {
		try out.appendSlice(allocator, item);
		try out.append(allocator, '\n');
	}

	return out.toOwnedSlice(allocator);
}

pub fn row(out: *std.ArrayList(u8), allocator: Allocator, fields: []const []const u8) !void {
	if (out.items.len > 0) try out.append(allocator, '\n');
	for (fields, 0..) |field, index| {
		if (index > 0) try out.append(allocator, '\t');
		try out.appendSlice(allocator, field);
	}
}

test "a saved file loads back with its stamp, and rows and lines keep their shape" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const path = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/state/rows.txt", .{tmp.sub_path});
	defer allocator.free(path);

	const missing = load(io, allocator, path);
	defer missing.deinit(allocator);
	try std.testing.expectEqualStrings("", missing.body);
	try std.testing.expect(missing.mtime == null);
	try std.testing.expect(!changed(io, path, .zero));

	var out: std.ArrayList(u8) = .empty;
	defer out.deinit(allocator);
	try row(&out, allocator, &.{ "a", "b" });
	try row(&out, allocator, &.{"c"});
	try std.testing.expectEqualStrings("a\tb\nc", out.items);

	const stamp = (try save(io, allocator, path, out.items)).?;
	try std.testing.expect(!changed(io, path, stamp));
	try std.testing.expect(changed(io, path, .zero));

	const back = load(io, allocator, path);
	defer back.deinit(allocator);
	try std.testing.expectEqualStrings("a\tb\nc", back.body);
	try std.testing.expectEqual(stamp.nanoseconds, back.mtime.?.nanoseconds);

	var items = [_][]u8{ @constCast("x"), @constCast("y") };
	const text = try lines(allocator, &items);
	defer allocator.free(text);
	try std.testing.expectEqualStrings("x\ny\n", text);
}
