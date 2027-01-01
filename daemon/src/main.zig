const std = @import("std");
const hubmod = @import("core/hub.zig");
const version = @import("version");

pub const std_options: std.Options = .{ .signal_stack_size = null };
const catalog = @import("core/catalog.zig");
const ipc = @import("core/ipc.zig");
const proc = @import("lib/sys/proc.zig");
const sock = @import("lib/sys/sock.zig");
const hook = @import("lib/sys/hook.zig");
const http = @import("lib/net/http.zig");
const opencode = @import("providers/agents/opencode.zig");
const codex = @import("providers/agents/codex.zig");
const claude = @import("providers/agents/claude.zig");
const activity = @import("providers/agents/activity.zig");
const cursor = @import("providers/agents/cursor.zig");
const daemon = @import("providers/system/daemon.zig");
const github = @import("providers/github/github.zig");
const tailscale = @import("providers/tailscale/tailscale.zig");
const agentname = @import("providers/agents/agentname.zig");
const workspaces = @import("providers/desktop/workspaces.zig");
const tray = @import("providers/desktop/tray.zig");
const notifications = @import("providers/desktop/notifications.zig");
const plugins = @import("providers/plugins/plugins.zig");
const weather = @import("providers/weather/weather.zig");
const system = @import("providers/system/system.zig");
const apps = @import("providers/desktop/apps.zig");
const screen = @import("providers/desktop/screen.zig");
const screenshot = @import("providers/screenshot/screenshot.zig");
const settings = @import("providers/settings/settings.zig");
const settings_service = @import("services/settings.zig");
const config_provider = @import("providers/settings/config.zig");
const network = @import("providers/network/network.zig");
const audio = @import("providers/system/audio.zig");
const wallpaper = @import("providers/wallpaper/wallpaper.zig");
const ink = @import("providers/wallpaper/ink.zig");
const stills = @import("providers/wallpaper/stills.zig");
const lockscreen = @import("providers/wallpaper/lockscreen.zig");
const bar = @import("providers/desktop/bar.zig");
const launcher = @import("providers/launcher/launcher.zig");
const features = @import("providers/features/features.zig");
const icons = @import("providers/desktop/icons.zig");
const subscriptions = @import("providers/agents/subscriptions.zig");
const windows = @import("providers/desktop/windows.zig");
const media = @import("providers/desktop/media.zig");
const calendar = @import("providers/desktop/calendar.zig");
const vms = @import("providers/vms/vms.zig");
const fsd = @import("providers/disk/fsd.zig");
const files = @import("lib/fs/build.zig");
const disk = @import("providers/disk/disk.zig");
const iconsmod = @import("lib/desktop/icons.zig");
const cli = @import("cli/cli.zig");
const bench_disk = @import("bench/disk.zig");
const bench_files = @import("bench/files.zig");
const memmod = @import("tools/mem.zig");
const tiles = @import("providers/wallpaper/tiles.zig");
const terminal = @import("engines/terminal/engine.zig");
const lupa = @import("providers/lupa/lupa.zig");
const schedule = @import("services/schedule.zig");
const loopmod = @import("services/loop.zig");
const pathsmod = @import("lib/sys/paths.zig");
const actions = @import("providers/system/actions.zig");
const host_input = @import("providers/system/input.zig");
const remote = @import("providers/remote/remote.zig");
const speech = @import("providers/speech/speech.zig");
const speech_service = @import("services/speech.zig");
const hypr = @import("lib/desktop/hypr.zig");
const memory = @import("providers/system/memory.zig");
const file_ops = @import("providers/files/files.zig");
const action_queue = @import("services/actions.zig");
const Target = @import("lib/target.zig").Target;
const json = @import("lib/text/json.zig");
const fmt = @import("lib/text/fmt.zig");
const sleep = @import("lib/sys/sleep.zig");
const vsock = @import("providers/vms/vsock.zig");
const environ = @import("lib/sys/environ.zig");
const exec = @import("lib/sys/exec.zig");

pub const allocator = std.heap.c_allocator;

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
	control: wallpaper.Control,
	vms: *vms.Vms,
	lockscreen: *lockscreen.Lockscreen,
	windows: *windows.Windows,
	screen: *screen.Screen,
	actions: *actions.Actions = undefined,
	boot: u64,
	socket_path: []const u8,
};

fn desktopChanged(ctx: *anyopaque, pending: workspaces.Changes) void {
	const context: *Context = @ptrCast(@alignCast(ctx));
	if (pending.windows) context.windows.refresh();
	if (pending.monitors) context.screen.refreshMonitors();
	if (pending.style) context.screen.refreshStyle();
}

fn dismissThunk(ctx: *anyopaque, id: []const u8) void {
	const context: *Context = @ptrCast(@alignCast(ctx));
	context.hub.noteWork();
	context.opencode.dismiss(id);
}

fn commandThunk(ctx: *anyopaque, value: json.Value) void {
	const context: *Context = @ptrCast(@alignCast(ctx));
	context.hub.noteWork();

	if (json.field(value, "wallpaper")) |wp_cmd| {
		catalog.dispatchCommand(wallpaper.Control, &context.control, wallpaper.Control.commands, wp_cmd);
		return;
	}

	if (json.field(value, "launcher")) |launcher_cmd| {
		for ([_][]const u8{ "activate", "pick" }) |name| if (context.control.activateAppearance(json.textAt(launcher_cmd, name))) return;
	}

	context.hub.command(value);
}

fn callThunk(ctx: *anyopaque, target: []const u8, method: []const u8, args: json.Value, alloc: std.mem.Allocator) anyerror![]u8 {
	const context: *Context = @ptrCast(@alignCast(ctx));
	context.hub.noteWork();

	if (std.mem.eql(u8, target, "state") or std.mem.eql(u8, target, "ui")) return context.hub.syncSnapshot(alloc);
	if (std.mem.eql(u8, target, "wallpaper") and catalog.hasCall(wallpaper.Control.calls, method)) return catalog.dispatchCall(wallpaper.Control, &context.control, wallpaper.Control.calls, method, args, alloc);
	if (try context.hub.call(target, method, args, alloc)) |reply| return reply;

	commandThunk(ctx, try hubmod.Hub.asCommand(target, method, args, alloc));

	return alloc.dupe(u8, "{}");
}

fn targetOf(ctx: *anyopaque, provider: []const u8, method: []const u8, args: json.Value) Target {
	const context: *Context = @ptrCast(@alignCast(ctx));
	const name = json.textAt(args, "name");
	if (std.mem.eql(u8, provider, "input")) return .{ .window = json.textAt(args, "window") };
	if (!std.mem.eql(u8, provider, "vms") or name.len == 0) return .{ .window = if (std.mem.eql(u8, provider, "windows") and std.mem.eql(u8, method, "focus")) json.textAt(args, "focus") else "" };
	if (std.mem.eql(u8, method, "create") or std.mem.eql(u8, method, "fork")) return .{};
	const sandboxed = if (context.vms.identity(name)) |known| known.sandbox else false;
	return .{ .kind = if (sandboxed) .sandbox else .vm, .name = name };
}

fn targetState(ctx: *anyopaque, target: Target) action_queue.State {
	const context: *Context = @ptrCast(@alignCast(ctx));
	var hash = std.hash.Wyhash.init(context.boot);
	if (target.kind == .host) {
		hash.update(std.mem.asBytes(&context.lockscreen.switches.load(.monotonic)));
		return .{
			.generation = hash.final() >> 16,
			.locked = context.lockscreen.locked.load(.monotonic) or hypr.locked(context.lockscreen.io, allocator),
			.present = target.window.len == 0 or context.windows.has(target.window),
		};
	}
	const known = context.vms.identity(target.name) orelse return .{ .present = false };
	hash.update(std.mem.asBytes(&known.epoch));
	return .{ .generation = hash.final() >> 16, .human = known.human };
}

const Acting = struct { ctx: *anyopaque, target: []const u8, method: []const u8, args: json.Value };

fn actRun(ctx: *anyopaque, alloc: std.mem.Allocator) anyerror![]u8 {
	const acting: *Acting = @ptrCast(@alignCast(ctx));
	return callThunk(acting.ctx, acting.target, acting.method, acting.args, alloc);
}

fn actThunk(ctx: *anyopaque, target: []const u8, method: []const u8, args: json.Value, op: json.Value, alloc: std.mem.Allocator) anyerror![]u8 {
	const context: *Context = @ptrCast(@alignCast(ctx));
	var acting: Acting = .{ .ctx = ctx, .target = target, .method = method, .args = args };
	return context.actions.act(target, method, args, op, alloc, .{ .ctx = &acting, .run = actRun });
}

fn wallpaperActive(ctx: *anyopaque, alloc: std.mem.Allocator) ?[]u8 {
	const source: *wallpaper.Wallpaper = @ptrCast(@alignCast(ctx));
	return source.activePath(alloc);
}

fn wallpaperList(ctx: *anyopaque, alloc: std.mem.Allocator) anyerror![][]const u8 {
	const source: *wallpaper.Wallpaper = @ptrCast(@alignCast(ctx));
	return source.paths(alloc);
}

fn stillsGet(ctx: *anyopaque, path: []const u8) ink.Rest {
	const store: *stills.Stills = @ptrCast(@alignCast(ctx));
	const entry = store.get(path);
	return .{ .still = entry.still(), .settle_ms = entry.settle_ms, .curve = entry.curve };
}

fn stillsActive(ctx: *anyopaque, path: []const u8) void {
	const store: *stills.Stills = @ptrCast(@alignCast(ctx));
	store.setActive(path);
}

fn stillsRest(ctx: *anyopaque, path: []const u8, seconds: f64) void {
	const store: *stills.Stills = @ptrCast(@alignCast(ctx));
	store.setRest(path, seconds);
}

fn stillsScan(ctx: *anyopaque, paths: []const []const u8) void {
	const store: *stills.Stills = @ptrCast(@alignCast(ctx));
	store.scan(paths);
}

fn opencodeWorking(ctx: *anyopaque) bool {
	const source: *opencode.Opencode = @ptrCast(@alignCast(ctx));
	return std.mem.eql(u8, source.faceState(), "working");
}

fn harnessFace(ctx: *anyopaque) []const u8 {
	const source: *opencode.Opencode = @ptrCast(@alignCast(ctx));
	return source.faceState();
}

fn opencodeTitle(ctx: *anyopaque, alloc: std.mem.Allocator, session: []const u8) anyerror![]u8 {
	const source: *opencode.Opencode = @ptrCast(@alignCast(ctx));
	return source.sessionTitle(alloc, session);
}

fn launcherApps(ctx: *anyopaque, arena: std.mem.Allocator) anyerror![]const launcher.Launcher.App {
	const source: *apps.Apps = @ptrCast(@alignCast(ctx));
	var out: std.ArrayListUnmanaged(launcher.Launcher.App) = .empty;
	const state = struct {
		arena: std.mem.Allocator,
		out: *std.ArrayListUnmanaged(launcher.Launcher.App),

		fn run(self: @This(), entries: []const apps.Entry) void {
			for (entries) |entry| self.out.append(self.arena, .{
				.id = self.arena.dupe(u8, entry.id) catch continue,
				.name = self.arena.dupe(u8, entry.name) catch continue,
				.command = self.arena.dupe(u8, entry.command) catch continue,
			}) catch continue;
		}
	};
	source.view(state{ .arena = arena, .out = &out }, state.run);
	return out.items;
}

fn launcherLaunch(ctx: *anyopaque, id: []const u8) void {
	const source: *windows.Windows = @ptrCast(@alignCast(ctx));
	source.launch(id);
}

fn launcherFocus(ctx: *anyopaque, address: []const u8) void {
	const source: *windows.Windows = @ptrCast(@alignCast(ctx));
	source.focus(address);
}

fn launcherProcs(ctx: *anyopaque, arena: std.mem.Allocator) anyerror![]const launcher.Launcher.Proc {
	const source: *system.System = @ptrCast(@alignCast(ctx));
	const all = try source.allRows(arena);
	const out = try arena.alloc(launcher.Launcher.Proc, all.len);
	for (all, out) |*entry, *proc_row| proc_row.* = .{ .pid = entry.pid, .name = entry.getName(), .cpu = entry.cpu, .rss_kb = entry.rss_kb };
	return out;
}

fn launcherHush(ctx: *anyopaque) void {
	const source: *speech.Speech = @ptrCast(@alignCast(ctx));
	source.hushLauncher();
}

fn launcherAwake(ctx: *anyopaque) bool {
	const source: *system.System = @ptrCast(@alignCast(ctx));
	return source.awakeOn();
}

fn launcherKeep(ctx: *anyopaque, keep: launcher.Launcher.Keep) void {
	const source: *system.System = @ptrCast(@alignCast(ctx));
	switch (keep) {
		.on => source.setKeepAwake("on"),
		.off => source.setKeepAwake("off"),
		.span => |seconds| source.keepAwakeFor(seconds),
	}
}

fn launcherPictures(ctx: *anyopaque, arena: std.mem.Allocator) anyerror!launcher.Launcher.Pictures {
	const source: *wallpaper.Wallpaper = @ptrCast(@alignCast(ctx));
	const list = try source.listing(arena);
	const images = try arena.alloc(launcher.Launcher.Picture, list.list.len);
	for (list.list, images) |entry, *row| row.* = .{ .id = entry.path, .name = entry.name, .thumb = entry.thumb };
	const live = try arena.alloc(launcher.Launcher.Picture, list.plugins.len);
	for (list.plugins, live) |entry, *row| row.* = .{ .id = entry.value, .name = entry.title, .thumb = entry.preview };
	return .{ .active = list.active, .images = images, .live = live };
}

fn launcherThemes(ctx: *anyopaque, arena: std.mem.Allocator) anyerror![]const launcher.Launcher.Theme {
	const source: *plugins.Plugins = @ptrCast(@alignCast(ctx));
	const list = try source.themeRows(arena);
	const out = try arena.alloc(launcher.Launcher.Theme, list.len);
	for (list, out) |theme, *row| row.* = .{ .id = theme.id, .active = theme.active, .surface = theme.surface, .foreground = theme.foreground, .accents = theme.accents, .cover = theme.cover };
	return out;
}

fn launcherFeatures(ctx: *anyopaque, arena: std.mem.Allocator) anyerror![]const launcher.Launcher.Feature {
	const source: *features.Features = @ptrCast(@alignCast(ctx));
	const list = try source.rows(arena);
	const out = try arena.alloc(launcher.Launcher.Feature, list.len);
	for (list, out) |entry, *row| row.* = .{ .key = entry.key, .title = entry.title, .detail = entry.detail, .on = entry.on };
	return out;
}

fn launcherFeature(ctx: *anyopaque, key: []const u8) void {
	const source: *features.Features = @ptrCast(@alignCast(ctx));
	if (key.len > 0) source.pick(key) else source.apply();
}

fn launcherLookAgain(ctx: *anyopaque) void {
	const source: *features.Features = @ptrCast(@alignCast(ctx));
	source.refresh();
}

fn notifyPost(ctx: *anyopaque, app: []const u8, summary: []const u8, body: []const u8, timeout: i32) void {
	const notes: *notifications.Notifications = @ptrCast(@alignCast(ctx));
	notes.post(app, summary, body, timeout);
}

fn notifyPostKind(ctx: *anyopaque, kind: []const u8, app: []const u8, summary: []const u8, body: []const u8, timeout: i32) void {
	const notes: *notifications.Notifications = @ptrCast(@alignCast(ctx));
	notes.postKind(kind, app, summary, body, timeout);
}

fn shotNote(ctx: *anyopaque, image: []const u8, body: []const u8, ms: i32, click: hook.Hook) void {
	const notes: *notifications.Notifications = @ptrCast(@alignCast(ctx));
	notes.postAction("Screenshot", "Screenshot taken", body, image, ms, "Open", click);
}

fn remoteNote(ctx: *anyopaque, summary: []const u8, body: []const u8, label: []const u8, click: hook.Hook) void {
	const notes: *notifications.Notifications = @ptrCast(@alignCast(ctx));
	notes.postAction("Dome", summary, body, "", 0, label, click);
}

fn remoteProbe(ctx: *anyopaque, a: std.mem.Allocator) anyerror!@import("providers/remote/alerts.zig").Reading {
	const source: *system.System = @ptrCast(@alignCast(ctx));
	return source.resources.glance(source.io, a);
}

const RemoteGuard = struct { lockscreen: *lockscreen.Lockscreen, system: *system.System };

fn remoteLock(ctx: *anyopaque) void {
	const source: *RemoteGuard = @ptrCast(@alignCast(ctx));
	source.lockscreen.lock();
}

fn remoteLeave(ctx: *anyopaque) void {
	const source: *RemoteGuard = @ptrCast(@alignCast(ctx));
	source.system.logout();
}

fn remoteBrace(ctx: *anyopaque, on: bool) void {
	const source: *RemoteGuard = @ptrCast(@alignCast(ctx));
	source.lockscreen.brace(on);
}

fn remoteWanted(ctx: *anyopaque) bool {
	const source: *remote.Remote = @ptrCast(@alignCast(ctx));
	return source.wanted();
}

fn networkOnline(ctx: *anyopaque) bool {
	const net: *network.Network = @ptrCast(@alignCast(ctx));
	return net.online();
}

fn idleThunk(ctx: *anyopaque) void {
	const source: *launcher.Launcher = @ptrCast(@alignCast(ctx));
	source.dropFileCaches();
}

fn refreshThunk(ctx: *anyopaque) void {
	const context: *Context = @ptrCast(@alignCast(ctx));
	context.hub.noteWork();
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
	.{ .name = "bench", .run = cli.bench, .hint = " [disk|files|wallpaper]" },
	.{ .name = "mem", .run = memVerb, .hint = " [check|leak|blame|cpu]" },
	.{ .name = "parity", .run = @import("tools/parity.zig").run },
	.{ .name = "call", .run = cli.call },
	.{ .name = "plugin", .run = cli.plugin },
	.{ .name = "vm", .run = cli.virtualMachines },
	.{ .name = "open", .run = cli.open },
	.{ .name = "disk", .run = cli.disk },
	.{ .name = "settings", .run = cli.settings },
	.{ .name = "bar", .run = cli.settings },
	.{ .name = "ui", .run = cli.ui },
	.{ .name = "spawn-check", .run = cli.spawnCheck },
	.{ .name = "logout", .run = cli.logout },
	.{ .name = "caff", .run = cli.caffeine },
	.{ .name = "remote", .run = cli.remote, .hint = " on|off|status|link|devices|rights|remove" },
	.{ .name = "lock", .run = cli.lock },
	.{ .name = "shot", .run = cli.shot, .hint = " full|region|ocr" },
	.{ .name = "still", .run = cli.still, .hint = " [path]" },
	.{ .name = "files", .run = cli.files, .hint = " rebuild" },
	.{ .name = "wallpaper", .run = cli.wallpaper, .hint = " grid [frames]" },
	.{ .name = "input", .run = inputVerb },
	.{ .name = "screen", .run = screenVerb },
	.{ .name = "spare", .run = spareVerb },
	.{ .name = "hands", .run = handsVerb },
	.{ .name = "shell", .run = shellVerb },
	.{ .name = "sound", .run = soundVerb },
	.{ .name = "clip", .run = clipVerb },
	.{ .name = "fsd", .run = fsdVerb },
	.{ .name = "yudae-fsd", .run = fsdVerb },
	.{ .name = "seat", .run = seatVerb },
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

fn inputVerb(io: std.Io, args: []const []const u8) !void {
	return @import("services/input.zig").main(io, allocator, args[2..]);
}

fn soundVerb(io: std.Io, args: []const []const u8) !void {
	_ = io;
	_ = args;
	return @import("engines/screen/sound.zig").main();
}

fn clipVerb(io: std.Io, args: []const []const u8) !void {
	_ = args;
	return @import("engines/screen/clip.zig").main(io, allocator);
}

fn shellVerb(io: std.Io, args: []const []const u8) !void {
	return @import("engines/terminal/shell.zig").main(io, allocator, args[2..]);
}

fn handsVerb(io: std.Io, args: []const []const u8) !void {
	if (try @import("providers/remote/greeter.zig").stands(io, allocator, "hands", args[2..])) return;
	return @import("engines/screen/hands.zig").main(io, allocator, args[2..]);
}

fn screenVerb(io: std.Io, args: []const []const u8) !void {
	if (try @import("providers/remote/greeter.zig").stands(io, allocator, "screen", args[2..])) return;
	return @import("engines/screen/screen.zig").main(io, allocator, args[2..]);
}

fn spareVerb(io: std.Io, _: []const []const u8) !void {
	return @import("services/stage.zig").command(io, allocator);
}

fn fsdVerb(io: std.Io, _: []const []const u8) !void {
	return fsd.run(io);
}

fn seatVerb(io: std.Io, _: []const []const u8) !void {
	return @import("providers/remote/seat.zig").run(io);
}

fn wallpaperLookup(io: std.Io, arena: std.mem.Allocator, id: []const u8) ?terminal.Wallpaper {
	const found = plugins.wallpaper(io, arena, id) orelse return null;
	return .{ .id = found.id, .dir = found.dir, .command = found.command, .atlas = found.atlas, .title = found.title, .ink = found.ink, .preview = found.preview, .settle_ms = found.settle_ms, .ease_ms = found.ease_ms, .curve = found.curve };
}

pub fn main() !void {
	cli.benches = &.{
		.{ .name = "disk", .run = bench_disk.run },
		.{ .name = "files", .run = bench_files.run },
	};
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

	if (std.mem.eql(u8, command, "--version")) {
		var out: [128]u8 = undefined;
		var writer = std.Io.File.stdout().writer(io, &out);
		try writer.interface.print("yudaemond {s}\n", .{version.value});
		try writer.interface.flush();
		return;
	}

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

fn vmKey(io: std.Io, gpa: std.mem.Allocator) ![]const u8 {
	const dir = std.c.getenv("CREDENTIALS_DIRECTORY") orelse return "";
	const path = try std.fs.path.join(gpa, &.{ std.mem.span(dir), vsock.key_name });
	if (!proc.exists(io, path)) return "";
	return proc.readFile(io, gpa, path);
}

fn agent(io: std.Io, gpa: std.mem.Allocator) !void {
	const self = try gpa.create(Agent);
	self.* = .{ .io = io, .session = try proc.socketPath(io, gpa) };
	const server = try ipc.Ipc.initAgent(gpa, io, .{ .ctx = self, .snapshot = Agent.snapshot }, try vmKey(io, gpa));
	try server.startVsock(vsock.port);
	std.debug.print("yudaemond agent on vsock {d}, session {s}\n", .{ vsock.port, self.session });
	sleep.forever();
}

const Beat = struct {
	hub: *hubmod.Hub,

	fn step(self: *Beat) loopmod.Next {
		self.hub.publish();
		_ = self.hub.trimIfIdle();
		return .ok;
	}
};

fn beat(hub: *hubmod.Hub) void {
	var loop: loopmod.Loop = .{ .interval_ms = 15_000 };
	var runner: Beat = .{ .hub = hub };
	loop.run(Beat, &runner, Beat.step);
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

	const lupa_provider = try lupa.Lupa.create(allocator, io, hub);
	try hub.add(lupa_provider.provider());

	const daemon_provider = try daemon.Daemon.create(allocator, io, hub);
	try hub.add(daemon_provider.provider());

	const agent_name_provider = try agentname.AgentName.create(allocator, io, hub);
	try hub.add(agent_name_provider.provider());

	const notify_provider = try notifications.Notifications.create(allocator, io, hub);
	try hub.add(notify_provider.provider());
	opencode_provider.attach(.{ .ctx = notify_provider, .run = notifyPost });

	const plugins_provider = try plugins.Plugins.create(allocator, io, hub, .{ .ctx = notify_provider, .run = notifyPost });
	try hub.add(plugins_provider.provider());

	const workspaces_provider = try workspaces.Workspaces.create(allocator, io, hub);
	try hub.add(workspaces_provider.provider());

	const icon_resolver = try iconsmod.Icons.create(allocator, io);
	const tray_provider = try tray.Tray.create(allocator, io, hub, icon_resolver);
	try hub.add(tray_provider.provider());

	const github_provider = try github.Github.create(allocator, io, hub, client);
	try hub.add(github_provider.provider());

	const tailscale_provider = try tailscale.Tailscale.create(allocator, io, hub, client);
	try hub.add(tailscale_provider.provider());

	const weather_provider = try weather.Weather.create(allocator, io, hub);
	try hub.add(weather_provider.provider());

	const system_provider = try system.System.create(allocator, io, hub, .{ .ctx = opencode_provider, .run = opencodeWorking });
	system_provider.resolver = icon_resolver;
	notify_provider.resolver = icon_resolver;
	system_provider.attachNotifications(.{ .ctx = notify_provider, .run = notifyPost });
	try hub.add(system_provider.provider());

	const apps_provider = try apps.Apps.create(allocator, io, hub);
	try hub.add(apps_provider.provider());

	const screen_provider = try screen.Screen.create(allocator, io, hub);
	try hub.add(screen_provider.provider());

	const screenshot_provider = try screenshot.Screenshot.create(allocator, io, hub);
	try hub.add(screenshot_provider.provider());
	screenshot_provider.attachNotes(.{ .ctx = notify_provider, .show = shotNote });
	settings_service.onChange(.{ .ctx = screenshot_provider, .run = screenshot.Screenshot.reloadThunk });

	const settings_provider = try settings.Settings.create(allocator, io, hub);
	try hub.add(settings_provider.provider());

	const config_settings = try config_provider.Config.create(allocator, io, hub);
	plugins_provider.attachConfig(.{ .ctx = config_settings, .run = config_provider.Config.reloadThunk });
	try hub.add(config_settings.provider());

	const network_provider = try network.Network.create(allocator, io, hub);
	weather_provider.attachNetwork(.{ .ctx = network_provider, .online = networkOnline });
	try hub.add(network_provider.provider());

	const audio_provider = try audio.Audio.create(allocator, io, hub, icon_resolver);
	try hub.add(audio_provider.provider());

	const wallpaper_provider = try wallpaper.Wallpaper.create(allocator, io, hub);
	try hub.add(wallpaper_provider.provider());
	terminal.plugins = .{ .find = wallpaperLookup, .atlases = &plugins.atlases };
	const terminal_engine = try terminal.Terminal.create(allocator, io);
	terminal_engine.hub = hub;
	wallpaper_provider.terminal = terminal_engine;
	wallpaper_provider.finder = plugins.wallpapers;
	plugins_provider.reloaded = .{ .ctx = wallpaper_provider, .run = wallpaper.Wallpaper.reloadThunk };

	const ink_provider = try ink.Ink.create(allocator, io, hub);
	ink_provider.attach(.{ .ctx = wallpaper_provider, .active = wallpaperActive, .list = wallpaperList, .still_path = wallpaper.stillPath });
	ink_provider.engine = terminal_engine;
	terminal_engine.onInk(.{ .ctx = ink_provider, .run = ink.Ink.sceneInk });
	const stills_store = try stills.Stills.create(allocator, io);
	ink_provider.stills = .{ .ctx = stills_store, .get = stillsGet, .set_active = stillsActive, .set_rest = stillsRest, .scan = stillsScan };
	wallpaper_provider.onRescan(.{ .ctx = ink_provider, .run = ink.Ink.rescanned });
	try hub.add(ink_provider.provider());

	const lockscreen_provider = try lockscreen.Lockscreen.create(allocator, io, hub);
	lockscreen_provider.wallpaper = wallpaper_provider;
	lockscreen_provider.stills = stills_store;
	lockscreen_provider.terminal = terminal_engine;
	lockscreen_provider.awake = .{ .ctx = system_provider, .wanted = system.System.awakeThunk };
	terminal_engine.onSnapshot(.{ .ctx = lockscreen_provider, .run = lockscreen.Lockscreen.snapshotThunk });
	const refresh_lock: stills.Hook = .{ .ctx = lockscreen_provider, .run = lockscreen.Lockscreen.refreshThunk };
	ink_provider.changed = .{ .ctx = refresh_lock.ctx, .run = refresh_lock.run };
	stills_store.analysed = refresh_lock;
	stills_store.followed = .{ .ctx = ink_provider, .run = ink.Ink.restill };
	config_settings.changed = .{ .ctx = refresh_lock.ctx, .run = refresh_lock.run };
	try hub.add(lockscreen_provider.provider());

	const bar_provider = try bar.Bar.create(allocator, io, hub);
	try hub.add(bar_provider.provider());

	const windows_provider = try windows.Windows.create(allocator, io, hub);
	windows_provider.icons = icon_resolver;
	apps_provider.onLaunch(.{ .ctx = windows_provider, .run = launcherLaunch });
	try hub.add(windows_provider.provider());

	const claude_provider = try claude.Claude.create(allocator, io, client);
	const subscriptions_provider = try subscriptions.Subscriptions.create(allocator, io, hub, opencode_provider, codex_provider, claude_provider);
	try hub.add(subscriptions_provider.provider());

	const icons_provider = try icons.Icons.create(allocator, io, hub, icon_resolver);
	icons_provider.attach(apps_provider);
	try hub.add(icons_provider.provider());

	const launcher_provider = try launcher.Launcher.create(allocator, io, hub);
	try hub.add(launcher_provider.provider());
	const features_provider = try features.Features.create(allocator, io, hub);
	try hub.add(features_provider.provider());
	features_provider.notify = .{ .ctx = notify_provider, .post = notifyPost };
	hub.idle = .{ .ctx = launcher_provider, .run = idleThunk };

	const media_provider = try media.Media.create(allocator, io, hub);
	media_provider.http = client;
	try hub.add(media_provider.provider());

	const calendar_provider = try calendar.Calendar.create(allocator, io, hub);
	try hub.add(calendar_provider.provider());

	const vms_provider = try vms.Vms.create(allocator, io, hub);
	vms_provider.attachNotifications(.{ .ctx = notify_provider, .run = notifyPostKind });
	vms_provider.attachTitles(.{ .ctx = opencode_provider, .run = opencodeTitle });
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
		.control = .{
			.allocator = allocator,
			.io = io,
			.wallpaper = wallpaper_provider,
			.plugins = plugins_provider,
			.config = config_settings,
			.ink = ink_provider,
			.terminal = terminal_engine,
		},
		.vms = vms_provider,
		.lockscreen = lockscreen_provider,
		.windows = windows_provider,
		.screen = screen_provider,
		.boot = @intCast(fmt.nowMs(io)),
		.socket_path = socket_path,
	};
	context.actions = try actions.Actions.create(allocator, io, hub, .{ .ctx = context, .state = targetState }, .{ .ctx = context, .of = targetOf });
	try hub.add(context.actions.provider());

	const input_provider = try host_input.Input.create(allocator, io, hub, windows_provider, &lockscreen_provider.locked);
	try hub.add(input_provider.provider());
	context.actions.halt = .{ .ctx = input_provider, .run = host_input.Input.halt };
	lupa_provider.hands = input_provider;
	input_provider.held = .{ .ctx = lupa_provider, .run = lupa.Lupa.repaint };
	lupa_provider.harness = .{ .ctx = opencode_provider, .run = harnessFace };
	lupa_provider.save = .{ .ctx = config_settings, .run = config_provider.Config.save };
	settings_service.onChange(.{ .ctx = lupa_provider, .run = lupa.Lupa.relook });
	const remote_provider = try remote.Remote.create(allocator, io, hub);
	remote_provider.save = lupa_provider.save;
	remote_provider.notes = .{ .ctx = notify_provider, .show = remoteNote };
	remote_provider.probe = .{ .ctx = system_provider, .read = remoteProbe };
	lockscreen_provider.reachable = .{ .ctx = remote_provider, .wanted = remoteWanted };
	const remote_guard = try allocator.create(RemoteGuard);
	remote_guard.* = .{ .lockscreen = lockscreen_provider, .system = system_provider };
	remote_provider.guard = .{ .ctx = remote_guard, .lock = remoteLock, .brace = remoteBrace, .leave = remoteLeave };
	remote_provider.stands = true;
	lockscreen_provider.on_unlock = .{ .ctx = remote_provider, .run = remote.Remote.unlocked };
	settings_service.onChange(.{ .ctx = remote_provider, .run = remote.Remote.changed });
	try hub.add(remote_provider.provider());
	const ears = try allocator.create(speech_service.Speech);
	ears.* = .{ .allocator = allocator, .io = io };
	try ears.start();
	const speech_provider = try speech.Speech.create(allocator, io, hub, ears, audio_provider, input_provider, launcher_provider);
	try hub.add(speech_provider.provider());
	lupa_provider.speech = ears;
	lupa_provider.locked = &lockscreen_provider.locked;
	const memory_provider = try memory.Memory.create(allocator, io);
	try hub.add(memory_provider.provider());
	try memory_provider.start();
	lupa_provider.store = memory_provider.store;
	const files_provider = try file_ops.Files.create(allocator, io, memory_provider.store);
	try hub.add(files_provider.provider());
	disk_provider.files = files_provider;
	files_provider.launcher = launcher_provider;
	apps_provider.files = files_provider;
	apps_provider.windows = windows_provider;
	context.actions.allowed = .{ .ctx = lupa_provider, .run = lupa.Lupa.rejoin };
	lupa_provider.cancel = .{ .ctx = context.actions, .run = actions.Actions.cancel };
	const jobs = try allocator.create(schedule.Schedule);
	jobs.* = .{ .allocator = allocator, .io = io, .path = pathsmod.stateFile(io, allocator, "lupa/jobs.json"), .fire = .{ .ctx = lupa_provider, .run = lupa.Lupa.begin } };
	if (jobs.load()) {
		lupa_provider.jobs = jobs;
		try jobs.start();
	} else |err| std.debug.print("lupa: the planned jobs could not be read: {s}\n", .{@errorName(err)});
	lockscreen_provider.on_lock = .{ .ctx = lupa_provider, .run = lupa.Lupa.interrupt };

	std.debug.print("yudaemond listening on {s}\n", .{context.socket_path});

	hub.ipc = try ipc.Ipc.init(allocator, io, context.socket_path, .{
		.ctx = context,
		.snapshots = hub.snapshots(),
		.dismiss = dismissThunk,
		.refresh = refreshThunk,
		.command = commandThunk,
		.call = callThunk,
		.act = actThunk,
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
	try tailscale_provider.start();
	try tray_provider.start();
	try workspaces_provider.start(.{ .ctx = context, .run = desktopChanged });
	try notify_provider.start();
	try plugins_provider.start();
	try weather_provider.start();
	try apps_provider.start();
	try screenshot_provider.start();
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
	try launcher_provider.start(.{
		.apps = .{ .ctx = apps_provider, .run = launcherApps },
		.launch = .{ .ctx = windows_provider, .run = launcherLaunch },
		.focus = .{ .ctx = windows_provider, .run = launcherFocus },
		.procs = .{ .ctx = system_provider, .run = launcherProcs },
		.awake = .{ .ctx = system_provider, .run = launcherAwake },
		.icons = icon_resolver,
		.hush = .{ .ctx = speech_provider, .run = launcherHush },
		.keep = .{ .ctx = system_provider, .run = launcherKeep },
		.pictures = .{ .ctx = wallpaper_provider, .run = launcherPictures },
		.themes = .{ .ctx = plugins_provider, .run = launcherThemes },
		.features = .{ .ctx = features_provider, .run = launcherFeatures },
		.feature = .{ .ctx = features_provider, .run = launcherFeature },
		.look_again = .{ .ctx = features_provider, .run = launcherLookAgain },
	});
	try features_provider.start();
	try icons_provider.start();
	try media_provider.start();
	try subscriptions_provider.start();
	try remote_provider.start();

	hub.publish();
	hub.noteWork();

	const heartbeat = try std.Thread.spawn(.{}, beat, .{hub});
	heartbeat.detach();

	sleep.forever();
}
