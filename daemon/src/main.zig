const std = @import("std");
const hubmod = @import("hub.zig");
const ipc = @import("ipc.zig");
const proc = @import("primitives/proc.zig");
const sock = @import("primitives/sock.zig");
const http = @import("primitives/http.zig");
const opencode = @import("providers/opencode.zig");
const codex = @import("providers/codex.zig");
const claude = @import("providers/claude.zig");
const activity = @import("providers/activity.zig");
const cursor = @import("providers/cursor.zig");
const daemon = @import("providers/daemon.zig");
const github = @import("providers/github.zig");
const agentname = @import("providers/agentname.zig");
const workspaces = @import("providers/workspaces.zig");
const tray = @import("providers/tray.zig");
const notifications = @import("providers/notifications.zig");
const plugins = @import("providers/plugins.zig");
const weather = @import("providers/weather.zig");
const system = @import("providers/system.zig");
const apps = @import("providers/apps.zig");
const screen = @import("providers/screen.zig");
const settings = @import("providers/settings.zig");
const config_provider = @import("providers/config.zig");
const network = @import("providers/network.zig");
const audio = @import("providers/audio.zig");
const wallpaper = @import("providers/wallpaper.zig");
const ink = @import("providers/ink.zig");
const stills = @import("providers/stills.zig");
const lockscreen = @import("providers/lockscreen.zig");
const wayland = @import("primitives/wayland.zig");
const bar = @import("providers/bar.zig");
const launcher = @import("providers/launcher.zig");
const icons = @import("providers/icons.zig");
const subscriptions = @import("providers/subscriptions.zig");
const supervisor = @import("providers/supervisor.zig");
const windows = @import("providers/windows.zig");
const media = @import("providers/media.zig");
const calendar = @import("providers/calendar.zig");
const vms = @import("providers/vms.zig");
const fsd = @import("providers/disk/fsd.zig");
const files = @import("providers/files/build.zig");
const disk = @import("providers/disk/disk.zig");
const iconsmod = @import("primitives/icons.zig");
const cli = @import("cli.zig");
const memmod = @import("mem.zig");
const tiles = @import("tiles.zig");
const terminal = @import("terminal.zig");
const json = @import("primitives/json.zig");
const sleep = @import("primitives/sleep.zig");
const vsock = @import("providers/vms/vsock.zig");
const environ = @import("primitives/environ.zig");
const exec = @import("primitives/exec.zig");

pub const allocator = std.heap.smp_allocator;

const Context = struct {
	allocator: std.mem.Allocator,
	io: std.Io,
	hub: *hubmod.Hub,
	opencode: *opencode.Opencode,
	github: *github.Github,
	plugins: *plugins.Plugins,
	weather: *weather.Weather,
	config: *config_provider.Config,
	wallpaper: *wallpaper.Wallpaper,
	ink: *ink.Ink,
	terminal: *terminal.Terminal,
	subscriptions: *subscriptions.Subscriptions,
	socket_path: []const u8,
};

fn dismissThunk(ctx: *anyopaque, id: []const u8) void {
	const context: *Context = @ptrCast(@alignCast(ctx));
	context.opencode.dismiss(id);
}

fn applyWallpaper(context: *Context, path: []const u8, band: i64, transition: []const u8, fade: bool, output: []const u8) void {
	if (wallpaper.pluginId(path)) |id| {
		var arena = std.heap.ArenaAllocator.init(context.allocator);
		defer arena.deinit();
		if (plugins.enabledWallpaper(context.io, arena.allocator(), id)) |found| {
			context.wallpaper.save(path);
			if (band > 0) context.ink.set(band, null);
			context.ink.scene(true);
			context.ink.sceneStill(id);
			if (found.ink.len > 0) context.ink.paintAll(found.ink);
			context.terminal.apply(id);
		}
	} else if (path.len > 0) {
		if (output.len == 0) {
			context.wallpaper.save(path);
			if (context.terminal.active()) context.terminal.apply("");
			context.ink.scene(false);
		}
		context.ink.apply(path, band, transition, fade, output);
	}
}

fn callJson(context: *Context, arena: std.mem.Allocator, target: enum { theme, font }, args: anytype) void {
	const body = std.fmt.allocPrint(arena, "{f}", .{std.json.fmt(args, .{})}) catch return;
	const parsed = json.parse(arena, body) catch return;

	_ = switch (target) {
		.theme => context.plugins.call("theme", parsed.value, arena),
		.font => context.config.call("set", parsed.value, arena),
	} catch {};
}

fn activateAppearance(context: *Context, id: []const u8) bool {
	var arena_state = std.heap.ArenaAllocator.init(context.allocator);
	defer arena_state.deinit();
	const arena = arena_state.allocator();

	if (std.mem.startsWith(u8, id, "wallpaper:")) {
		applyWallpaper(context, id["wallpaper:".len..], 0, "", true, "");
	} else if (std.mem.startsWith(u8, id, "color:")) {
		callJson(context, arena, .theme, .{ .id = id["color:".len..] });
	} else if (std.mem.startsWith(u8, id, "theme:")) {
		const theme = id["theme:".len..];
		callJson(context, arena, .theme, .{ .id = theme });

		const rows = context.plugins.themeRows(arena) catch return true;
		for (rows) |row| {
			if (std.mem.eql(u8, row.id, theme) and row.background.len > 0) applyWallpaper(context, row.background, 0, "", true, "");
		}
	} else if (std.mem.startsWith(u8, id, "font:")) {
		callJson(context, arena, .font, .{ .key = "fontFamily", .value = id["font:".len..] });
	} else {
		return false;
	}

	return true;
}

fn commandThunk(ctx: *anyopaque, value: json.Value) void {
	const context: *Context = @ptrCast(@alignCast(ctx));

	if (json.field(value, "wallpaper")) |wp_cmd| {
		if (json.field(wp_cmd, "apply")) |target| {
			const fade = if (json.field(target, "fade")) |_| json.flag(target, "fade") else true;
			applyWallpaper(context, json.textAt(target, "path"), json.integer(json.field(target, "band")), json.textAt(target, "transition"), fade, json.textAt(target, "output"));
		}

		const scene = context.terminal.active();
		if (json.flag(wp_cmd, "scan")) context.wallpaper.reload();
		const still = json.textAt(wp_cmd, "still");
		if (still.len > 0) if (context.wallpaper.activePlugin(context.allocator)) |id| {
			defer context.allocator.free(id);
			if (std.mem.eql(u8, id, still)) context.ink.sceneStill(id);
		};
		if (json.field(wp_cmd, "play") != null) if (scene) context.terminal.play() else wayland.play();
		if (json.field(wp_cmd, "settle") != null) if (scene) context.terminal.settle() else wayland.settle();
		if (json.field(wp_cmd, "pause")) |paused| {
			const flag = paused == .bool and paused.bool;
			if (scene) context.terminal.pause(flag) else wayland.pause(flag);
		}
		if (json.field(wp_cmd, "frame")) |frame| context.ink.saveStill(json.textAt(frame, "path"), json.numberAt(frame, "t"));

		return;
	}

	if (json.field(value, "launcher")) |launcher_cmd| {
		if (activateAppearance(context, json.textAt(launcher_cmd, "activate"))) return;
	}

	context.hub.command(value);
}

fn callThunk(ctx: *anyopaque, target: []const u8, method: []const u8, args: json.Value, alloc: std.mem.Allocator) anyerror![]u8 {
	const context: *Context = @ptrCast(@alignCast(ctx));

	if (std.mem.eql(u8, target, "state") or std.mem.eql(u8, target, "ui")) return context.hub.syncSnapshot(alloc);
	if (std.mem.eql(u8, target, "wallpaper") and isInkMethod(method)) return context.ink.call(method, args, alloc);
	if (try context.hub.call(target, method, args, alloc)) |reply| return reply;

	var inner: std.json.ObjectMap = .empty;
	try inner.put(alloc, method, args);
	var outer: std.json.ObjectMap = .empty;
	try outer.put(alloc, target, .{ .object = inner });
	commandThunk(ctx, .{ .object = outer });

	return alloc.dupe(u8, "{}");
}

fn isInkMethod(method: []const u8) bool {
	for ([_][]const u8{ "filmstrip", "preview", "frame", "stats" }) |name| if (std.mem.eql(u8, method, name)) return true;
	return false;
}

fn refreshThunk(ctx: *anyopaque) void {
	const thread = std.Thread.spawn(.{}, refreshAll, .{ctx}) catch return;
	thread.detach();
}

fn refreshAll(ctx: *anyopaque) void {
	const context: *Context = @ptrCast(@alignCast(ctx));
	context.opencode.refreshAll();
	context.subscriptions.refresh();
	context.github.refresh();
	context.weather.search("");
}

const Verb = struct {
	name: []const u8,
	run: *const fn (std.Io, []const []const u8) anyerror!void,
	hint: []const u8 = "",
};

const verbs = [_]Verb{
	.{ .name = "agent", .run = agentVerb },
	.{ .name = "restart", .run = cli.restart },
	.{ .name = "state", .run = cli.state },
	.{ .name = "doctor", .run = cli.doctor },
	.{ .name = "bench", .run = cli.bench, .hint = " [widgets|disk|files|wallpaper]" },
	.{ .name = "mem", .run = memVerb, .hint = " [check|leak]" },
	.{ .name = "parity", .run = @import("parity.zig").run },
	.{ .name = "call", .run = cli.call },
	.{ .name = "plugin", .run = cli.plugin },
	.{ .name = "vm", .run = cli.virtualMachines },
	.{ .name = "open", .run = cli.open },
	.{ .name = "app", .run = cli.app },
	.{ .name = "disk", .run = cli.disk },
	.{ .name = "settings", .run = cli.settings },
	.{ .name = "bar", .run = cli.settings },
	.{ .name = "ui", .run = cli.ui },
	.{ .name = "spawn-check", .run = cli.spawnCheck },
	.{ .name = "logout", .run = cli.logout },
	.{ .name = "caff", .run = cli.caffeine },
	.{ .name = "lock", .run = cli.lock },
	.{ .name = "still", .run = cli.still, .hint = " [path]" },
	.{ .name = "files", .run = cli.files, .hint = " rebuild" },
	.{ .name = "transition", .run = cli.transition, .hint = " check <file>" },
	.{ .name = "wallpaper", .run = cli.wallpaper, .hint = " grid [frames]" },
	.{ .name = "pointer", .run = pointerVerb },
	.{ .name = "fsd", .run = fsdVerb },
	.{ .name = "yudae-fsd", .run = fsdVerb },
	.{ .name = "files-index", .run = files.command },
};

const usage = blk: {
	var text: []const u8 = "";
	for (verbs) |verb| text = text ++ "|" ++ verb.name ++ verb.hint;
	break :blk text;
};

fn agentVerb(io: std.Io, _: []const []const u8) !void {
	return agent(io, allocator);
}

fn memVerb(io: std.Io, args: []const []const u8) !void {
	return memmod.run(io, args, cli.json_out);
}

fn pointerVerb(_: std.Io, args: []const []const u8) !void {
	return @import("providers/vms/sandbox.zig").pointerMain(allocator, args[2..]);
}

fn fsdVerb(io: std.Io, _: []const []const u8) !void {
	return fsd.run(io);
}

pub fn main() !void {
	const env = try environ.current(std.Io.Threaded.global_single_threaded.io(), allocator);
	var threaded: std.Io.Threaded = .init(allocator, .{ .environ = env, .async_limit = .nothing, .concurrent_limit = .nothing, .stack_size = 512 * 1024 });
	const io = threaded.io();

	const raw = try proc.args(io, allocator);
	var kept: std.ArrayList([]const u8) = .empty;
	for (raw, 0..) |arg, index| {
		if (index > 0 and std.mem.eql(u8, arg, "--json")) {
			cli.json_out = true;
			continue;
		}
		try kept.append(allocator, arg);
	}
	const args = if (kept.items.len > 1 and std.mem.eql(u8, kept.items[1], "bench")) raw else kept.items;

	const command = if (args.len > 1) args[1] else if (cli.json_out) "state" else "run";

	for (verbs) |verb| {
		if (std.mem.eql(u8, command, verb.name)) return verb.run(io, args);
	}

	if (!std.mem.eql(u8, command, "run")) {
		std.debug.print("usage: yudae [--json] [run{s}]\n", .{usage});
		return;
	}

	try run(io);
}

const Agent = struct {
	io: std.Io,
	session: []const u8,

	fn snapshot(ctx: *anyopaque, gpa: std.mem.Allocator) anyerror![]u8 {
		const self: *Agent = @ptrCast(@alignCast(ctx));
		return vsock.state(self.io, gpa, .{ .path = self.session }) catch gpa.dupe(u8, "{\"rev\":0,\"session\":false}");
	}
};

fn agent(io: std.Io, gpa: std.mem.Allocator) !void {
	const self = try gpa.create(Agent);
	self.* = .{ .io = io, .session = try proc.socketPath(io, gpa) };
	const server = try ipc.Ipc.initAgent(gpa, io, .{ .ctx = self, .snapshot = Agent.snapshot });
	try server.startVsock(vsock.port);
	std.debug.print("yudaemond agent on vsock {d}, session {s}\n", .{ vsock.port, self.session });
	sleep.forever();
}

fn beat(hub: *hubmod.Hub) void {
	while (true) {
		sleep.ms(15_000);
		hub.publish();
	}
}

fn run(io: std.Io) !void {
	const socket_path = try proc.socketPath(io, allocator);
	const lock_path = try std.fmt.allocPrint(allocator, "{s}.lock", .{socket_path});

	var guard = (try sock.Lock.take(lock_path)) orelse {
		std.debug.print("yudaemond already serves {s}\n", .{socket_path});
		return;
	};
	defer guard.release();

	const hub = try allocator.create(hubmod.Hub);
	hub.* = .{ .allocator = allocator, .io = io };

	const client = try allocator.create(http.Client);
	client.* = http.Client.init(allocator, io);

	const opencode_provider = try opencode.Opencode.create(allocator, io, hub, client);
	try hub.add(opencode_provider.provider());

	const codex_provider = try codex.Codex.create(allocator, io, hub, client);
	try hub.add(codex_provider.provider());

	const cursor_provider = try cursor.Cursor.create(allocator, io, hub);
	try hub.add(cursor_provider.provider());

	const daemon_provider = try daemon.Daemon.create(allocator, io, hub);
	try hub.add(daemon_provider.provider());

	const agent_name_provider = try agentname.AgentName.create(allocator, io, hub);
	try hub.add(agent_name_provider.provider());

	const notify_provider = try notifications.Notifications.create(allocator, io, hub);
	try hub.add(notify_provider.provider());
	opencode_provider.attach(notify_provider);

	const plugins_provider = try plugins.Plugins.create(allocator, io, hub, notify_provider);
	try hub.add(plugins_provider.provider());

	const workspaces_provider = try workspaces.Workspaces.create(allocator, io, hub);
	try hub.add(workspaces_provider.provider());

	const tray_provider = try tray.Tray.create(allocator, io, hub);
	try hub.add(tray_provider.provider());

	const github_provider = try github.Github.create(allocator, io, hub, client);
	try hub.add(github_provider.provider());

	const weather_provider = try weather.Weather.create(allocator, io, hub);
	try hub.add(weather_provider.provider());

	const system_provider = try system.System.create(allocator, io, hub, opencode_provider);
	system_provider.attachNotifications(notify_provider);
	try hub.add(system_provider.provider());

	const apps_provider = try apps.Apps.create(allocator, io, hub);
	try hub.add(apps_provider.provider());

	const screen_provider = try screen.Screen.create(allocator, io, hub);
	try hub.add(screen_provider.provider());

	const settings_provider = try settings.Settings.create(allocator, io, hub);
	try hub.add(settings_provider.provider());

	const config_settings = try config_provider.Config.create(allocator, io, hub);
	plugins_provider.attachConfig(config_settings);
	try hub.add(config_settings.provider());

	const network_provider = try network.Network.create(allocator, io, hub);
	weather_provider.attachNetwork(network_provider);
	try hub.add(network_provider.provider());

	const audio_provider = try audio.Audio.create(allocator, io, hub);
	try hub.add(audio_provider.provider());

	const wallpaper_provider = try wallpaper.Wallpaper.create(allocator, io, hub);
	try hub.add(wallpaper_provider.provider());
	const terminal_engine = try terminal.Terminal.create(allocator, io);
	terminal_engine.hub = hub;
	wallpaper_provider.terminal = terminal_engine;
	plugins_provider.reloaded = .{ .ctx = wallpaper_provider, .run = wallpaper.Wallpaper.reloadThunk };

	const ink_provider = try ink.Ink.create(allocator, io, hub);
	ink_provider.attach(wallpaper_provider);
	ink_provider.engine = terminal_engine;
	terminal_engine.onInk(.{ .ctx = ink_provider, .run = ink.Ink.sceneInk });
	const stills_store = try stills.Stills.create(allocator, io);
	ink_provider.stills = stills_store;
	wallpaper_provider.onRescan(.{ .ctx = ink_provider, .run = ink.Ink.rescanned });
	try hub.add(ink_provider.provider());

	const lockscreen_provider = try lockscreen.Lockscreen.create(allocator, io, hub);
	lockscreen_provider.wallpaper = wallpaper_provider;
	lockscreen_provider.stills = stills_store;
	lockscreen_provider.terminal = terminal_engine;
	terminal_engine.onSnapshot(.{ .ctx = lockscreen_provider, .run = lockscreen.Lockscreen.snapshotThunk });
	const refresh_lock: stills.Hook = .{ .ctx = lockscreen_provider, .run = lockscreen.Lockscreen.refreshThunk };
	ink_provider.changed = refresh_lock;
	stills_store.analysed = refresh_lock;
	config_settings.changed = refresh_lock;
	try hub.add(lockscreen_provider.provider());

	const bar_provider = try bar.Bar.create(allocator, io, hub);
	try hub.add(bar_provider.provider());


	const windows_provider = try windows.Windows.create(allocator, io, hub);
	try hub.add(windows_provider.provider());

	const supervisor_provider = try supervisor.Supervisor.create(allocator, io, hub);
	try hub.add(supervisor_provider.provider());

	const claude_provider = try claude.Claude.create(allocator, io, client);
	const subscriptions_provider = try subscriptions.Subscriptions.create(allocator, io, hub, opencode_provider, codex_provider, claude_provider);
	try hub.add(subscriptions_provider.provider());

	const icon_resolver = try iconsmod.Icons.create(allocator, io);
	const icons_provider = try icons.Icons.create(allocator, io, hub, icon_resolver);
	icons_provider.attach(apps_provider);
	try hub.add(icons_provider.provider());

	const launcher_provider = try launcher.Launcher.create(allocator, io, hub);
	try hub.add(launcher_provider.provider());

	const media_provider = try media.Media.create(allocator, io, hub);
	try hub.add(media_provider.provider());

	const calendar_provider = try calendar.Calendar.create(allocator, io, hub);
	try hub.add(calendar_provider.provider());

	const vms_provider = try vms.Vms.create(allocator, io, hub);
	vms_provider.attachOpencode(opencode_provider);
	try hub.add(vms_provider.provider());

	const disk_provider = try disk.Disk.create(allocator, io, hub);
	try hub.add(disk_provider.provider());


	const context = try allocator.create(Context);
	context.* = .{
		.allocator = allocator,
		.io = io,
		.hub = hub,
		.opencode = opencode_provider,
		.github = github_provider,
		.plugins = plugins_provider,
		.weather = weather_provider,
		.config = config_settings,
		.wallpaper = wallpaper_provider,
		.ink = ink_provider,
		.terminal = terminal_engine,
		.subscriptions = subscriptions_provider,
		.socket_path = socket_path,
	};

	std.debug.print("yudaemond listening on {s}\n", .{context.socket_path});

	hub.ipc = try ipc.Ipc.init(allocator, io, context.socket_path, .{
		.ctx = context,
		.hub = hub,
		.dismiss = dismissThunk,
		.refresh = refreshThunk,
		.command = commandThunk,
		.call = callThunk,
	});

	try hub.ipc.?.start();
	tiles.start(io, allocator) catch |err| std.debug.print("tiles: {s}\n", .{@errorName(err)});
	daemon_provider.markListening();
	try system_provider.start();
	try opencode_provider.start();
	try codex_provider.start();
	try claude_provider.start();
	const activity_provider = try activity.Activity.create(allocator, io, opencode_provider);
	try activity_provider.start();
	try cursor_provider.start();
	try github_provider.start();
	try tray_provider.start();
	try workspaces_provider.start();
	try notify_provider.start();
	try plugins_provider.start();
	try weather_provider.start();
	try apps_provider.start();
	try screen_provider.start();
	try settings_provider.start();
	try config_settings.start();
	try network_provider.start();
	try audio_provider.start();
	try wallpaper_provider.start();
	try ink_provider.start();
	terminal_engine.band_px.store(ink_provider.band, .monotonic);
	terminal_engine.start() catch |err| std.debug.print("grid: {s}\n", .{@errorName(err)});
	if (wallpaper_provider.activePlugin(allocator)) |id| {
		ink_provider.scene(true);
		ink_provider.sceneStill(id);
		terminal_engine.apply(id);
	}
	try lockscreen_provider.start();
	try bar_provider.start();
	try launcher_provider.start(.{ .apps = apps_provider, .system = system_provider, .windows = windows_provider, .vms = vms_provider, .wallpaper = wallpaper_provider, .plugins = plugins_provider });
	try icons_provider.start();
	try media_provider.start();
	try subscriptions_provider.start();
	try supervisor_provider.start();
	try windows_provider.start();

	hub.publish();

	const heartbeat = try std.Thread.spawn(.{}, beat, .{hub});
	heartbeat.detach();

	sleep.forever();
}
