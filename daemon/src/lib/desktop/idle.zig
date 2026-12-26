const std = @import("std");
const sleep = @import("../sys/sleep.zig");

pub const Slot = enum(c_int) { lock = 0, sleep = 1 };

const Watch = opaque {};
const look_ms = 5000;
const retry_ms = 5000;

extern fn idle_open(ctx: *anyopaque, event: *const fn (*anyopaque, c_int) callconv(.c) void) ?*Watch;
extern fn idle_set(watch: *Watch, slot: c_int, timeout_ms: u32) void;
extern fn idle_wait(watch: *Watch, timeout_ms: c_int) c_int;
extern fn idle_close(watch: *Watch) void;

/// Tells `T.idled` when nobody touched the seat for as long as `T.patience` asks for that slot.
/// Zero turns a slot off; a new answer is picked up within five seconds.
pub fn run(comptime T: type, context: *T) void {
	const Event = struct {
		fn idled(ctx: *anyopaque, slot: c_int) callconv(.c) void {
			const self: *T = @ptrCast(@alignCast(ctx));
			self.idled(@enumFromInt(slot));
		}
	};
	while (true) {
		if (idle_open(context, Event.idled)) |watch| {
			defer idle_close(watch);
			while (true) {
				for (std.enums.values(Slot)) |slot| idle_set(watch, @intFromEnum(slot), context.patience(slot));
				if (idle_wait(watch, look_ms) != 0) break;
			}
		}
		sleep.ms(retry_ms);
	}
}
