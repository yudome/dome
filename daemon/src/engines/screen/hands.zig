const std = @import("std");
const hypr = @import("../../lib/desktop/hypr.zig");
const json = @import("../../lib/text/json.zig");
const sock = @import("../../lib/sys/sock.zig");
const space = @import("../../lib/input/space.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const Vinput = opaque {};
extern fn vinput_open(why: *c_int) ?*Vinput;
extern fn vinput_key(v: *Vinput, code: u32, down: c_int) c_int;
extern fn vinput_button(v: *Vinput, button: u32, down: c_int) c_int;
extern fn vinput_point(v: *Vinput, x: f64, y: f64, area: space.Area) c_int;
extern fn vinput_wheel(v: *Vinput, x: f64, y: f64) c_int;
extern fn vinput_release(v: *Vinput) c_int;
extern fn vinput_close(v: *Vinput) void;

const Event = union(enum) {
	key: struct { code: u32, down: bool },
	button: struct { code: u32, down: bool },
	point: [2]f64,
	wheel: [2]f64,
	release,

	fn read(value: json.Value) ?Event {
		const down = json.flag(value, "down");
		if (json.flag(value, "release")) return .release;
		if (json.field(value, "key") != null) return .{ .key = .{ .code = std.math.cast(u32, json.integer(json.field(value, "key"))) orelse return null, .down = down } };
		if (json.field(value, "button") != null) return .{ .button = .{ .code = std.math.cast(u32, json.integer(json.field(value, "button"))) orelse return null, .down = down } };
		if (json.field(value, "x") != null) return .{ .point = .{ json.numberAt(value, "x"), json.numberAt(value, "y") } };
		if (json.field(value, "wheel_x") != null) return .{ .wheel = .{ json.numberAt(value, "wheel_x"), json.numberAt(value, "wheel_y") } };
		return null;
	}
};

fn spot(monitor: space.Area, at: [2]f64) [2]f64 {
	return .{ monitor.x + std.math.clamp(at[0], 0, 1) * (monitor.w - 1), monitor.y + std.math.clamp(at[1], 0, 1) * (monitor.h - 1) };
}

pub fn main(io: Io, allocator: Allocator, args: []const []const u8) !void {
	var arena: std.heap.ArenaAllocator = .init(allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const wish = try json.parse(a, if (args.len > 0) args[0] else "{}");
	const parsed = try json.parse(a, try hypr.request(io, a, "j/monitors"));
	const monitors = switch (parsed.value) {
		.array => |list| list.items,
		else => return error.NoMonitor,
	};
	const all = try space.layout(monitors);
	const monitor = try space.chosen(monitors, json.textAt(wish.value, "output"));

	var why: c_int = 0;
	const v = vinput_open(&why) orelse return if (why == -2) error.InputUnsupported else error.InputFailed;
	defer vinput_close(v);
	var buffer: [4096]u8 = undefined;
	var lines: sock.Connection = .{ .fd = 0, .buffer = &buffer };
	while (try lines.readLine()) |line| {
		const heard = json.parse(allocator, line) catch continue;
		defer heard.deinit();
		const rc = switch (Event.read(heard.value) orelse continue) {
			.key => |k| vinput_key(v, k.code, @intFromBool(k.down)),
			.button => |b| vinput_button(v, b.code, @intFromBool(b.down)),
			.point => |at| blk: {
				const to = spot(monitor, at);
				break :blk vinput_point(v, to[0], to[1], all);
			},
			.wheel => |by| vinput_wheel(v, by[0], by[1]),
			.release => vinput_release(v),
		};
		if (rc == -3) return error.InputFailed;
	}
}

test "events are read and the pointer stays on the shown monitor" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	try std.testing.expectEqualDeep(Event{ .key = .{ .code = 30, .down = true } }, Event.read((try json.parse(a, "{\"key\":30,\"down\":true}")).value).?);
	try std.testing.expectEqualDeep(Event{ .point = .{ 1, 0.5 } }, Event.read((try json.parse(a, "{\"x\":1.0,\"y\":0.5}")).value).?);
	try std.testing.expectEqual(@as(?Event, null), Event.read((try json.parse(a, "{\"text\":\"x\"}")).value));
	const list = (try json.parse(a, "[{\"name\":\"A\",\"x\":0,\"y\":0,\"width\":100,\"height\":100,\"scale\":1},{\"name\":\"B\",\"x\":100,\"y\":0,\"width\":200,\"height\":100,\"scale\":2}]")).value.array.items;
	const b = try space.chosen(list, "B");
	try std.testing.expectEqualDeep([2]f64{ 199, 49 }, spot(b, .{ 1, 7 }));
	try std.testing.expectError(error.NoMonitor, space.chosen(list, "C"));
}
