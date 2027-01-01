pub const Bus = opaque {};
pub const Message = opaque {};
pub const Slot = opaque {};

pub const Error = extern struct {
	name: ?[*:0]const u8 = null,
	message: ?[*:0]const u8 = null,
	need_free: c_int = 0,
};

pub const Callback = *const fn (?*Message, ?*anyopaque, ?*Error) callconv(.c) c_int;

pub extern fn sd_bus_new(out: *?*Bus) c_int;
pub extern fn sd_bus_open_user(out: *?*Bus) c_int;
pub extern fn sd_bus_open_system(bus: *?*Bus) c_int;
pub extern fn sd_bus_set_address(bus: *Bus, address: [*:0]const u8) c_int;
pub extern fn sd_bus_set_bus_client(bus: *Bus, on: c_int) c_int;
pub extern fn sd_bus_start(bus: *Bus) c_int;
pub extern fn sd_bus_is_open(bus: *Bus) c_int;
pub extern fn sd_bus_process(bus: *Bus, out: ?*?*Message) c_int;
pub extern fn sd_bus_wait(bus: *Bus, timeout_usec: u64) c_int;
pub extern fn sd_bus_flush_close_unref(bus: *Bus) ?*Bus;
pub extern fn sd_bus_call(bus: *Bus, message: *Message, usec: u64, failure: ?*anyopaque, reply: *?*Message) c_int;
pub extern fn sd_bus_call_method(bus: *Bus, dest: [*:0]const u8, path: [*:0]const u8, iface: [*:0]const u8, member: [*:0]const u8, err: *Error, reply: *?*Message, signature: [*:0]const u8, ...) c_int;
pub extern fn sd_bus_error_free(err: *Error) void;
pub extern fn sd_bus_add_match(bus: *Bus, slot: ?*?*Slot, match: [*:0]const u8, callback: Callback, userdata: ?*anyopaque) c_int;
pub extern fn sd_bus_message_unref(message: *Message) ?*Message;
pub extern fn sd_bus_message_new_method_call(bus: *Bus, out: *?*Message, dest: [*:0]const u8, path: [*:0]const u8, interface: [*:0]const u8, member: [*:0]const u8) c_int;
pub extern fn sd_bus_message_set_auto_start(message: *Message, on: c_int) c_int;
pub extern fn sd_bus_message_append_basic(message: *Message, kind: u8, value: *const anyopaque) c_int;
pub extern fn sd_bus_message_read_basic(message: *Message, kind: u8, value: *anyopaque) c_int;
pub extern fn sd_bus_message_read(message: *Message, signature: [*:0]const u8, ...) c_int;
pub extern fn sd_bus_message_peek_type(message: *Message, kind: ?*u8, contents: ?*?[*:0]const u8) c_int;
pub extern fn sd_bus_message_enter_container(message: *Message, kind: u8, contents: [*:0]const u8) c_int;
pub extern fn sd_bus_message_exit_container(message: *Message) c_int;
pub extern fn sd_bus_message_skip(message: *Message, types: [*:0]const u8) c_int;
