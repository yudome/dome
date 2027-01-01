const std = @import("std");
const dbus = @import("../sys/dbus.zig");

const Raw = dbus.Bus;
const Msg = dbus.Message;

const timeout_us: u64 = 1_000_000;

/// A user bus connection that stays open between calls. Callers serialize access.
pub const Bus = struct {
	raw: ?*Raw = null,
	address: ?[*:0]const u8 = null,

	fn connection(self: *Bus) !*Raw {
		if (self.raw) |raw| {
			if (dbus.sd_bus_is_open(raw) > 0) return raw;
			self.close();
		}

		var raw: ?*Raw = null;
		if (self.address) |address| {
			if (dbus.sd_bus_new(&raw) < 0) return error.NoBus;
			self.raw = raw;
			if (dbus.sd_bus_set_address(raw.?, address) < 0 or dbus.sd_bus_set_bus_client(raw.?, 1) < 0 or dbus.sd_bus_start(raw.?) < 0) {
				self.close();
				return error.NoBus;
			}
		} else if (dbus.sd_bus_open_user(&raw) < 0) return error.NoBus;

		self.raw = raw;
		return raw.?;
	}

	pub fn close(self: *Bus) void {
		if (self.raw) |raw| _ = dbus.sd_bus_flush_close_unref(raw);
		self.raw = null;
	}

	/// The reply belongs to the caller and holds every text read from it.
	pub fn call(self: *Bus, dest: [*:0]const u8, path: [*:0]const u8, interface: [*:0]const u8, member: [*:0]const u8, arg: ?[*:0]const u8) !Reply {
		const raw = try self.connection();
		while (dbus.sd_bus_process(raw, null) > 0) {}

		var message: ?*Msg = null;
		if (dbus.sd_bus_message_new_method_call(raw, &message, dest, path, interface, member) < 0) return error.BadCall;
		defer _ = dbus.sd_bus_message_unref(message.?);

		_ = dbus.sd_bus_message_set_auto_start(message.?, 0);
		if (arg) |text| if (dbus.sd_bus_message_append_basic(message.?, 's', text) < 0) return error.BadCall;

		var reply: ?*Msg = null;
		if (dbus.sd_bus_call(raw, message.?, timeout_us, null, &reply) < 0) return error.CallFailed;
		return .{ .msg = reply.? };
	}
};

/// A cursor over a reply. Every read moves it past the value, whatever its type was.
pub const Reply = struct {
	msg: *Msg,

	pub fn deinit(self: Reply) void {
		_ = dbus.sd_bus_message_unref(self.msg);
	}

	pub fn enter(self: Reply, kind: u8, contents: [*:0]const u8) bool {
		return dbus.sd_bus_message_enter_container(self.msg, kind, contents) > 0;
	}

	pub fn exit(self: Reply) void {
		_ = dbus.sd_bus_message_exit_container(self.msg);
	}

	pub fn text(self: Reply) ?[]const u8 {
		var out: ?[*:0]const u8 = null;
		if (dbus.sd_bus_message_read_basic(self.msg, 's', @ptrCast(&out)) <= 0) return null;
		return std.mem.span(out orelse return null);
	}

	fn variantName(self: Reply) ?[*:0]const u8 {
		var kind: u8 = 0;
		var held: ?[*:0]const u8 = null;
		if (dbus.sd_bus_message_peek_type(self.msg, &kind, &held) <= 0 or kind != 'v') return null;
		return held.?;
	}

	/// Enters the next variant when it holds `contents`, and skips it when it does not.
	pub fn variant(self: Reply, contents: [*:0]const u8) bool {
		const held = self.variantName() orelse return false;
		if (std.mem.eql(u8, std.mem.span(held), std.mem.span(contents))) return self.enter('v', contents);
		self.skip();
		return false;
	}

	pub fn skip(self: Reply) void {
		_ = dbus.sd_bus_message_skip(self.msg, "v");
	}

	pub fn variantText(self: Reply) []const u8 {
		if (!self.variant("s")) return "";
		defer self.exit();
		return self.text() orelse "";
	}

	pub fn variantInteger(self: Reply) i64 {
		const contents = self.variantName() orelse return 0;

		return switch (contents[0]) {
			'x' => self.integer(i64, contents),
			't' => self.integer(u64, contents),
			'i' => self.integer(i32, contents),
			'u' => self.integer(u32, contents),
			'd' => blk: {
				if (!self.enter('v', contents)) break :blk 0;
				defer self.exit();
				var out: f64 = 0;
				_ = dbus.sd_bus_message_read_basic(self.msg, 'd', &out);
				break :blk std.math.lossyCast(i64, out);
			},
			else => blk: {
				self.skip();
				break :blk 0;
			},
		};
	}

	fn integer(self: Reply, comptime T: type, contents: [*:0]const u8) i64 {
		if (!self.enter('v', contents)) return 0;
		defer self.exit();
		var out: T = 0;
		_ = dbus.sd_bus_message_read_basic(self.msg, contents[0], &out);
		return std.math.lossyCast(i64, out);
	}
};
