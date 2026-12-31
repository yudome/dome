const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const exec = @import("../../lib/sys/exec.zig");
const json = @import("../../lib/text/json.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const Value = std.json.Value;

const Feature = struct {
	key: []const u8,
	title: []const u8,
	description: []const u8,
	values: []const []const u8,
	value: Value,
	wanted: Value,
	pending: bool,
	restart: []const u8,
	blocked: ?[]const u8,
};

pub const Row = struct { key: []const u8, title: []const u8, detail: []const u8, on: bool };

pub const Notify = struct { ctx: *anyopaque, post: *const fn (*anyopaque, []const u8, []const u8, []const u8, i32) void };

const notice_ms = 8_000;

pub const Features = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	notify: ?Notify = null,
	mutex: Io.Mutex = .init,
	arena: std.heap.ArenaAllocator,
	list: []const Feature = &.{},
	busy: bool = false,

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Features {
		const self = try allocator.create(Features);
		self.* = .{ .allocator = allocator, .io = io, .hub = hub, .arena = .init(allocator) };
		return self;
	}

	pub const commands = [_]catalog.Command(Features){
		.{ .spec = .{ .name = "pick", .summary = "Stage the next value of a Dome feature", .args = &.{catalog.s("pick")}, .safety = .confirm }, .run = cmdPick },
		.{ .spec = .{ .name = "apply", .summary = "Build and switch to the staged Dome features, after a password", .args = &.{catalog.b("apply")}, .safety = .confirm }, .run = cmdApply },
	};

	pub fn provider(self: *Features) hubmod.Provider {
		return hubmod.Provider.of(Features, "features", self);
	}

	pub fn start(self: *Features) !void {
		self.refresh();
	}

	fn cmdPick(self: *Features, value: json.Value) void {
		const key = json.textAt(value, "pick");
		if (key.len > 0) self.pick(key);
	}

	fn cmdApply(self: *Features, value: json.Value) void {
		if (json.flag(value, "apply")) self.apply();
	}

	pub fn refresh(self: *Features) void {
		self.work(.refresh, "");
	}

	pub fn apply(self: *Features) void {
		self.work(.apply, "");
	}

	pub fn pick(self: *Features, key: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		const change = for (self.list) |f| {
			if (std.mem.eql(u8, f.key, key)) break nextOf(self.allocator, f) catch null;
		} else null;
		self.mutex.unlock(self.io);
		defer if (change) |text| self.allocator.free(text);
		self.work(.stage, change orelse return);
	}

	pub fn rows(self: *Features, arena: Allocator) ![]const Row {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		if (self.list.len == 0) return &.{};
		var out: std.ArrayList(Row) = .empty;
		const waits = for (self.list) |f| {
			if (f.pending) break true;
		} else false;
		try out.append(arena, .{ .key = "", .title = "Apply changes", .detail = if (self.busy) "Applying" else if (waits) "Ready" else "Nothing to apply", .on = false });
		for (self.list) |f| try out.append(arena, .{
			.key = try arena.dupe(u8, f.key),
			.title = try arena.dupe(u8, f.title),
			.detail = try std.fmt.allocPrint(arena, "{s}{s}", .{ if (f.blocked != null) "Not on this machine" else wordOf(f.wanted), if (f.pending) ", not applied" else "" }),
			.on = isOn(f.wanted),
		});
		return out.items;
	}

	const Work = enum { refresh, stage, apply };

	fn work(self: *Features, kind: Work, change: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		const free = !self.busy;
		if (kind != .refresh and free) self.busy = kind == .apply;
		self.mutex.unlock(self.io);
		if (kind != .refresh and !free) return;
		const text = self.allocator.dupe(u8, change) catch return self.rest(kind);
		const thread = std.Thread.spawn(.{}, run, .{ self, kind, text }) catch {
			self.allocator.free(text);
			return self.rest(kind);
		};
		thread.detach();
		if (kind == .apply) self.hub.publish();
	}

	fn rest(self: *Features, kind: Work) void {
		if (kind != .apply) return;
		self.mutex.lockUncancelable(self.io);
		self.busy = false;
		self.mutex.unlock(self.io);
	}

	fn run(self: *Features, kind: Work, change: []u8) void {
		defer self.allocator.free(change);
		const finish = if (kind == .apply) self.restarts() catch "" else "";
		defer self.allocator.free(finish);
		const argv: []const []const u8 = switch (kind) {
			.refresh => &.{},
			.stage => &.{ "mt", "--stage", "feature", "set", change },
			.apply => &.{ "mt", "-y", "--polkit", "--system", "apply" },
		};
		if (argv.len > 0) if (exec.run(self.io, self.allocator, argv)) |result| {
			defer result.deinit(self.allocator);
			if (result.code != 0) self.tell(if (kind == .apply) "The changes were not applied" else "That can't be changed", reasonOf(result.err)) else if (kind == .apply) self.tell("The changes are applied", finish);
		} else |_| self.tell("mt doesn't start", "");
		self.read();
		self.rest(kind);
		self.hub.publish();
	}

	fn tell(self: *Features, title: []const u8, body: []const u8) void {
		if (self.notify) |notify| notify.post(notify.ctx, "Dome", title, body, notice_ms);
	}

	fn read(self: *Features) void {
		const result = exec.run(self.io, self.allocator, &.{ "mt", "feature", "list", "--json" }) catch return;
		defer result.deinit(self.allocator);
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		const list: []const Feature = if (result.code != 0) &.{} else parse(arena.allocator(), result.out) catch &.{};
		self.mutex.lockUncancelable(self.io);
		std.mem.swap(std.heap.ArenaAllocator, &self.arena, &arena);
		self.list = list;
		self.mutex.unlock(self.io);
		arena.deinit();
	}

	fn restarts(self: *Features) ![]u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		var level: enum { none, session, reboot } = .none;
		for (self.list) |f| if (f.pending) {
			if (std.mem.eql(u8, f.restart, "reboot")) level = .reboot;
			if (std.mem.eql(u8, f.restart, "session") and level == .none) level = .session;
		};
		return self.allocator.dupe(u8, switch (level) {
			.none => "",
			.session => "Log out and in again to finish",
			.reboot => "Restart to finish",
		});
	}

	pub fn render(self: *Features, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		try writer.print("{f}", .{std.json.fmt(.{ .list = self.list, .busy = self.busy }, .{})});
	}
};

fn parse(arena: Allocator, text: []const u8) ![]const Feature {
	return std.json.parseFromSliceLeaky([]const Feature, arena, text, .{ .ignore_unknown_fields = true, .allocate = .alloc_always });
}

fn flagged(value: Value) ?bool {
	return switch (value) {
		.bool => |on| on,
		.string => |text| if (std.mem.eql(u8, text, "true")) true else if (std.mem.eql(u8, text, "false")) false else null,
		else => null,
	};
}

fn isOn(value: Value) bool {
	return flagged(value) orelse switch (value) {
		.string => |text| text.len > 0 and !std.mem.eql(u8, text, "off") and !std.mem.eql(u8, text, "none"),
		else => false,
	};
}

fn wordOf(value: Value) []const u8 {
	return switch (value) {
		.bool => |on| if (on) "On" else "Off",
		.string => |text| if (std.mem.eql(u8, text, "true")) "On" else if (std.mem.eql(u8, text, "false")) "Off" else text,
		else => "",
	};
}

fn nextOf(allocator: Allocator, f: Feature) ![]u8 {
	const next = if (flagged(f.wanted)) |on|
		if (on) "off" else "on"
	else switch (f.wanted) {
		.string => |now| for (f.values, 0..) |v, i| {
			if (std.mem.eql(u8, v, now)) break f.values[(i + 1) % f.values.len];
		} else return error.NoValue,
		else => return error.NoValue,
	};
	return std.fmt.allocPrint(allocator, "{s}={s}", .{ f.key, next });
}

fn reasonOf(err: []const u8) []const u8 {
	const mark = "\u{2717} ";
	const at = std.mem.lastIndexOf(u8, err, mark) orelse return "";
	return std.mem.trim(u8, err[at + mark.len ..], " \n");
}

const recorded =
	\\[{"key":"features.gaming","title":"Gaming","description":"Play games","values":[],"value":false,"wanted":true,"pending":true,"requires":["desktop"],"restart":"none","blocked":null},
	\\{"key":"performance.scheduler","title":"CPU scheduler","description":"","values":["auto","bore"],"value":"auto","wanted":"bore","pending":true,"requires":[],"restart":"reboot","blocked":null},
	\\{"key":"features.vr","title":"VR","description":"","values":[],"value":false,"wanted":false,"pending":false,"requires":[],"restart":"none","blocked":"no headset"}]
;

test "the page shows what is wanted, and a pick is the next value" {
	const allocator = std.testing.allocator;
	var hub: Hub = .{ .allocator = allocator, .io = std.testing.io };
	const self = try Features.create(allocator, std.testing.io, &hub);
	defer {
		self.arena.deinit();
		allocator.destroy(self);
	}
	var arena: std.heap.ArenaAllocator = .init(allocator);
	defer arena.deinit();
	try std.testing.expectEqual(0, (try self.rows(arena.allocator())).len);

	self.list = try parse(self.arena.allocator(), recorded);
	const rows = try self.rows(arena.allocator());
	try std.testing.expectEqual(4, rows.len);
	try std.testing.expectEqualStrings("Ready", rows[0].detail);
	try std.testing.expectEqualStrings("On, not applied", rows[1].detail);
	try std.testing.expectEqualStrings("bore, not applied", rows[2].detail);
	try std.testing.expectEqualStrings("Not on this machine", rows[3].detail);
	try std.testing.expect(rows[1].on and !rows[3].on);

	try std.testing.expectEqualStrings("features.gaming=off", try nextOf(arena.allocator(), self.list[0]));
	try std.testing.expectEqualStrings("performance.scheduler=auto", try nextOf(arena.allocator(), self.list[1]));

	const finish = try self.restarts();
	defer allocator.free(finish);
	try std.testing.expectEqualStrings("Restart to finish", finish);
}

test "the reason is the last thing mt says" {
	try std.testing.expectEqualStrings("features.gaming needs desktop", reasonOf("  \u{25b8} building\n  \u{2717} features.gaming needs desktop\n"));
	try std.testing.expectEqualStrings("", reasonOf("nothing"));
}
