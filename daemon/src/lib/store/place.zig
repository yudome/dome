const std = @import("std");
const paths = @import("../sys/paths.zig");
const proc = @import("../sys/proc.zig");
const json = @import("../text/json.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Place = struct {
	x: i32,
	y: i32,

	pub fn of(value: json.Value) Place {
		return .{ .x = whole(json.numberAt(value, "x")), .y = whole(json.numberAt(value, "y")) };
	}

	pub fn parse(body: []const u8) ?Place {
		var it = std.mem.tokenizeAny(u8, body, " \t\r\n");
		const x = std.fmt.parseInt(i32, it.next() orelse return null, 10) catch return null;
		const y = std.fmt.parseInt(i32, it.next() orelse return null, 10) catch return null;
		return .{ .x = x, .y = y };
	}

	pub fn load(io: Io, allocator: Allocator, rel: []const u8) ?Place {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		return parse(proc.readFile(io, a, paths.stateFile(io, a, rel)) catch return null);
	}

	pub fn save(self: Place, io: Io, allocator: Allocator, rel: []const u8) !void {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		try proc.writeFileAtomic(io, a, paths.stateFile(io, a, rel), try std.fmt.allocPrint(a, "{d} {d}\n", .{ self.x, self.y }));
	}
};

fn whole(value: f64) i32 {
	return std.math.lossyCast(i32, @round(value));
}

test "a position parses two integers and rejects junk" {
	try std.testing.expectEqual(Place{ .x = 12, .y = -4 }, Place.parse("12 -4\n").?);
	try std.testing.expect(Place.parse("12") == null);
	try std.testing.expect(Place.parse("a b") == null);
}
