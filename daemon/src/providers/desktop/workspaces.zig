const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const json = @import("../../lib/text/json.zig");
const exec = @import("../../lib/sys/exec.zig");
const proc = @import("../../lib/sys/proc.zig");
const paths = @import("../../lib/sys/paths.zig");
const sock = @import("../../lib/sys/sock.zig");
const sleep = @import("../../lib/sys/sleep.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const persistent = [_]i64{ 1, 2, 3, 4 };
const max_slot = 64;

const Out = struct {
	ids: []const i64,
	focusedSlot: i64,
	focusedVersion: i64,
	versions: []const i64,
	fullscreen: []const []const u8,
};

pub const Workspaces = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	alone: bool = false,
	mutex: std.Io.Mutex = .init,
	ids: std.ArrayListUnmanaged(i64) = .empty,
	focused_slot: i64 = -1,
	focused_version: i64 = 1,
	versions: [max_slot + 1]i64 = @splat(1),
	fullscreen_store: std.heap.ArenaAllocator,
	fullscreen: []const []const u8 = &.{},

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Workspaces {
		const self = try allocator.create(Workspaces);
		self.* = .{ .allocator = allocator, .io = io, .hub = hub, .fullscreen_store = .init(allocator) };

		return self;
	}

	pub const commands = [_]catalog.Command(Workspaces){
		.{ .spec = .{ .name = "focus", .summary = "Focus a workspace slot", .args = &.{catalog.i("focus")}, .safety = .safe }, .run = cmdFocus },
		.{ .spec = .{ .name = "show", .summary = "Show a workspace by name", .args = &.{catalog.s("show")}, .safety = .safe }, .run = cmdShow },
	};

	pub fn provider(self: *Workspaces) hubmod.Provider {
		return hubmod.Provider.of(Workspaces, "workspaces", self);
	}

	fn cmdFocus(self: *Workspaces, value: json.Value) void {
		const focus_id = json.integer(json.field(value, "focus"));
		if (focus_id > 0) self.focus(focus_id);
	}

	fn cmdShow(self: *Workspaces, value: json.Value) void {
		const show_id = json.textAt(value, "show");
		if (show_id.len > 0) self.show(show_id);
	}

	pub fn render(self: *Workspaces, writer: *Writer) !void {

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		var highest: usize = 0;
		for (self.ids.items) |id| highest = @max(highest, @as(usize, @intCast(@min(id, max_slot))));

		try writer.print("{f}", .{std.json.fmt(Out{
			.ids = self.ids.items,
			.focusedSlot = self.focused_slot,
			.focusedVersion = self.focused_version,
			.versions = self.versions[0 .. highest + 1],
			.fullscreen = self.fullscreen,
		}, .{})});
	}

	pub fn start(self: *Workspaces, hook: Hook) !void {
		if (proc.env(self.io, self.allocator, "DOME_SIM") != null) {
			self.alone = true;
			return self.keep(1);
		}

		self.seed();

		const listener = try std.Thread.spawn(.{}, loop, .{ self, hook });
		listener.detach();
	}

	/// Without a compositor the slots live here, so the simulator can switch between them.
	fn keep(self: *Workspaces, id: i64) !void {
		if (id > max_slot) return;

		self.mutex.lockUncancelable(self.io);
		errdefer self.mutex.unlock(self.io);
		self.ids.clearRetainingCapacity();
		try self.ids.appendSlice(self.allocator, &persistent);
		if (id > persistent.len) try self.ids.append(self.allocator, id);
		self.focused_slot = id;
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	pub const Hook = struct {
		ctx: *anyopaque,
		run: *const fn (*anyopaque, Changes) void,
	};

	fn apply(self: *Workspaces, hook: Hook, pending: Changes) void {
		if (pending.workspaces) self.refresh();
		hook.run(hook.ctx, pending);
	}

	fn loop(self: *Workspaces, hook: Hook) void {
		while (true) {
			self.watch(hook);
			sleep.ms(1000);
		}
	}

	fn watch(self: *Workspaces, hook: Hook) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const path = hypr.monitorPath(self.io, arena.allocator()) orelse return;
		var buffer: [8192]u8 = undefined;
		var connection = sock.Connection.connect(path, &buffer) catch return self.apply(hook, all_changes);
		defer connection.close();

		self.apply(hook, all_changes);
		var poll_at = Io.Clock.awake.now(self.io).toMilliseconds() + 30_000;
		var pending: Changes = .{};
		var due: i64 = std.math.maxInt(i64);
		while (true) {
			const now = Io.Clock.awake.now(self.io).toMilliseconds();
			if (now >= poll_at or now >= due) {
				if (now >= poll_at) {
					pending = all_changes;
					poll_at = now + 30_000;
				}
				self.apply(hook, pending);
				pending = .{};
				due = std.math.maxInt(i64);
				continue;
			}
			if (!connection.waiting()) {
				const timeout = @min(poll_at, due) - now;
				var fds = [_]std.posix.pollfd{.{ .fd = connection.fd, .events = std.posix.POLL.IN, .revents = 0 }};
				const ready = std.posix.poll(&fds, @intCast(@min(timeout, 30_000))) catch return;
				if (ready == 0) continue;
			}
			const line = connection.readLine() catch return orelse return;
			const event = changes(line);
			if (std.meta.eql(event, Changes{})) continue;
			pending.merge(event);
			due = @min(due, Io.Clock.awake.now(self.io).toMilliseconds() + 40);
		}
	}

	pub fn focus(self: *Workspaces, id: i64) void {
		if (id < 1) return;

		self.mutex.lockUncancelable(self.io);
		const shown = self.focused_slot;
		self.mutex.unlock(self.io);

		if (id == shown) return;
		if (self.alone) return self.keep(id) catch {};

		const thread = std.Thread.spawn(.{}, focusThread, .{ self, id }) catch return;
		thread.detach();
	}

	fn focusThread(self: *Workspaces, id: i64) void {
		var buffer: [96]u8 = undefined;

		if (hypr.usingLua(self.io, self.allocator)) {
			const script = std.fmt.bufPrint(&buffer, "hl.dispatch(hl.dsp.focus({{ workspace = {d} }}))", .{id}) catch return;
			const result = hypr.ctl(self.io, self.allocator, &.{ "eval", script }) catch return;
			result.deinit(self.allocator);
			return;
		}

		const command = std.fmt.bufPrint(&buffer, "dispatch workspace {d}", .{id}) catch return;
		const answer = hypr.request(self.io, self.allocator, command) catch return;
		self.allocator.free(answer);
	}

	/// Focuses a workspace by its name, which may carry a slot version; any name hidden from the bar works too.
	pub fn show(self: *Workspaces, name: []const u8) void {
		if (!safeName(name)) return;
		if (self.alone) return self.focus(std.fmt.parseInt(i64, name, 10) catch return);

		const owned = self.allocator.dupe(u8, name) catch return;
		const thread = std.Thread.spawn(.{}, showThread, .{ self, owned }) catch {
			self.allocator.free(owned);
			return;
		};
		thread.detach();
	}

	fn showThread(self: *Workspaces, name: []u8) void {
		defer self.allocator.free(name);
		var buffer: [128]u8 = undefined;

		if (hypr.usingLua(self.io, self.allocator)) {
			const script = std.fmt.bufPrint(&buffer, "hl.dispatch(hl.dsp.focus({{ workspace = \"{s}\" }}))", .{name}) catch return;
			const result = hypr.ctl(self.io, self.allocator, &.{ "eval", script }) catch return;
			result.deinit(self.allocator);
			return;
		}

		const numeric = if (std.fmt.parseInt(i64, name, 10)) |_| true else |_| false;
		const command = std.fmt.bufPrint(&buffer, "dispatch workspace {s}{s}", .{ if (numeric) "" else "name:", name }) catch return;
		const answer = hypr.request(self.io, self.allocator, command) catch return;
		self.allocator.free(answer);
	}

	fn seed(self: *Workspaces) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();
		const path = paths.stateFile(self.io, allocator, "hypr/versions.json");
		const body = proc.readFile(self.io, allocator, path) catch return;

		seedVersions(&self.versions, allocator, body);
	}

	fn coveredMonitors(self: *Workspaces, arena: Allocator, all: []const json.Value) []const []const u8 {
		for (all) |entry| {
			if (json.flag(entry, "hasfullscreen")) break;
		} else return &.{};

		const body = hypr.request(self.io, arena, "j/monitors") catch return &.{};
		const monitors = json.parse(arena, body) catch return &.{};
		return covered(arena, all, json.list(monitors.value)) catch &.{};
	}

	pub fn refresh(self: *Workspaces) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();

		const all = hypr.request(self.io, allocator, "j/workspaces") catch return;
		const active = hypr.request(self.io, allocator, "j/activeworkspace") catch return;

		const all_json = json.parse(allocator, all) catch return;
		const active_json = json.parse(allocator, active) catch return;

		const hidden = self.coveredMonitors(allocator, json.list(all_json.value));

		var ids: std.ArrayListUnmanaged(i64) = .empty;
		for (persistent) |id| ids.append(allocator, id) catch return;

		self.mutex.lockUncancelable(self.io);

		for (json.list(all_json.value)) |entry| {
			const id = json.integer(json.field(entry, "id"));
			if (id > 0) ids.append(allocator, id) catch {};

			if (slotOf(json.textAt(entry, "name"))) |place| {
				if (place.slot > 0 and place.slot <= max_slot and self.versions[@intCast(place.slot)] == 1) {
					self.versions[@intCast(place.slot)] = place.version;
				}
			}
		}

		const name = json.textAt(active_json.value, "name");
		const active_id = json.integer(json.field(active_json.value, "id"));
		const place = slotOf(name);
		const slot = if (place) |found| found.slot else active_id;
		const version = if (place) |found| found.version else 1;

		if (name.len > 0 and slot > 0 and slot <= max_slot) self.versions[@intCast(slot)] = version;

		for (self.versions, 0..) |held, index| {
			if (index == 0 or held <= 1) continue;

			ids.append(allocator, @intCast(index)) catch {};
		}

		sortmod.stable(i64, ids.items, {}, std.sort.asc(i64));

		var unique: usize = 0;
		for (ids.items) |id| {
			if (unique > 0 and ids.items[unique - 1] == id) continue;
			ids.items[unique] = id;
			unique += 1;
		}

		const recovered = !sameNames(self.fullscreen, hidden);
		if (recovered) {
			_ = self.fullscreen_store.reset(.retain_capacity);
			self.fullscreen = keepNames(self.fullscreen_store.allocator(), hidden) catch &.{};
		}

		const changed = recovered or !std.mem.eql(i64, self.ids.items, ids.items[0..unique]) or self.focused_slot != slot or self.focused_version != version;

		self.ids.clearRetainingCapacity();
		self.ids.appendSlice(self.allocator, ids.items[0..unique]) catch {};
		self.focused_slot = slot;
		self.focused_version = version;

		self.mutex.unlock(self.io);

		if (changed) self.hub.publish();
	}
};

fn seedVersions(versions: *[max_slot + 1]i64, allocator: Allocator, body: []const u8) void {
	const parsed = json.parse(allocator, body) catch return;
	const map = switch (parsed.value) {
		.object => |object| object,
		else => return,
	};

	var it = map.iterator();
	while (it.next()) |entry| {
		const slot = std.fmt.parseInt(i64, entry.key_ptr.*, 10) catch continue;
		const version = json.integer(entry.value_ptr.*);
		if (slot < 1 or slot > max_slot or version < 2) continue;

		versions[@intCast(slot)] = version;
	}
}

pub const Changes = struct {
	monitors: bool = false,
	style: bool = false,
	windows: bool = false,
	workspaces: bool = false,

	fn merge(self: *Changes, other: Changes) void {
		self.monitors = self.monitors or other.monitors;
		self.style = self.style or other.style;
		self.windows = self.windows or other.windows;
		self.workspaces = self.workspaces or other.workspaces;
	}
};

const all_changes: Changes = .{ .monitors = true, .style = true, .windows = true, .workspaces = true };

const Event = enum {
	workspace, focusedmon, monitoradded, monitorremoved, monitorlayoutchanged,
	createworkspace, destroyworkspace, moveworkspace, renameworkspace, activespecial,
	activewindow, openwindow, closewindow, movewindow, windowtitle, changefloatingmode,
	urgent, minimize, pin, fullscreen, togglegroup, moveintogroup, moveoutofgroup, configreloaded,
};

fn changes(line: []const u8) Changes {
	const end = std.mem.find(u8, line, ">>") orelse line.len;
	const name = line[0..end];
	const key = if (std.mem.endsWith(u8, name, "v2")) name[0 .. name.len - 2] else name;
	const event = std.meta.stringToEnum(Event, key) orelse return .{};

	return switch (event) {
		.configreloaded => all_changes,
		.monitoradded, .monitorremoved, .monitorlayoutchanged, .workspace, .focusedmon, .createworkspace, .destroyworkspace,
		.moveworkspace, .renameworkspace, .activespecial, .movewindow => .{ .monitors = true, .windows = true, .workspaces = true },
		.closewindow, .fullscreen => .{ .windows = true, .workspaces = true },
		else => .{ .windows = true },
	};
}

/// The monitors whose shown workspace has a fullscreen window.
fn covered(arena: Allocator, all: []const json.Value, monitors: []const json.Value) ![]const []const u8 {
	var names: std.ArrayList([]const u8) = .empty;
	for (monitors) |monitor| {
		const shown = json.integer(json.field(json.field(monitor, "activeWorkspace") orelse continue, "id"));
		for (all) |entry| {
			if (json.flag(entry, "hasfullscreen") and json.integer(json.field(entry, "id")) == shown) try names.append(arena, json.textAt(monitor, "name"));
		}
	}
	return names.items;
}

fn sameNames(a: []const []const u8, b: []const []const u8) bool {
	if (a.len != b.len) return false;
	for (a, b) |x, y| if (!std.mem.eql(u8, x, y)) return false;
	return true;
}

fn keepNames(allocator: Allocator, names: []const []const u8) ![]const []const u8 {
	const out = try allocator.alloc([]const u8, names.len);
	for (out, names) |*to, name| to.* = try allocator.dupe(u8, name);
	return out;
}

test "without a compositor the slots are kept here" {
	const allocator = std.testing.allocator;
	var hub: Hub = .{ .allocator = allocator, .io = std.testing.io };
	defer hub.deinit();
	const self = try Workspaces.create(allocator, std.testing.io, &hub);
	defer {
		self.ids.deinit(allocator);
		self.fullscreen_store.deinit();
		allocator.destroy(self);
	}
	self.alone = true;

	try self.keep(1);
	self.focus(3);
	try std.testing.expectEqual(@as(i64, 3), self.focused_slot);
	try std.testing.expectEqualSlices(i64, &persistent, self.ids.items);
	self.show("7");
	try std.testing.expectEqualSlices(i64, &.{ 1, 2, 3, 4, 7 }, self.ids.items);
	self.focus(max_slot + 1);
	try std.testing.expectEqual(@as(i64, 7), self.focused_slot);
}

test "a monitor is covered while its shown workspace has a fullscreen window" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const all = try json.parse(a, "[{\"id\":1,\"hasfullscreen\":true},{\"id\":2,\"hasfullscreen\":false},{\"id\":3,\"hasfullscreen\":true}]");
	const monitors = try json.parse(a, "[{\"name\":\"DP-1\",\"activeWorkspace\":{\"id\":1}},{\"name\":\"DP-2\",\"activeWorkspace\":{\"id\":2}}]");
	const names = try covered(a, json.list(all.value), json.list(monitors.value));

	try std.testing.expectEqual(@as(usize, 1), names.len);
	try std.testing.expectEqualStrings("DP-1", names[0]);
	try std.testing.expect(sameNames(names, &.{"DP-1"}));
	try std.testing.expect(!sameNames(names, &.{}));
	try std.testing.expect(changes("fullscreen>>1").workspaces and changes("workspacev2>>1,1").workspaces and !changes("openwindow>>1").workspaces);
}

const Place = struct { slot: i64, version: i64 };

fn slotOf(name: []const u8) ?Place {
	if (name.len < 4 or name[0] != 'v') return null;

	const dot = std.mem.indexOfScalar(u8, name, '.') orelse return null;
	const slot = std.fmt.parseInt(i64, name[1..dot], 10) catch return null;
	const version = std.fmt.parseInt(i64, name[dot + 1 ..], 10) catch return null;

	return .{ .slot = slot, .version = version };
}

test "versioned workspace names carry a slot and a version" {
	try std.testing.expectEqual(@as(i64, 3), slotOf("v3.2").?.slot);
	try std.testing.expectEqual(@as(i64, 2), slotOf("v3.2").?.version);
	try std.testing.expect(slotOf("3") == null);
	try std.testing.expect(slotOf("vx.1") == null);
}

test "saved versions keep their slots" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	var versions: [max_slot + 1]i64 = @splat(1);
	seedVersions(&versions, arena.allocator(), "{\"3\":2,\"9\":4,\"x\":5,\"70\":2}");

	try std.testing.expectEqual(@as(i64, 2), versions[3]);
	try std.testing.expectEqual(@as(i64, 4), versions[9]);
	try std.testing.expectEqual(@as(i64, 1), versions[1]);
}

/// A workspace name goes into a Lua string, so only plain names pass.
fn safeName(name: []const u8) bool {
	if (name.len == 0 or name.len > 64) return false;
	for (name) |c| if (!std.ascii.isAlphanumeric(c) and c != '-' and c != '_' and c != '.') return false;
	return true;
}

test "only plain workspace names reach hyprctl" {
	try std.testing.expect(safeName("99"));
	try std.testing.expect(safeName("3v2"));
	try std.testing.expect(!safeName(""));
	try std.testing.expect(!safeName("x\"}) os.exit() --"));
	try std.testing.expect(!safeName("a b"));
}

test "window bursts preserve monitor and style updates" {
	var pending = changes("windowtitlev2>>0x1,title");
	try std.testing.expect(pending.windows and !pending.monitors and !pending.style);
	pending.merge(changes("monitoraddedv2>>0,DP-1,desc"));
	try std.testing.expect(pending.monitors and pending.workspaces and !pending.style);
	pending.merge(changes("configreloaded>>"));
	try std.testing.expectEqual(all_changes, pending);
	try std.testing.expectEqual(Changes{}, changes("activelayout>>us,us"));
}
