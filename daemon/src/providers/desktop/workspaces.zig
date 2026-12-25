const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const json = @import("../../lib/text/json.zig");
const exec = @import("../../lib/sys/exec.zig");
const proc = @import("../../lib/sys/proc.zig");
const paths = @import("../../lib/sys/paths.zig");
const looper = @import("../../services/loop.zig");
const sock = @import("../../lib/sys/sock.zig");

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
};

pub const Workspaces = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	listened: bool = false,
	mutex: std.Io.Mutex = .init,
	ids: std.ArrayListUnmanaged(i64) = .empty,
	focused_slot: i64 = -1,
	focused_version: i64 = 1,
	versions: [max_slot + 1]i64 = @splat(1),

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Workspaces {
		const self = try allocator.create(Workspaces);
		self.* = .{ .allocator = allocator, .io = io, .hub = hub };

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
		}, .{})});
	}

	pub fn start(self: *Workspaces) !void {
		self.seed();
		self.refresh();

		const listener = try std.Thread.spawn(.{}, loop, .{self});
		listener.detach();

		const poller = try std.Thread.spawn(.{}, poll, .{self});
		poller.detach();
	}

	fn poll(self: *Workspaces) void {
		var runner = looper.Loop{ .interval_ms = 30_000, .first_ms = 1000 };
		runner.run(Workspaces, self, pulse);
	}

	fn pulse(self: *Workspaces) looper.Next {
		self.refresh();
		return .ok;
	}

	fn loop(self: *Workspaces) void {
		var runner = looper.Loop{ .interval_ms = 1000 };
		runner.run(Workspaces, self, relisten);
	}

	fn relisten(self: *Workspaces) looper.Next {
		if (self.listened) self.refresh();
		self.listened = true;
		self.listen();
		return .ok;
	}

	fn listen(self: *Workspaces) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const path = hypr.monitorPath(self.io, arena.allocator()) orelse return;

		var buffer: [8192]u8 = undefined;
		var connection = sock.Connection.connect(path, &buffer) catch return;
		defer connection.close();

		while (connection.readLine() catch return) |line| {
			if (std.mem.indexOf(u8, line, "workspace") == null and !std.mem.startsWith(u8, line, "focusedmon")) continue;

			self.refresh();
		}
	}

	pub fn focus(self: *Workspaces, id: i64) void {
		if (id < 1) return;

		self.mutex.lockUncancelable(self.io);
		const shown = self.focused_slot;
		self.mutex.unlock(self.io);

		if (id == shown) return;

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

	pub fn refresh(self: *Workspaces) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();

		const all = hypr.request(self.io, allocator, "j/workspaces") catch return;
		const active = hypr.request(self.io, allocator, "j/activeworkspace") catch return;

		const all_json = json.parse(allocator, all) catch return;
		const active_json = json.parse(allocator, active) catch return;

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

		std.mem.sort(i64, ids.items, {}, std.sort.asc(i64));

		var unique: usize = 0;
		for (ids.items) |id| {
			if (unique > 0 and ids.items[unique - 1] == id) continue;
			ids.items[unique] = id;
			unique += 1;
		}

		const changed = !std.mem.eql(i64, self.ids.items, ids.items[0..unique]) or self.focused_slot != slot or self.focused_version != version;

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
