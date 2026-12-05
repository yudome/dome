const std = @import("std");
const exec = @import("../../lib/sys/exec.zig");
const proc = @import("../../lib/sys/proc.zig");
const environ = @import("../../lib/sys/environ.zig");
const Settings = @import("../../services/settings.zig").Settings;

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Kind = enum { none, app, win, clip, saved, open, emoji, vm, yudae_app, caff, calc };

pub const Route = struct { kind: Kind, arg: []const u8 = "" };

const prefixes = [_]struct { prefix: []const u8, kind: Kind }{
	.{ .prefix = "app:", .kind = .app },
	.{ .prefix = "win:", .kind = .win },
	.{ .prefix = "clip:", .kind = .clip },
	.{ .prefix = "saved:", .kind = .saved },
	.{ .prefix = "file:", .kind = .open },
	.{ .prefix = "web:", .kind = .open },
	.{ .prefix = "emoji:", .kind = .emoji },
	.{ .prefix = "vm:", .kind = .vm },
	.{ .prefix = "caff:", .kind = .caff },
};

pub fn route(id: []const u8) Route {
	if (id.len == 0) return .{ .kind = .none };

	for (prefixes) |entry| {
		if (!std.mem.startsWith(u8, id, entry.prefix)) continue;

		const arg = id[entry.prefix.len..];
		return .{ .kind = entry.kind, .arg = if (entry.kind == .app) id else arg };
	}

	if (std.mem.eql(u8, id, "disk:app") or std.mem.eql(u8, id, "mode:disk")) return .{ .kind = .yudae_app, .arg = "disk" };
	if (std.mem.eql(u8, id, "mode:vms")) return .{ .kind = .yudae_app, .arg = "vms" };
	if (std.mem.eql(u8, id, "calc")) return .{ .kind = .calc };

	return .{ .kind = .none };
}

pub const Keep = union(enum) { on, off, span: i64 };

pub fn parseKeep(arg: []const u8) ?Keep {
	if (std.mem.eql(u8, arg, "on")) return .on;
	if (std.mem.eql(u8, arg, "off")) return .off;
	return .{ .span = std.fmt.parseInt(i64, arg, 10) catch return null };
}

pub fn signalFrom(text: []const u8, fallback: u32) u32 {
	return std.fmt.parseInt(u32, std.mem.trimStart(u8, text, "-"), 10) catch fallback;
}

pub fn killProcess(io: Io, allocator: Allocator, pid: i32) void {
	if (pid <= 0) return;

	var signal: u32 = @backingInt(std.posix.SIG.KILL);

	if (Settings.load(io, allocator)) |cfg| {
		defer cfg.deinit();

		if (cfg.text("procKillSignal", allocator)) |text| {
			defer allocator.free(text);

			signal = signalFrom(text, signal);
		}
	}

	_ = std.posix.kill(pid, @fromBackingInt(@intCast(signal))) catch {};
}

pub fn power(io: Io, allocator: Allocator, index: usize) void {
	const cfg = Settings.load(io, allocator) orelse return;
	defer cfg.deinit();

	const command = cfg.cell("powerActions", index, "command", allocator) orelse return;
	defer allocator.free(command);
	exec.detach(io, &.{ "sh", "-c", command }) catch {};
}

pub fn yudaeVm(io: Io, verb: []const u8, name: []const u8) void {
	if (name.len == 0) return;

	var exe_buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	exec.detach(io, &.{ "setsid", proc.selfExe(io, &exe_buffer), "vm", verb, name }) catch {};
}

pub fn yudaeApp(io: Io, name: []const u8) void {
	if (name.len == 0) return;

	var exe_buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	exec.detach(io, &.{ "setsid", proc.selfExe(io, &exe_buffer), "app", "open", name }) catch {};
}

pub fn openUrl(io: Io, url: []const u8) void {
	if (url.len == 0) return;

	exec.detach(io, &.{ "xdg-open", url }) catch {};
}

pub fn runShell(io: Io, line: []const u8) void {
	exec.detach(io, &.{ "sh", "-c", line }) catch {};
}

pub fn copy(io: Io, text: []const u8) void {
	var child = exec.spawn(io, .{
		.argv = &.{"wl-copy"},
		.stdin = .pipe,
		.stdout = .ignore,
		.stderr = .ignore,
	}) catch return;

	if (child.stdin) |stdin| {
		stdin.writeStreamingAll(io, text) catch {};
		stdin.close(io);
	}

	_ = child.wait(io) catch {};
}

pub const Wake = struct {
	sock: []u8,
	pid: i64,
	path: []u8,
};

pub const wake_script = "pgrep -f \"^quickshell -p $1\" >/dev/null || { ulimit -Sn 65536; export MALLOC_ARENA_MAX=2 MALLOC_TRIM_THRESHOLD_=65536 QSG_RENDER_LOOP=basic; setsid quickshell -p \"$1\" >/dev/null 2>&1 & echo $! > \"$XDG_RUNTIME_DIR/qs-launcher.pid\"; }";

pub fn launcherUp(io: Io, allocator: Allocator, path: []const u8) bool {
	const file = std.fmt.allocPrint(allocator, "{s}/qs-launcher.pid", .{proc.runtimeDir(io, allocator)}) catch return false;
	const body = proc.readFile(io, allocator, file) catch return false;
	const pid = std.fmt.parseInt(i32, std.mem.trim(u8, body, " \t\r\n"), 10) catch return false;

	const cmdline = std.fmt.allocPrint(allocator, "/proc/{d}/cmdline", .{pid}) catch return false;
	const raw = proc.readFile(io, allocator, cmdline) catch return false;

	return std.mem.indexOf(u8, raw, path) != null;
}

pub fn wakeArgv(allocator: Allocator, path: []const u8) ![]const []const u8 {
	const argv = try allocator.alloc([]const u8, 5);

	argv[0] = "sh";
	argv[1] = "-c";
	argv[2] = wake_script;
	argv[3] = "sh";
	argv[4] = path;

	return argv;
}

pub fn wake(io: Io, allocator: Allocator, args: Wake) void {
	if (launcherUp(io, allocator, args.path)) return;

	const pid = std.fmt.allocPrint(allocator, "{d}", .{args.pid}) catch return;

	const source = environ.ofPid(io, allocator, @intCast(args.pid)) catch
		environ.ofPid(io, allocator, null) catch return;

	var map = std.process.Environ.Map.init(allocator);
	map.putPosixBlock(source.block.view()) catch return;
	map.put("QS_MAIN_SOCK", args.sock) catch return;
	map.put("QS_MAIN_PID", pid) catch return;

	const argv = wakeArgv(allocator, args.path) catch return;

	if (exec.runWith(io, allocator, argv, .{ .env = &map })) |result| {
		result.deinit(allocator);
	} else |_| {}
}

test "route maps an id to its action and argument" {
	try std.testing.expectEqual(Kind.none, route("").kind);
	try std.testing.expectEqual(Kind.none, route("zzz:1").kind);
	try std.testing.expectEqualStrings("app:foot", route("app:foot").arg);
	try std.testing.expectEqualStrings("0x1", route("win:0x1").arg);
	try std.testing.expectEqual(Kind.open, route("file:/a/b").kind);
	try std.testing.expectEqualStrings("https://x", route("web:https://x").arg);
	try std.testing.expectEqualStrings("disk", route("mode:disk").arg);
	try std.testing.expectEqual(Kind.yudae_app, route("mode:vms").kind);
	try std.testing.expectEqual(Kind.calc, route("calc").kind);
	try std.testing.expectEqualStrings("on", route("caff:on").arg);
}

test "keep awake arguments parse" {
	try std.testing.expectEqual(Keep.on, parseKeep("on").?);
	try std.testing.expectEqual(Keep.off, parseKeep("off").?);
	try std.testing.expectEqual(Keep{ .span = 30 }, parseKeep("30").?);
	try std.testing.expect(parseKeep("soon") == null);
}

test "kill signal strips dashes and falls back" {
	try std.testing.expectEqual(@as(u32, 15), signalFrom("-15", 9));
	try std.testing.expectEqual(@as(u32, 9), signalFrom("TERM", 9));
}

test "the launcher spawn passes the path as a shell parameter" {
	try std.testing.expect(std.mem.indexOf(u8, wake_script, "\"$1\"") != null);
	try std.testing.expect(std.mem.indexOf(u8, wake_script, "launcherShell") == null);

	const argv = try wakeArgv(std.testing.allocator, "/home/a b/launcherShell.qml");
	defer std.testing.allocator.free(argv);

	try std.testing.expectEqual(@as(usize, 5), argv.len);
	try std.testing.expectEqualStrings("sh", argv[0]);
	try std.testing.expectEqualStrings("/home/a b/launcherShell.qml", argv[4]);
}
