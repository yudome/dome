const std = @import("std");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Disk = struct { path: []const u8, used: u64, total: u64 };
pub const Reading = struct { disks: []const Disk = &.{}, celsius: f64 = 0, card_celsius: f64 = 0, memory: f64 = 0, failed: []const []const u8 = &.{} };
pub const Limits = struct { disk: f64 = 95, heat: f64 = 90, memory: f64 = 95 };

const calm = 5;
const longest_ms = 10 * 60_000;
const most = 32;

const Alert = struct { key: []u8, text: []u8, at: i64, until: i64 = 0, marked: bool = true };

pub const Alerts = struct {
	allocator: Allocator,
	all: std.ArrayList(Alert) = .empty,

	pub fn judge(self: *Alerts, now: i64, reading: Reading, limits: Limits) !void {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		for (self.all.items) |*one| one.marked = one.until > now;
		for (reading.disks) |disk| {
			const share = 100 * @as(f64, @floatFromInt(disk.used)) / @as(f64, @floatFromInt(@max(1, disk.total)));
			try self.level(now, try std.fmt.allocPrint(a, "disk {s}", .{disk.path}), share, limits.disk, try std.fmt.allocPrint(a, "The disk {s} is {d:.0}% full.", .{ disk.path, share }));
		}
		try self.level(now, "heat", reading.celsius, limits.heat, try std.fmt.allocPrint(a, "The processor is {d:.0} °C hot.", .{reading.celsius}));
		try self.level(now, "card", reading.card_celsius, limits.heat, try std.fmt.allocPrint(a, "The graphics card is {d:.0} °C hot.", .{reading.card_celsius}));
		try self.level(now, "memory", reading.memory, limits.memory, try std.fmt.allocPrint(a, "{d:.0}% of the memory is in use.", .{reading.memory}));
		for (reading.failed) |unit| try self.raise(now, try std.fmt.allocPrint(a, "unit {s}", .{unit}), try std.fmt.allocPrint(a, "The service {s} failed.", .{unit}), 0);
		var i = self.all.items.len;
		while (i > 0) {
			i -= 1;
			if (!self.all.items[i].marked) self.drop(self.all.orderedRemove(i));
		}
	}

	fn level(self: *Alerts, now: i64, key: []const u8, value: f64, limit: f64, text: []const u8) !void {
		if (value >= limit or (value >= limit - calm and self.find(key) != null)) try self.raise(now, key, text, 0);
	}

	fn find(self: *Alerts, key: []const u8) ?*Alert {
		for (self.all.items) |*one| if (std.mem.eql(u8, one.key, key)) return one;
		return null;
	}

	fn raise(self: *Alerts, now: i64, key: []const u8, text: []const u8, until: i64) !void {
		if (self.find(key)) |known| {
			known.marked = true;
			return;
		}
		if (self.all.items.len >= most) return;
		const own_key = try self.allocator.dupe(u8, key);
		errdefer self.allocator.free(own_key);
		const own_text = try self.allocator.dupe(u8, text);
		errdefer self.allocator.free(own_text);
		try self.all.append(self.allocator, .{ .key = own_key, .text = own_text, .at = now, .until = until });
	}

	pub fn tell(self: *Alerts, now: i64, key: []const u8, text: []const u8) !void {
		try self.raise(now, key, text, now + longest_ms);
	}

	fn drop(self: *Alerts, one: Alert) void {
		self.allocator.free(one.key);
		self.allocator.free(one.text);
	}

	pub fn deinit(self: *Alerts) void {
		for (self.all.items) |one| self.drop(one);
		self.all.deinit(self.allocator);
	}

	pub fn write(self: *Alerts, writer: *Io.Writer) !void {
		try writer.writeByte('[');
		for (self.all.items, 0..) |one, i| {
			if (i > 0) try writer.writeByte(',');
			try writer.print("{{\"id\":{f},\"at\":{d},\"text\":{f}}}", .{ std.json.fmt(one.key, .{}), one.at, std.json.fmt(one.text, .{}) });
		}
		try writer.writeByte(']');
	}
};

test "a problem is told once, stays while it lasts and may come back" {
	var alerts: Alerts = .{ .allocator = std.testing.allocator };
	defer alerts.deinit();
	const full: Reading = .{ .disks = &.{.{ .path = "/", .used = 96, .total = 100 }}, .celsius = 95, .failed = &.{"a.service"} };
	try alerts.judge(10, full, .{});
	try alerts.judge(20, full, .{});
	try std.testing.expectEqual(@as(usize, 3), alerts.all.items.len);
	try std.testing.expectEqual(@as(i64, 10), alerts.all.items[0].at);
	try alerts.judge(30, .{ .disks = &.{.{ .path = "/", .used = 92, .total = 100 }}, .celsius = 60 }, .{});
	try std.testing.expectEqual(@as(usize, 1), alerts.all.items.len);
	try alerts.judge(40, .{}, .{});
	try std.testing.expectEqual(@as(usize, 0), alerts.all.items.len);
	try alerts.judge(50, full, .{});
	try std.testing.expectEqual(@as(i64, 50), alerts.all.items[0].at);
}

test "news without an end goes away after a while" {
	var alerts: Alerts = .{ .allocator = std.testing.allocator };
	defer alerts.deinit();
	try alerts.tell(0, "paired ab", "laptop was paired.");
	try alerts.judge(1000, .{}, .{});
	var out: Io.Writer.Allocating = .init(std.testing.allocator);
	defer out.deinit();
	try alerts.write(&out.writer);
	try std.testing.expectEqualStrings("[{\"id\":\"paired ab\",\"at\":0,\"text\":\"laptop was paired.\"}]", out.written());
	try alerts.judge(longest_ms + 1, .{}, .{});
	try std.testing.expectEqual(@as(usize, 0), alerts.all.items.len);
}
