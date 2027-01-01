const std = @import("std");
const dbus = @import("dbus.zig");

const destination: [*:0]const u8 = "org.freedesktop.login1";
const path: [*:0]const u8 = "/org/freedesktop/login1";
const interface: [*:0]const u8 = "org.freedesktop.login1.Manager";
const member: [*:0]const u8 = "Inhibit";
const signature: [*:0]const u8 = "ssss";
const who: [*:0]const u8 = "yudae";
const read_signature: [*:0]const u8 = "h";

extern fn fcntl(fd: c_int, cmd: c_int, ...) c_int;
extern fn close(fd: c_int) c_int;

pub fn hold(why: [*:0]const u8) c_int {
	return take("idle:sleep", why, "block");
}

pub fn take(what: [*:0]const u8, why: [*:0]const u8, mode: [*:0]const u8) c_int {
	var bus: ?*dbus.Bus = null;
	var reply: ?*dbus.Message = null;
	var err: dbus.Error = .{};

	defer dbus.sd_bus_error_free(&err);

	if (dbus.sd_bus_open_system(&bus) < 0) return -1;
	defer _ = dbus.sd_bus_flush_close_unref(bus.?);

	if (dbus.sd_bus_call_method(bus.?, destination, path, interface, member, &err, &reply, signature, what, who, why, mode) < 0) return -1;
	if (reply == null) return -1;
	defer _ = dbus.sd_bus_message_unref(reply.?);

	var fd: c_int = -1;
	if (dbus.sd_bus_message_read(reply.?, read_signature, &fd) < 0) return -1;

	return fcntl(fd, std.posix.F.DUPFD_CLOEXEC, @as(c_int, 3));
}

pub fn release(fd: c_int) void {
	if (fd >= 0) _ = close(fd);
}
