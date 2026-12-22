const std = @import("std");
const hypr = @import("../lib/desktop/hypr.zig");
const json = @import("../lib/text/json.zig");
const space = @import("../lib/input/space.zig");
const stepsmod = @import("../lib/input/steps.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Step = stepsmod.Step;

const Op = extern struct { kind: c_int, value: i32 = 0, x: f64 = 0, y: f64 = 0, text: ?[*:0]const u8 = null };
const Kind = enum(c_int) { move, by, down, up, scroll, press, release, text, wait };

extern "c" fn vinput_run(ops: [*]const Op, count: c_int, area: space.Area, guard: ?*const fn (?*anyopaque, c_int) callconv(.c) c_int, ctx: ?*anyopaque) c_int;

pub const Watch = struct {
	ctx: *anyopaque,
	check: *const fn (ctx: *anyopaque, step: usize) anyerror!void,
};

const Guarded = struct {
	watch: Watch,
	failure: ?anyerror = null,

	fn run(ctx: ?*anyopaque, step: c_int) callconv(.c) c_int {
		const self: *Guarded = @ptrCast(@alignCast(ctx.?));
		self.watch.check(self.watch.ctx, @intCast(step)) catch |err| {
			self.failure = err;
			return 1;
		};
		return 0;
	}
};

pub fn area(io: Io, arena: Allocator) !space.Area {
	const body = try hypr.request(io, arena, "j/monitors");
	const parsed = try json.parse(arena, body);
	return space.layout(switch (parsed.value) {
		.array => |list| list.items,
		else => return error.NoMonitor,
	});
}

pub fn run(arena: Allocator, steps: []const Step, where: space.Area, watch: ?Watch) !void {
	if (steps.len == 0) return error.BadStep;
	const ops = try arena.alloc(Op, steps.len);
	for (steps, ops) |step, *op| op.* = switch (step) {
		.move => |at| .{ .kind = @intFromEnum(Kind.move), .x = at[0], .y = at[1] },
		.by => |at| .{ .kind = @intFromEnum(Kind.by), .x = at[0], .y = at[1] },
		.down => |button| .{ .kind = @intFromEnum(Kind.down), .value = @intFromEnum(button) },
		.up => |button| .{ .kind = @intFromEnum(Kind.up), .value = @intFromEnum(button) },
		.scroll => |amount| .{ .kind = @intFromEnum(Kind.scroll), .x = @floatFromInt(amount[0]), .y = @floatFromInt(amount[1]) },
		.press => |name| .{ .kind = @intFromEnum(Kind.press), .text = try arena.dupeSentinel(u8, name, 0) },
		.release => |name| .{ .kind = @intFromEnum(Kind.release), .text = try arena.dupeSentinel(u8, name, 0) },
		.text => |body| .{ .kind = @intFromEnum(Kind.text), .text = try arena.dupeSentinel(u8, body, 0) },
		.wait => |ms| .{ .kind = @intFromEnum(Kind.wait), .value = @intCast(ms) },
	};
	var guarded: Guarded = .{ .watch = watch orelse undefined };
	return switch (vinput_run(ops.ptr, @intCast(ops.len), where, if (watch != null) Guarded.run else null, &guarded)) {
		0 => {},
		1 => guarded.failure orelse error.InputFailed,
		-2 => error.InputUnsupported,
		-4 => error.UnknownKey,
		-5 => error.OffScreen,
		-6 => error.TooManyCharacters,
		else => error.InputFailed,
	};
}

pub fn encode(arena: Allocator, steps: []const Step) ![]const u8 {
	return std.fmt.allocPrint(arena, "{f}", .{std.json.fmt(steps, .{})});
}

pub fn decode(arena: Allocator, body: []const u8) ![]const Step {
	return std.json.parseFromSliceLeaky([]const Step, arena, body, .{});
}

pub fn main(io: Io, allocator: Allocator, args: []const []const u8) !void {
	if (args.len != 1) return error.BadStep;
	var arena: std.heap.ArenaAllocator = .init(allocator);
	defer arena.deinit();
	try run(arena.allocator(), try decode(arena.allocator(), args[0]), try area(io, arena.allocator()), null);
}

test "steps survive the trip into a sandbox" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const steps = [_]Step{ .{ .move = .{ 668.5, 15 } }, .{ .down = .right }, .{ .scroll = .{ 0, -2 } }, .{ .press = "Return" }, .{ .text = "a\"ñ\n" }, .{ .wait = 40 } };
	try std.testing.expectEqualDeep(@as([]const Step, &steps), try decode(a, try encode(a, &steps)));
	try std.testing.expectError(error.BadStep, run(a, &.{}, .{}, null));
}
