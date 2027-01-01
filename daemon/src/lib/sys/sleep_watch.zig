const std = @import("std");
const inhibit = @import("inhibit.zig");
const dbus = @import("dbus.zig");

const match: [*:0]const u8 = "type='signal',sender='org.freedesktop.login1',interface='org.freedesktop.login1.Manager',member='PrepareForSleep',path='/org/freedesktop/login1'";
const lock_match: [*:0]const u8 = "type='signal',sender='org.freedesktop.login1',interface='org.freedesktop.login1.Session',member='Lock'";

/// Calls `before` while a logind delay inhibitor holds the host awake, and
/// `after` once it is back, then takes the inhibitor again. Runs forever.
pub fn Watch(comptime Context: type) type {
	return struct {
		context: *Context,
		before: *const fn (*Context) void,
		after: *const fn (*Context) void,
		lock: ?*const fn (*Context) void = null,
		why: [*:0]const u8 = "pause the virtual machines",
		fd: c_int = -1,

		const Self = @This();

		fn onLock(_: ?*dbus.Message, userdata: ?*anyopaque, _: ?*dbus.Error) callconv(.c) c_int {
			const self: *Self = @ptrCast(@alignCast(userdata.?));
			self.lock.?(self.context);
			return 0;
		}

		fn onSignal(message: ?*dbus.Message, userdata: ?*anyopaque, _: ?*dbus.Error) callconv(.c) c_int {
			const self: *Self = @ptrCast(@alignCast(userdata.?));
			var going: c_int = 0;
			if (dbus.sd_bus_message_read(message.?, "b", &going) < 0) return 0;
			if (going != 0) {
				self.before(self.context);
				inhibit.release(self.fd);
				self.fd = -1;
			} else {
				self.after(self.context);
				if (self.fd < 0) self.fd = inhibit.take("sleep", self.why, "delay");
			}
			return 0;
		}

		pub fn run(self: *Self) void {
			var bus: ?*dbus.Bus = null;
			if (dbus.sd_bus_open_system(&bus) < 0) return;
			defer _ = dbus.sd_bus_flush_close_unref(bus.?);
			if (self.lock != null and dbus.sd_bus_add_match(bus.?, null, lock_match, onLock, self) < 0) return;
			if (dbus.sd_bus_add_match(bus.?, null, match, onSignal, self) < 0) return;
			self.fd = inhibit.take("sleep", self.why, "delay");
			while (true) {
				const result = dbus.sd_bus_process(bus.?, null);
				if (result < 0) return;
				if (result > 0) continue;
				if (dbus.sd_bus_wait(bus.?, std.math.maxInt(u64)) < 0) return;
			}
		}
	};
}
