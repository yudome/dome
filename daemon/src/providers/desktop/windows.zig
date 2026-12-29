const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const windowname = @import("../../lib/desktop/windowname.zig");
const proc = @import("../../lib/sys/proc.zig");
const paths = @import("../../lib/sys/paths.zig");
const looper = @import("../../services/loop.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const exec = @import("../../lib/sys/exec.zig");
const launching = @import("../../services/launch.zig");
const programs = @import("../../services/programs.zig");
const iconsmod = @import("../../lib/desktop/icons.zig");

const open_step_ms = 125;
const open_checks = 48;
const handed_checks = 8;
const close_checks = 24;

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const terminals = [_][]const u8{ "foot", "footclient" };

pub const Window = struct {
	address: []const u8,
	title: []const u8,
	app_id: []const u8,
	workspace: []const u8,
	slot: i64,
	version: i64,
	focus: i64,
	pid: i32 = 0,
};

const Out = struct {
	id: []const u8,
	kind: []const u8,
	name: []const u8,
	title: []const u8,
	appId: []const u8,
	address: []const u8,
	workspace: []const u8,
	slot: i64,
	version: i64,
	focus: i64,
	picture: []const u8,
};

pub const Windows = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	list: []Window = &.{},
	query: []u8 = &.{},
	icons: ?*iconsmod.Icons = null,

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Windows {
		const self = try allocator.create(Windows);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.scratch = std.heap.ArenaAllocator.init(allocator),
		};

		return self;
	}

	pub const calls = [_]catalog.Call(Windows){
		.{ .spec = .{ .name = "list", .summary = "Open windows with id, class, title and place", .args = &.{}, .safety = .safe, .reads = true }, .run = callList },
		.{ .spec = .{ .name = "find", .summary = "The one open window with this name, app or id", .args = &.{catalog.s("name")}, .safety = .safe, .reads = true }, .run = callFind },
		.{ .spec = .{ .name = "close", .summary = "Ask one window to close, as its close button does; window is its id or name", .args = &.{catalog.s("window")}, .safety = .safe }, .run = callClose },
	};

	pub const commands = [_]catalog.Command(Windows){
		.{ .spec = .{ .name = "query", .summary = "Filter the window list", .args = &.{catalog.s("query")}, .safety = .safe }, .run = cmdQuery },
		.{ .spec = .{ .name = "focus", .summary = "Focus a window; focus is its id", .args = &.{catalog.s("focus")}, .safety = .safe }, .run = cmdFocus },
		.{ .spec = .{ .name = "launch", .summary = "Launch a terminal window", .args = &.{catalog.s("launch")}, .safety = .safe }, .run = cmdLaunch },
	};

	pub fn provider(self: *Windows) hubmod.Provider {
		return hubmod.Provider.of(Windows, "windows", self);
	}

	fn callList(self: *Windows, _: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		var out: std.ArrayList(hypr.Client) = .empty;
		for (try hypr.clients(self.io, arena.allocator())) |value| if (hypr.Client.of(value)) |client| try out.append(arena.allocator(), client);
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(out.items, .{})});
	}

	fn callFind(self: *Windows, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const client = try windowname.find(try hypr.clients(self.io, arena.allocator()), json.textAt(args, "name"));
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(hypr.Client.of(client) orelse return error.TargetGone, .{})});
	}

	fn callClose(self: *Windows, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const client = try windowname.find(try hypr.clients(self.io, a), json.textAt(args, "window"));
		const address = json.textAt(client, "address");
		if (self.usingLua()) {
			const done = try hypr.ctl(self.io, a, &.{ "eval", try std.fmt.allocPrint(a, "hl.dispatch(hl.dsp.window.close({{window = \"address:{s}\"}}))", .{address}) });
			done.deinit(a);
		} else _ = try hypr.request(self.io, a, try std.fmt.allocPrint(a, "dispatch closewindow address:{s}", .{address}));
		const closed = for (0..close_checks) |_| {
			sleep.ms(open_step_ms);
			_ = windowname.find(try hypr.clients(self.io, a), address) catch break true;
		} else false;
		self.refresh();
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{ .window = address, .title = json.textAt(client, "title"), .closed = closed }, .{})});
	}

	fn cmdQuery(self: *Windows, value: json.Value) void {
		if (json.field(value, "query") != null) self.setQuery(json.textAt(value, "query"));
	}

	fn cmdFocus(self: *Windows, value: json.Value) void {
		const focus_id = json.textAt(value, "focus");
		if (focus_id.len > 0) self.focus(focus_id);
	}

	fn cmdLaunch(self: *Windows, value: json.Value) void {
		const launch_id = json.textAt(value, "launch");
		if (launch_id.len > 0) self.launch(launch_id);
	}


	pub fn start(self: *Windows) !void {
		self.refresh();

		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();
	}

	fn loop(self: *Windows) void {
		var runner = looper.Loop{ .interval_ms = 1000, .first_ms = 1000 };
		runner.run(Windows, self, tick);
	}

	fn tick(self: *Windows) looper.Next {
		if (self.watched()) self.refresh();
		return .ok;
	}

	fn watched(self: *Windows) bool {
		const server = self.hub.ipc orelse return false;
		return server.clients.items.len > 0;
	}

	pub fn refresh(self: *Windows) void {
		const body = hypr.request(self.io, self.allocator, "j/clients") catch return;
		defer self.allocator.free(body);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();
		const versions = self.versionsFile(allocator);
		const next = parseClients(allocator, body, parseVersions(allocator, versions)) catch return;

		self.mutex.lockUncancelable(self.io);

		if (sameAs(self.list, next)) {
			self.mutex.unlock(self.io);
			return;
		}

		const owned = cloneList(self.allocator, next) catch {
			self.mutex.unlock(self.io);
			return;
		};

		freeList(self.allocator, self.list);
		self.list = owned;

		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	fn versionsFile(self: *Windows, allocator: Allocator) []const u8 {
		const path = paths.stateFile(self.io, allocator, "hypr/versions.json");
		return proc.readFile(self.io, allocator, path) catch "";
	}

	fn usingLua(self: *Windows) bool {
		return hypr.usingLua(self.io, self.allocator);
	}

	pub fn setQuery(self: *Windows, query: []const u8) void {
		const next = self.allocator.dupe(u8, query) catch return;

		self.mutex.lockUncancelable(self.io);

		if (std.mem.eql(u8, self.query, next)) {
			self.mutex.unlock(self.io);
			self.allocator.free(next);
			return;
		}

		self.allocator.free(self.query);
		self.query = next;
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	pub fn has(self: *Windows, address: []const u8) bool {
		const bare = if (std.mem.startsWith(u8, address, "0x")) address[2..] else address;
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		for (self.list) |window| {
			if (std.mem.eql(u8, if (std.mem.startsWith(u8, window.address, "0x")) window.address[2..] else window.address, bare)) return true;
		}
		return false;
	}

	pub fn focus(self: *Windows, address: []const u8) void {
		if (address.len == 0) return;

		const copy = self.allocator.dupe(u8, address) catch return;

		const thread = std.Thread.spawn(.{}, focusThread, .{ self, copy }) catch {
			self.allocator.free(copy);
			return;
		};
		thread.detach();
	}

	fn focusThread(self: *Windows, raw: []u8) void {
		defer self.allocator.free(raw);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();
		const address = if (std.mem.startsWith(u8, raw, "0x"))
			raw
		else
			std.fmt.allocPrint(allocator, "0x{s}", .{raw}) catch return;

		var slot: i64 = 0;
		var version: i64 = 1;

		self.mutex.lockUncancelable(self.io);
		for (self.list) |window| {
			if (!std.mem.eql(u8, window.address, address)) continue;
			slot = window.slot;
			version = window.version;
		}
		self.mutex.unlock(self.io);

		for (0..3) |attempt| {
			self.dispatch(allocator, address, slot, version);

			if (attempt == 2 or self.focused(address)) return;

			sleep.ms(60);
		}
	}

	fn dispatch(self: *Windows, allocator: Allocator, address: []const u8, slot: i64, version: i64) void {
		if (self.usingLua()) {
			const script = std.fmt.allocPrint(allocator, "require(\"binds.versions\").visit({d}, {d}); hl.dispatch(hl.dsp.focus({{window = \"address:{s}\"}}))", .{ slot, version, address }) catch return;
			const result = hypr.ctl(self.io, self.allocator, &.{ "eval", script }) catch return;
			result.deinit(self.allocator);
			return;
		}

		const command = std.fmt.allocPrint(allocator, "dispatch focuswindow address:{s}", .{address}) catch return;
		const answer = hypr.request(self.io, self.allocator, command) catch return;
		self.allocator.free(answer);
	}

	fn focused(self: *Windows, address: []const u8) bool {
		const body = hypr.request(self.io, self.allocator, "j/activewindow") catch return true;
		defer self.allocator.free(body);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const parsed = json.parse(arena.allocator(), std.mem.trim(u8, body, " \t\r\n")) catch return true;

		return std.mem.eql(u8, json.textAt(parsed.value, "address"), address);
	}

	pub fn launch(self: *Windows, id: []const u8) void {
		if (id.len == 0) return;

		const copy = self.allocator.dupe(u8, id) catch return;

		const thread = std.Thread.spawn(.{}, launchThread, .{ self, copy }) catch {
			self.allocator.free(copy);
			return;
		};
		thread.detach();
	}

	fn launchThread(self: *Windows, id: []u8) void {
		defer self.allocator.free(id);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();
		const app_id = if (std.mem.startsWith(u8, id, "app:")) id["app:".len..] else id;
		const dirs = launching.appDirs(self.io, allocator) catch return;
		const found = launching.find(self.io, allocator, dirs, app_id) catch return;
		const argv = launching.command(allocator, found, .{}, programs.get(self.io, allocator, .terminal)) catch return;
		exec.detach(self.io, argv) catch return;
	}

	pub const Opened = struct { state: enum { window, handed_over, waiting }, window: []const u8 = "", title: []const u8 = "" };

	pub fn open(self: *Windows, arena: Allocator, argv: []const []const u8) !Opened {
		self.refresh();
		const before = try self.addresses(arena);
		const running = try launching.Running.start(self.io, self.allocator, try launching.withControls(arena, argv));
		defer running.release();
		var idle: usize = 0;
		for (0..open_checks) |_| {
			sleep.ms(open_step_ms);
			const code = running.code.load(.acquire);
			self.refresh();
			for (try self.addresses(arena)) |now| {
				for (before) |old| {
					if (old.pid == now.pid and std.mem.eql(u8, old.address, now.address)) break;
				} else if (code == 0 or proc.descends(self.io, arena, running.pid, now.pid)) return .{ .state = .window, .window = now.address, .title = now.title };
			}
			if (code > 0) return error.LaunchFailed;
			if (code == 0) idle += 1;
			if (idle == handed_checks) return .{ .state = .handed_over };
		}
		return .{ .state = .waiting };
	}

	const Seen = struct { address: []const u8, title: []const u8, pid: i32 };

	fn addresses(self: *Windows, arena: Allocator) ![]const Seen {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const out = try arena.alloc(Seen, self.list.len);
		for (self.list, out) |window, *pair| pair.* = .{ .address = try arena.dupe(u8, window.address), .title = try arena.dupe(u8, window.title), .pid = window.pid };
		return out;
	}

	pub fn render(self: *Windows, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);
		const arena = self.scratch.allocator();

		var rows: std.ArrayListUnmanaged(Out) = .empty;

		for (self.list) |window| {
			if (!windowname.has(window.title, window.app_id, self.query)) continue;

			try rows.append(arena, .{
				.id = try std.fmt.allocPrint(arena, "win:{s}", .{window.address}),
				.kind = "window",
				.name = windowname.of(window.title, window.app_id),
				.title = window.title,
				.appId = window.app_id,
				.address = window.address,
				.workspace = window.workspace,
				.slot = window.slot,
				.version = window.version,
				.focus = window.focus,
				.picture = if (self.icons) |icons| icons.lookup(window.app_id).path else "",
			});
		}

		try writer.print("{f}", .{std.json.fmt(.{ .list = rows.items, .empty = "No windows open" }, .{})});
	}
};

pub fn commandWord(title: []const u8) []const u8 {
	const end = std.mem.indexOfScalar(u8, title, ' ') orelse title.len;
	var word = title[0..end];

	if (word.len > 0 and word[word.len - 1] == ':') word = word[0 .. word.len - 1];
	if (word.len == 0) return "";
	if (std.mem.indexOfAny(u8, word, "/~") != null) return "";

	return word;
}

fn isTerminal(class: []const u8) bool {
	for (terminals) |name| {
		if (std.ascii.eqlIgnoreCase(class, name)) return true;
	}

	return false;
}

fn appIdOf(class: []const u8, title: []const u8) []const u8 {
	if (!isTerminal(class)) return class;

	const word = commandWord(title);
	return if (word.len > 0) word else class;
}

const Slot = struct { slot: i64, version: i64 };

fn workspaceSlot(name: []const u8) ?Slot {
	var text = name;

	if (text.len > 0 and text[0] == 'v') text = text[1..];
	if (text.len == 0) return null;

	if (std.mem.indexOfScalar(u8, text, '.')) |dot| {
		const slot = std.fmt.parseInt(i64, text[0..dot], 10) catch return null;
		const version = std.fmt.parseInt(i64, text[dot + 1 ..], 10) catch return null;

		return .{ .slot = slot, .version = version };
	}

	const slot = std.fmt.parseInt(i64, text, 10) catch return null;

	return .{ .slot = slot, .version = 1 };
}

fn parseVersions(allocator: Allocator, body: []const u8) std.json.Value {
	if (body.len == 0) return .null;

	const parsed = json.parse(allocator, body) catch return .null;

	return parsed.value;
}

fn wantedVersion(versions: std.json.Value, slot: i64) i64 {
	var buffer: [24]u8 = undefined;
	const key = std.fmt.bufPrint(&buffer, "{d}", .{slot}) catch return 1;
	const found = json.integer(json.field(versions, key));

	return if (found < 1) 1 else found;
}

fn parseClients(allocator: Allocator, body: []const u8, versions: std.json.Value) ![]const Window {
	const trimmed = std.mem.trim(u8, body, " \t\r\n");
	if (trimmed.len == 0) return &.{};

	const parsed = try json.parse(allocator, trimmed);

	var found: std.ArrayListUnmanaged(Window) = .empty;

	for (json.list(parsed.value)) |client| {
		const workspace = json.textDeep(client, &.{ "workspace", "name" });
		const place = workspaceSlot(workspace) orelse continue;
		if (place.version != wantedVersion(versions, place.slot)) continue;

		const class = json.textAt(client, "class");
		const title = json.textAt(client, "title");

		try found.append(allocator, .{
			.address = try allocator.dupe(u8, json.textAt(client, "address")),
			.title = try allocator.dupe(u8, title),
			.app_id = try allocator.dupe(u8, appIdOf(class, title)),
			.workspace = try allocator.dupe(u8, workspace),
			.pid = std.math.cast(i32, json.integer(json.field(client, "pid"))) orelse 0,
			.slot = place.slot,
			.version = place.version,
			.focus = blk: {
				const history = json.field(client, "focusHistoryID") orelse break :blk 999;
				break :blk if (json.integer(history) < 0) 999 else json.integer(history);
			},
		});
	}

	sortmod.stable(Window, found.items, {}, struct {
		fn older(_: void, a: Window, b: Window) bool {
			return a.focus < b.focus;
		}
	}.older);

	return found.items;
}

fn sameAs(current: []const Window, next: []const Window) bool {
	if (current.len != next.len) return false;

	for (current, next) |a, b| {
		if (a.slot != b.slot or a.version != b.version or a.focus != b.focus) return false;
		if (!std.mem.eql(u8, a.address, b.address)) return false;
		if (!std.mem.eql(u8, a.title, b.title)) return false;
		if (!std.mem.eql(u8, a.app_id, b.app_id)) return false;
		if (!std.mem.eql(u8, a.workspace, b.workspace)) return false;
	}

	return true;
}

fn cloneList(allocator: Allocator, next: []const Window) ![]Window {
	const out = try allocator.alloc(Window, next.len);
	errdefer allocator.free(out);

	var filled: usize = 0;
	errdefer for (out[0..filled]) |window| freeWindow(allocator, window);

	for (next, 0..) |window, index| {
		out[index] = .{
			.address = try allocator.dupe(u8, window.address),
			.title = try allocator.dupe(u8, window.title),
			.app_id = try allocator.dupe(u8, window.app_id),
			.workspace = try allocator.dupe(u8, window.workspace),
			.slot = window.slot,
			.version = window.version,
			.focus = window.focus,
			.pid = window.pid,
		};
		filled = index + 1;
	}

	return out;
}

fn freeWindow(allocator: Allocator, window: Window) void {
	allocator.free(window.address);
	allocator.free(window.title);
	allocator.free(window.app_id);
	allocator.free(window.workspace);
}

fn freeList(allocator: Allocator, list: []Window) void {
	for (list) |window| freeWindow(allocator, window);
	if (list.len > 0) allocator.free(list);
}

test "the command word of a terminal title is the app" {
	try std.testing.expectEqualStrings("nvim", commandWord("nvim: src/main.zig"));
	try std.testing.expectEqualStrings("yazi", commandWord("yazi"));
	try std.testing.expectEqualStrings("", commandWord("~/src: file"));
	try std.testing.expectEqualStrings("", commandWord("/usr/bin/top"));
	try std.testing.expectEqualStrings("", commandWord(""));
}

test "terminal windows take the command word, everything else the class" {
	try std.testing.expectEqualStrings("btop", appIdOf("foot", "btop"));
	try std.testing.expectEqualStrings("foot", appIdOf("foot", "~/src"));
	try std.testing.expectEqualStrings("firefox", appIdOf("firefox", "Mozilla Firefox"));
	try std.testing.expectEqualStrings("ls", appIdOf("FootClient", "ls"));
}

test "a workspace name splits into slot and version" {
	const plain = workspaceSlot("3").?;
	try std.testing.expectEqual(@as(i64, 3), plain.slot);
	try std.testing.expectEqual(@as(i64, 1), plain.version);

	const named = workspaceSlot("v7.4").?;
	try std.testing.expectEqual(@as(i64, 7), named.slot);
	try std.testing.expectEqual(@as(i64, 4), named.version);

	try std.testing.expect(workspaceSlot("special:magic") == null);
	try std.testing.expect(workspaceSlot("") == null);
	try std.testing.expect(workspaceSlot("v") == null);
}

test "windows on another version of a slot are dropped" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();

	const versions = parseVersions(allocator, "{\"2\":3}");
	const body =
		\\[
		\\{"address":"0xaa","title":"foot","class":"firefox","workspace":{"id":2,"name":"v2.3"},"focusHistoryID":0},
		\\{"address":"0xbb","title":"btop","class":"foot","workspace":{"id":2,"name":"v2.1"},"focusHistoryID":1},
		\\{"address":"0xcc","title":"nvim: x","class":"foot","workspace":{"id":1,"name":"1"},"focusHistoryID":2}
		\\]
	;

	const list = try parseClients(allocator, body, versions);

	try std.testing.expectEqual(@as(usize, 2), list.len);
	try std.testing.expectEqualStrings("0xaa", list[0].address);
	try std.testing.expectEqualStrings("firefox", list[0].app_id);
	try std.testing.expectEqualStrings("nvim", list[1].app_id);
	try std.testing.expectEqual(@as(i64, 1), list[1].slot);
}

test "the change check notices a retitled window" {
	const before = [_]Window{.{ .address = "0xaa", .title = "a", .app_id = "a", .workspace = "1", .slot = 1, .version = 1, .focus = 0 }};
	var after = before;
	try std.testing.expect(sameAs(&before, &after));

	after[0].title = "b";
	try std.testing.expect(!sameAs(&before, &after));
}

test "the window query keeps only the matching rows" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	const self = try Windows.create(allocator, io, &hub);
	try hub.add(self.provider());

	self.list = try allocator.dupe(Window, &.{
		.{ .address = "0xaa", .title = "Mozilla Firefox", .app_id = "firefox", .workspace = "1", .slot = 1, .version = 1, .focus = 0 },
		.{ .address = "0xbb", .title = "foot", .app_id = "btop", .workspace = "1", .slot = 1, .version = 1, .focus = 1 },
	});
	self.query = try allocator.dupe(u8, "fire");

	const body = try hub.syncSnapshot(allocator);

	try std.testing.expect(std.mem.indexOf(u8, body, "0xaa") != null);
	try std.testing.expect(std.mem.indexOf(u8, body, "0xbb") == null);
	try std.testing.expect(std.mem.indexOf(u8, body, "\"kind\":\"window\"") != null);
	try std.testing.expect(std.mem.indexOf(u8, body, "No windows open") != null);
}
