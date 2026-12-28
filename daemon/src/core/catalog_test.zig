const std = @import("std");
const hubmod = @import("hub.zig");
const catalog = @import("catalog.zig");
const json = @import("../lib/text/json.zig");

const opencode = @import("../providers/agents/opencode.zig");
const codex = @import("../providers/agents/codex.zig");
const cursor = @import("../providers/agents/cursor.zig");
const lupa = @import("../providers/lupa/lupa.zig");
const daemon = @import("../providers/system/daemon.zig");
const agentname = @import("../providers/agents/agentname.zig");
const notifications = @import("../providers/desktop/notifications.zig");
const plugins = @import("../providers/plugins/plugins.zig");
const workspaces = @import("../providers/desktop/workspaces.zig");
const tray = @import("../providers/desktop/tray.zig");
const github = @import("../providers/github/github.zig");
const tailscale = @import("../providers/tailscale/tailscale.zig");
const weather = @import("../providers/weather/weather.zig");
const system = @import("../providers/system/system.zig");
const apps = @import("../providers/desktop/apps.zig");
const screen = @import("../providers/desktop/screen.zig");
const screenshot = @import("../providers/screenshot/screenshot.zig");
const display = @import("../providers/settings/settings.zig");
const config = @import("../providers/settings/config.zig");
const network = @import("../providers/network/network.zig");
const audio = @import("../providers/system/audio.zig");
const wallpaper = @import("../providers/wallpaper/wallpaper.zig");
const ink = @import("../providers/wallpaper/ink.zig");
const lockscreen = @import("../providers/wallpaper/lockscreen.zig");
const bar = @import("../providers/desktop/bar.zig");
const windows = @import("../providers/desktop/windows.zig");
const subscriptions = @import("../providers/agents/subscriptions.zig");
const icons = @import("../providers/desktop/icons.zig");
const launcher = @import("../providers/launcher/launcher.zig");
const media = @import("../providers/desktop/media.zig");
const calendar = @import("../providers/desktop/calendar.zig");
const vms = @import("../providers/vms/vms.zig");
const disk = @import("../providers/disk/disk.zig");
const actions = @import("../providers/system/actions.zig");
const host_input = @import("../providers/system/input.zig");
const speech = @import("../providers/speech/speech.zig");
const remote = @import("../providers/remote/remote.zig");
const memory = @import("../providers/system/memory.zig");
const files = @import("../providers/files/files.zig");

const Allocator = std.mem.Allocator;
const Writer = std.Io.Writer;

fn appendProvider(list: *std.ArrayListUnmanaged(hubmod.Provider), allocator: Allocator, comptime T: type) !void {
	const ptr = try allocator.create(T);
	try list.append(allocator, ptr.provider());
}

test "provider dispatch tables validate and match the built catalogue exactly" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	var list: std.ArrayListUnmanaged(hubmod.Provider) = .empty;
	try appendProvider(&list, a, opencode.Opencode);
	try appendProvider(&list, a, codex.Codex);
	try appendProvider(&list, a, cursor.Cursor);
	try appendProvider(&list, a, lupa.Lupa);
	try appendProvider(&list, a, daemon.Daemon);
	try appendProvider(&list, a, agentname.AgentName);
	try appendProvider(&list, a, notifications.Notifications);
	try appendProvider(&list, a, plugins.Plugins);
	try appendProvider(&list, a, workspaces.Workspaces);
	try appendProvider(&list, a, tray.Tray);
	try appendProvider(&list, a, github.Github);
	try appendProvider(&list, a, tailscale.Tailscale);
	try appendProvider(&list, a, weather.Weather);
	try appendProvider(&list, a, system.System);
	try appendProvider(&list, a, apps.Apps);
	try appendProvider(&list, a, screen.Screen);
	try appendProvider(&list, a, screenshot.Screenshot);
	try appendProvider(&list, a, display.Settings);
	try appendProvider(&list, a, config.Config);
	try appendProvider(&list, a, network.Network);
	try appendProvider(&list, a, audio.Audio);
	try appendProvider(&list, a, wallpaper.Wallpaper);
	try appendProvider(&list, a, ink.Ink);
	try appendProvider(&list, a, lockscreen.Lockscreen);
	try appendProvider(&list, a, bar.Bar);
	try appendProvider(&list, a, windows.Windows);
	try appendProvider(&list, a, subscriptions.Subscriptions);
	try appendProvider(&list, a, icons.Icons);
	try appendProvider(&list, a, launcher.Launcher);
	try appendProvider(&list, a, media.Media);
	try appendProvider(&list, a, calendar.Calendar);
	try appendProvider(&list, a, vms.Vms);
	try appendProvider(&list, a, disk.Disk);
	try appendProvider(&list, a, actions.Actions);
	try appendProvider(&list, a, host_input.Input);
	try appendProvider(&list, a, speech.Speech);
	try appendProvider(&list, a, remote.Remote);
	try appendProvider(&list, a, memory.Memory);
	try appendProvider(&list, a, files.Files);

	try catalog.validate(std.testing.allocator, list.items);
	const body = try catalog.buildJson(list.items, std.testing.allocator);
	defer std.testing.allocator.free(body);
	const parsed = try json.parse(a, body);
	const entries = switch (parsed.value) {
		.array => |items| items.items,
		else => return error.NotArray,
	};

	var expected: std.StringHashMapUnmanaged(void) = .empty;
	var expected_visible: std.StringHashMapUnmanaged(void) = .empty;
	for (list.items) |provider| {
		const groups = [_][]const catalog.Spec{ provider.catalog_commands, provider.catalog_calls };
		for (groups) |specs| {
			for (specs) |spec| {
				const name = try std.fmt.allocPrint(a, "{s}.{s}", .{ provider.key, spec.name });
				try expected.put(a, name, {});
				if (!spec.hidden) try expected_visible.put(a, name, {});
			}
		}
	}

	try std.testing.expect(expected.count() > expected_visible.count());
	try std.testing.expectEqual(expected.count(), entries.len);
	var previous: []const u8 = "";
	for (entries, 0..) |entry, index| {
		const name = json.textAt(entry, "name");
		try std.testing.expect(name.len > 0);
		if (index > 0) try std.testing.expect(std.mem.lessThan(u8, previous, name));
		previous = name;
		try std.testing.expect(expected.contains(name));
		try std.testing.expect(json.textAt(entry, "summary").len > 0);
		try std.testing.expect(json.field(entry, "args").? == .object);
		try std.testing.expect(json.field(entry, "hidden").? == .bool);
		const safety = json.textAt(entry, "safety");
		try std.testing.expect(std.mem.eql(u8, safety, "safe") or std.mem.eql(u8, safety, "confirm"));
	}

	const visible_body = try catalog.buildVisibleJson(list.items, std.testing.allocator);
	defer std.testing.allocator.free(visible_body);
	const visible_parsed = try json.parse(a, visible_body);
	const visible_entries = switch (visible_parsed.value) {
		.array => |items| items.items,
		else => return error.NotArray,
	};
	try std.testing.expectEqual(expected_visible.count(), visible_entries.len);
	for (visible_entries) |entry| {
		try std.testing.expect(expected_visible.contains(json.textAt(entry, "name")));
		try std.testing.expect(!json.flag(entry, "hidden"));
	}
	const excluded = [_][]const u8{
		"actions.allow",
		"actions.cancel",
		"actions.prepare",
		"files.place",
		"ink.stats",
		"input.stop",
		"lockscreen.turn",
		"lockscreen.unlock",
		"lupa.confirm",
		"lupa.jobAdd",
		"lupa.jobDrop",
		"lupa.listen",
		"lupa.open",
		"lupa.over",
		"lupa.place",
		"lupa.plan",
		"lupa.retry",
		"lupa.send",
		"lupa.shelf",
		"lupa.stop",
		"lupa.usage",
		"memory.add",
		"memory.correct",
		"memory.export",
		"memory.forget",
		"memory.get",
		"memory.import",
		"memory.list",
		"memory.pin",
		"memory.search",
		"memory.stats",
		"network.inject",
		"remote.alerts",
		"remote.beat",
		"remote.devices",
		"remote.disconnect",
		"remote.hide",
		"remote.link",
		"remote.log",
		"remote.remove",
		"remote.rights",
		"remote.set",
		"remote.status",
		"settings.set",
		"speech.cancel",
		"speech.insert",
		"speech.listen",
		"speech.pause",
		"speech.remote",
		"speech.resume",
		"speech.stop",
		"speech.take",
		"system.end",
		"vms.record",
		"vms.run_scenario",
		"wallpaper.stats",
	};
	try std.testing.expectEqual(excluded.len, expected.count() - expected_visible.count());
	for (excluded) |name| {
		try std.testing.expect(expected.contains(name));
		try std.testing.expect(!expected_visible.contains(name));
	}
	try std.testing.expect(std.mem.indexOf(u8, visible_body, "\"name\":\"network.inject\"") == null);
	try std.testing.expect(std.mem.indexOf(u8, body, "\"name\":\"network.inject\"") != null);
	var audio_volume: ?json.Value = null;
	for (entries) |entry| {
		if (std.mem.eql(u8, json.textAt(entry, "name"), "audio.volume")) audio_volume = entry;
	}
	const volume_entry = audio_volume orelse return error.MissingAudioVolume;
	try std.testing.expectEqualStrings("Set the volume of the default output or a node", json.textAt(volume_entry, "summary"));
	try std.testing.expectEqualStrings("integer?", json.textAt(json.field(volume_entry, "args").?, "id"));
}

const Probe = struct {
	hits: u32 = 0,

	pub const commands = [_]catalog.Command(Probe){
		.{ .spec = .{ .name = "ping", .summary = "Ping the probe", .args = &.{}, .safety = .safe }, .run = cmdPing },
	};

	pub const calls = [_]catalog.Call(Probe){
		.{ .spec = .{ .name = "pong", .summary = "Pong the probe", .args = &.{}, .safety = .confirm }, .run = callPong },
	};

	fn cmdPing(self: *Probe, value: json.Value) void {
		if (json.field(value, "ping") != null) self.hits += 1;
	}

	fn callPong(self: *Probe, _: json.Value, allocator: Allocator) anyerror![]u8 {
		self.hits += 10;
		return allocator.dupe(u8, "{}");
	}

	pub fn render(_: *Probe, writer: *Writer) !void {
		try writer.writeAll("{}");
	}
};

test "daemon commands call returns the catalogue" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	var hub: hubmod.Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	defer hub.deinit();
	const provider = try a.create(daemon.Daemon);
	provider.* = .{
		.allocator = a,
		.io = std.testing.io,
		.hub = &hub,
		.scratch = std.heap.ArenaAllocator.init(a),
		.started = 0,
	};
	try hub.add(provider.provider());

	const reply = (try hub.call("daemon", "commands", .{ .object = .empty }, a)) orelse return error.NoReply;
	const parsed = try json.parse(a, reply);
	const entries = switch (parsed.value) {
		.array => |items| items.items,
		else => return error.NotArray,
	};
	try std.testing.expectEqual(@as(usize, 1), entries.len);
	try std.testing.expectEqualStrings("daemon.commands", json.textAt(entries[0], "name"));
}

test "dispatch only reaches table commands and catalogue lists exactly those" {
	var probe: Probe = .{};
	var hub: hubmod.Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	defer hub.deinit();
	try hub.add(hubmod.Provider.of(Probe, "probe", &probe));

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	hub.command((try json.parse(a, "{\"probe\":{\"other\":true}}")).value);
	try std.testing.expectEqual(@as(u32, 0), probe.hits);
	try std.testing.expectError(error.UnknownMethod, hub.call("probe", "other", .{ .bool = true }, a));
	hub.command((try json.parse(a, "{\"probe\":{\"ping\":true}}")).value);
	try std.testing.expectEqual(@as(u32, 1), probe.hits);
	_ = try hub.call("probe", "pong", .{ .bool = true }, a);
	try std.testing.expectEqual(@as(u32, 11), probe.hits);

	const body = try hub.commands(a);
	const parsed = try json.parse(a, body);
	const entries = switch (parsed.value) {
		.array => |items| items.items,
		else => return error.NotArray,
	};
	try std.testing.expectEqual(@as(usize, 2), entries.len);
	try std.testing.expectEqualStrings("probe.ping", json.textAt(entries[0], "name"));
	try std.testing.expectEqualStrings("safe", json.textAt(entries[0], "safety"));
	try std.testing.expectEqualStrings("probe.pong", json.textAt(entries[1], "name"));
	try std.testing.expectEqualStrings("confirm", json.textAt(entries[1], "safety"));
}

const Mixed = struct {
	last: []const u8 = "",

	pub const commands = [_]catalog.Command(Mixed){
		.{ .spec = .{ .name = "open", .summary = "Open", .args = &.{catalog.s("open")}, .safety = .safe }, .run = cmdOpen },
		.{ .spec = .{ .name = "default", .summary = "Default", .args = &.{catalog.s("id")}, .safety = .safe }, .run = cmdDefault },
	};
	pub const calls = [_]catalog.Call(Mixed){
		.{ .spec = .{ .name = "read", .summary = "Read", .args = &.{}, .safety = .safe }, .run = callRead },
	};

	fn cmdOpen(self: *Mixed, value: json.Value) void {
		self.last = json.textAt(value, "open");
	}

	fn cmdDefault(self: *Mixed, value: json.Value) void {
		self.last = json.textAt(json.field(value, "default").?, "id");
	}

	fn callRead(_: *Mixed, _: json.Value, allocator: Allocator) anyerror![]u8 {
		return allocator.dupe(u8, "1");
	}

	pub fn render(_: *Mixed, writer: *Writer) !void {
		try writer.writeAll("{}");
	}
};

test "a call with the catalogue's own argument shape reaches a command" {
	var mixed: Mixed = .{};
	var hub: hubmod.Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	defer hub.providers.deinit(std.testing.allocator);
	try hub.add(hubmod.Provider.of(Mixed, "mixed", &mixed));
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	for ([_][3][]const u8{
		.{ "open", "{\"open\":\"firefox\"}", "firefox" },
		.{ "open", "\"ghostty\"", "ghostty" },
		.{ "default", "{\"id\":\"sink\"}", "sink" },
	}) |case| {
		const args = (try json.parse(a, case[1])).value;
		try std.testing.expect(try hub.call("mixed", case[0], args, a) == null);
		hub.command(try hubmod.Hub.asCommand("mixed", case[0], args, a));
		try std.testing.expectEqualStrings(case[2], mixed.last);
	}
	try std.testing.expectEqualStrings("1", (try hub.call("mixed", "read", .null, a)).?);
	try std.testing.expectError(error.UnknownMethod, hub.call("mixed", "nope", .null, a));
}

const Contract = struct {
	pub const calls = [_]catalog.Call(Contract){
		.{ .spec = .{ .name = "search", .summary = "Search \"quoted\"", .args = &.{catalog.s("query")}, .safety = .safe, .reads = true }, .run = none },
		.{ .spec = .{ .name = "bounds", .summary = "Ranges", .args = &.{ catalog.ir("steps", 0, 200), catalog.ir("least", 1, null), catalog.nr("most", null, 0.5), catalog.opt(catalog.nr("level", 0, 1)) }, .safety = .safe }, .run = none },
		.{ .spec = .{ .name = "dns", .summary = "Per value rules", .args = &.{ catalog.ev("action", &.{ "show", "set" }, &.{"set"}), catalog.opt(catalog.e("mode", &.{ "a", "b" })) }, .safety = .confirm }, .run = none },
		.{ .spec = .{ .name = "clean", .summary = "Confirm flag", .args = &.{ catalog.a("paths"), catalog.b("confirm") }, .safety = .confirm }, .run = none },
		.{ .spec = .{ .name = "shapes", .summary = "Every kind", .args = &.{ catalog.o("layout"), catalog.any("value"), catalog.opt(catalog.n("ratio")), catalog.opt(catalog.i("count")) }, .safety = .safe }, .run = none },
		.{ .spec = .{ .name = "secret", .summary = "Hidden", .args = &.{}, .safety = .safe, .hidden = true }, .run = none },
	};

	fn none(_: *Contract, _: json.Value, allocator: Allocator) anyerror![]u8 {
		return allocator.dupe(u8, "{}");
	}

	pub fn render(_: *Contract, writer: *Writer) !void {
		try writer.writeAll("{}");
	}
};

test "the catalogue fixture the agent client is tested against is what the daemon writes" {
	var contract: Contract = .{};
	const body = try catalog.buildJson(&[_]hubmod.Provider{hubmod.Provider.of(Contract, "disk", &contract)}, std.testing.allocator);
	defer std.testing.allocator.free(body);
	try std.testing.expectEqualStrings(std.mem.trim(u8, @embedFile("fixtures/catalog.json"), "\n"), body);
}
