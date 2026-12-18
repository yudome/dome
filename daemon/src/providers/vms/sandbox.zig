const std = @import("std");
const proc = @import("../../lib/sys/proc.zig");
const input = @import("input.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Paths = struct {
	name: []const u8,
	repo: []const u8,
	home: []const u8,
	runtime: []const u8,
	wayland: []const u8,
	dir: []const u8,
	state: []const u8,
	bin: []const u8 = "",
	path: []const u8 = "",
};

/// Each overlay keeps its writes in `<state>/upper/<name>`, so a sandbox
/// survives stop and start, and a snapshot is a copy of `<state>/upper`.
pub const overlay_names = [_][]const u8{ "state", "home-cache", "config" };

pub fn dir(allocator: Allocator, runtime: []const u8, name: []const u8) ![]u8 {
	return std.fs.path.join(allocator, &.{ runtime, "yudae-sb", name });
}

pub fn socket(allocator: Allocator, sandbox_dir: []const u8) ![]u8 {
	return std.fs.path.join(allocator, &.{ sandbox_dir, "yudaemond.sock" });
}

const headless_script =
	"/usr/bin/kwin_wayland --virtual --socket headless-host --no-lockscreen --no-global-shortcuts >/dev/null 2>&1 &\n" ++
	"kwin=$!\n" ++
	"i=0; while [ ! -S \"$XDG_RUNTIME_DIR/headless-host\" ] && [ $i -lt 100 ]; do i=$((i+1)); sleep 0.05; done\n" ++
	"trap 'kill $kwin 2>/dev/null; wait $kwin 2>/dev/null' EXIT TERM INT\n" ++
	"WAYLAND_DISPLAY=headless-host Hyprland -c \"$1\"\n" ++
	"status=$?\n" ++
	"kill $kwin 2>/dev/null\n" ++
	"wait $kwin 2>/dev/null\n" ++
	"exit $status\n";

pub fn waylandLive(io: Io, allocator: Allocator, runtime: []const u8, display: []const u8) bool {
	if (display.len == 0) return false;
	const absolute = std.fs.path.isAbsolute(display);
	const path = if (absolute) display else std.fmt.allocPrint(allocator, "{s}/{s}", .{ runtime, display }) catch return false;
	defer if (!absolute) allocator.free(path);
	const address = std.Io.net.UnixAddress.init(path) catch return false;
	const stream = address.connect(io) catch return false;
	stream.close(io);
	return true;
}

/// A nested Hyprland, its own dbus and the shell it starts, in a pid namespace
/// with a private runtime dir and /tmp. The repo stays live; state, cache and
/// config writes land in the sandbox's own overlays.
pub fn argv(allocator: Allocator, paths: Paths) ![]const []const u8 {
	var list: std.ArrayList([]const u8) = .empty;
	const headless = paths.wayland.len == 0;

	try list.appendSlice(allocator, &.{ "setsid", "bwrap", "--dev-bind", "/", "/", "--proc", "/proc", "--unshare-pid", "--tmpfs", "/tmp" });

	const overlays = [_][]const u8{
		try std.fs.path.join(allocator, &.{ paths.home, ".local", "state" }),
		try std.fs.path.join(allocator, &.{ paths.home, ".cache" }),
		try std.fs.path.join(allocator, &.{ paths.home, ".config" }),
	};
	for (overlays, overlay_names) |path, name| {
		const upper = try std.fs.path.join(allocator, &.{ paths.state, "upper", name });
		const work = try std.fs.path.join(allocator, &.{ paths.state, "work", name });
		try list.appendSlice(allocator, &.{ "--overlay-src", path, "--overlay", upper, work, path });
	}

	try list.appendSlice(allocator, &.{ "--bind", paths.dir, paths.runtime });
	if (!headless) {
		const host_wayland = if (std.fs.path.isAbsolute(paths.wayland)) paths.wayland else try std.fs.path.join(allocator, &.{ paths.runtime, paths.wayland });
		try list.appendSlice(allocator, &.{ "--ro-bind", host_wayland, try std.fs.path.join(allocator, &.{ paths.runtime, "host-wayland" }) });
	}

	const env = [_][2][]const u8{
		.{ "XDG_RUNTIME_DIR", paths.runtime },
		.{ "WAYLAND_DISPLAY", if (headless) "headless-host" else "host-wayland" },
		.{ "HYPRLAND_NO_SD_NOTIFY", "1" },
		.{ "HYPRLAND_NO_CRASHREPORTER", "1" },
		.{ "YUDAE_SANDBOX", paths.name },
		.{ "DOTFILES_REPO", paths.repo },
	};
	for (env) |pair| try list.appendSlice(allocator, &.{ "--setenv", pair[0], pair[1] });
	if (paths.bin.len > 0) try list.appendSlice(allocator, &.{ "--setenv", "YUDAE_BIN", paths.bin, "--setenv", "PATH", try std.fmt.allocPrint(allocator, "{s}:{s}", .{ paths.bin, paths.path }) });
	for ([_][]const u8{ "HYPRLAND_INSTANCE_SIGNATURE", "DBUS_SESSION_BUS_ADDRESS", "DISPLAY" }) |key| try list.appendSlice(allocator, &.{ "--unsetenv", key });

	if (headless) {
		try list.appendSlice(allocator, &.{ "dbus-run-session", "--", "sh", "-c", headless_script, "sh", try std.fs.path.join(allocator, &.{ paths.repo, "hypr", "hyprland.lua" }) });
	} else {
		try list.appendSlice(allocator, &.{ "dbus-run-session", "--", "Hyprland", "-c", try std.fs.path.join(allocator, &.{ paths.repo, "hypr", "hyprland.lua" }) });
	}

	return list.toOwnedSlice(allocator);
}

/// bwrap forks the namespace init as its only child; killing that init ends
/// every process in the sandbox.
pub fn initPid(io: Io, allocator: Allocator, pid: i32) i32 {
	var buffer: [64]u8 = undefined;
	const path = std.fmt.bufPrint(&buffer, "/proc/{d}/task/{d}/children", .{ pid, pid }) catch return 0;
	const body = proc.readFile(io, allocator, path) catch return 0;
	defer allocator.free(body);

	var words = std.mem.tokenizeAny(u8, body, " \n");
	const first = words.next() orelse return 0;
	return std.fmt.parseInt(i32, first, 10) catch 0;
}

fn parentPid(io: Io, allocator: Allocator, pid: i32) i32 {
	var buffer: [64]u8 = undefined;
	const path = std.fmt.bufPrint(&buffer, "/proc/{d}/stat", .{pid}) catch return 0;
	const body = proc.readFile(io, allocator, path) catch return 0;
	defer allocator.free(body);

	const close = std.mem.lastIndexOfScalar(u8, body, ')') orelse return 0;
	var fields = std.mem.tokenizeScalar(u8, body[close + 1 ..], ' ');
	_ = fields.next();
	return std.fmt.parseInt(i32, fields.next() orelse return 0, 10) catch 0;
}

/// Whether `pid` runs inside the sandbox whose namespace init is `init_pid`.
pub fn owns(io: Io, allocator: Allocator, init_pid: i32, pid: i32) bool {
	if (init_pid <= 0) return false;
	var current = pid;
	var depth: usize = 0;
	while (current > 1 and depth < 64) : (depth += 1) {
		if (current == init_pid) return true;
		current = parentPid(io, allocator, current);
	}
	return false;
}

/// A path inside the sandbox, seen from the host through its init's root.
pub fn hostPath(allocator: Allocator, init_pid: i32, path: []const u8) ![]u8 {
	if (!std.fs.path.isAbsolute(path) or std.mem.indexOf(u8, path, "..") != null) return error.BadPath;
	return std.fmt.allocPrint(allocator, "/proc/{d}/root{s}", .{ init_pid, path });
}

const Modifier = struct { qcode: []const u8, wtype: []const u8 };

const modifiers = [_]Modifier{
	.{ .qcode = "ctrl", .wtype = "ctrl" },
	.{ .qcode = "ctrl_r", .wtype = "ctrl" },
	.{ .qcode = "alt", .wtype = "alt" },
	.{ .qcode = "alt_r", .wtype = "alt" },
	.{ .qcode = "shift", .wtype = "shift" },
	.{ .qcode = "shift_r", .wtype = "shift" },
	.{ .qcode = "meta_l", .wtype = "logo" },
	.{ .qcode = "meta_r", .wtype = "logo" },
};

const Sym = struct { qcode: []const u8, sym: []const u8 };

const syms = [_]Sym{
	.{ .qcode = "ret", .sym = "Return" },
	.{ .qcode = "esc", .sym = "Escape" },
	.{ .qcode = "spc", .sym = "space" },
	.{ .qcode = "tab", .sym = "Tab" },
	.{ .qcode = "backspace", .sym = "BackSpace" },
	.{ .qcode = "delete", .sym = "Delete" },
	.{ .qcode = "insert", .sym = "Insert" },
	.{ .qcode = "home", .sym = "Home" },
	.{ .qcode = "end", .sym = "End" },
	.{ .qcode = "pgup", .sym = "Prior" },
	.{ .qcode = "pgdn", .sym = "Next" },
	.{ .qcode = "up", .sym = "Up" },
	.{ .qcode = "down", .sym = "Down" },
	.{ .qcode = "left", .sym = "Left" },
	.{ .qcode = "right", .sym = "Right" },
	.{ .qcode = "minus", .sym = "minus" },
	.{ .qcode = "equal", .sym = "equal" },
	.{ .qcode = "comma", .sym = "comma" },
	.{ .qcode = "dot", .sym = "period" },
	.{ .qcode = "slash", .sym = "slash" },
	.{ .qcode = "semicolon", .sym = "semicolon" },
	.{ .qcode = "apostrophe", .sym = "apostrophe" },
	.{ .qcode = "bracket_left", .sym = "bracketleft" },
	.{ .qcode = "bracket_right", .sym = "bracketright" },
	.{ .qcode = "backslash", .sym = "backslash" },
	.{ .qcode = "grave_accent", .sym = "grave" },
	.{ .qcode = "volumeup", .sym = "XF86AudioRaiseVolume" },
	.{ .qcode = "volumedown", .sym = "XF86AudioLowerVolume" },
	.{ .qcode = "audiomute", .sym = "XF86AudioMute" },
	.{ .qcode = "audionext", .sym = "XF86AudioNext" },
	.{ .qcode = "audioprev", .sym = "XF86AudioPrev" },
	.{ .qcode = "audioplay", .sym = "XF86AudioPlay" },
	.{ .qcode = "audiostop", .sym = "XF86AudioStop" },
	.{ .qcode = "mail", .sym = "XF86Mail" },
	.{ .qcode = "calculator", .sym = "XF86Calculator" },
	.{ .qcode = "forward", .sym = "XF86Forward" },
	.{ .qcode = "print", .sym = "Print" },
	.{ .qcode = "sysrq", .sym = "Sys_Req" },
	.{ .qcode = "compose", .sym = "Multi_key" },
};

fn modifierOf(qcode: []const u8) ?[]const u8 {
	for (modifiers) |entry| if (std.mem.eql(u8, entry.qcode, qcode)) return entry.wtype;
	return null;
}

/// The keysym wtype needs for a key name the QMP path accepts.
pub fn keysym(allocator: Allocator, name: []const u8) ![]const u8 {
	const lower = try std.ascii.allocLowerString(allocator, name);
	const qcode = input.hardwareOf(name) orelse lower;
	for (syms) |entry| if (std.mem.eql(u8, entry.qcode, qcode)) return entry.sym;

	if (qcode.len >= 2 and qcode[0] == 'f' and std.ascii.isDigit(qcode[1])) return std.fmt.allocPrint(allocator, "F{s}", .{qcode[1..]});
	if (qcode.len == 1) return qcode;
	return name;
}

/// `wtype` argv for a chord: modifiers held around the other keys, each key
/// held for `hold` ms.
pub fn keyArgv(allocator: Allocator, keys: []const []const u8, hold: i64) ![]const []const u8 {
	var list: std.ArrayList([]const u8) = .empty;
	var held: std.ArrayList([]const u8) = .empty;
	const delay = try std.fmt.allocPrint(allocator, "{d}", .{hold});

	try list.append(allocator, "wtype");

	for (keys) |key| {
		const lower = try std.ascii.allocLowerString(allocator, key);
		const modifier = modifierOf(input.hardwareOf(key) orelse lower) orelse continue;
		try list.appendSlice(allocator, &.{ "-M", modifier });
		try held.append(allocator, modifier);
	}

	for (keys) |key| {
		const lower = try std.ascii.allocLowerString(allocator, key);
		if (modifierOf(input.hardwareOf(key) orelse lower) != null) continue;
		const sym = try keysym(allocator, key);
		try list.appendSlice(allocator, &.{ "-P", sym, "-s", delay, "-p", sym });
	}

	if (held.items.len == keys.len) try list.appendSlice(allocator, &.{ "-s", delay });
	for (held.items) |modifier| try list.appendSlice(allocator, &.{ "-m", modifier });

	return list.toOwnedSlice(allocator);
}

pub const width: u32 = 1536;
pub const height: u32 = 864;

pub const Kind = enum(i32) { move = 0, down = 1, up = 2, scroll = 3, wait = 4 };

pub const Op = extern struct {
	kind: Kind,
	x: i32 = 0,
	y: i32 = 0,
	value: i32 = 0,
};

extern fn vpointer_run(ops: [*]const Op, count: c_int, x_extent: u32, y_extent: u32) c_int;

pub fn buttonCode(name: []const u8) i32 {
	if (std.mem.eql(u8, name, "right")) return 0x111;
	if (std.mem.eql(u8, name, "middle")) return 0x112;
	return 0x110;
}

pub fn formatOp(allocator: Allocator, op: Op) ![]const u8 {
	return switch (op.kind) {
		.move => std.fmt.allocPrint(allocator, "move:{d},{d}", .{ op.x, op.y }),
		else => std.fmt.allocPrint(allocator, "{s}:{d}", .{ @tagName(op.kind), op.value }),
	};
}

pub fn parseOp(text: []const u8) !Op {
	const colon = std.mem.indexOfScalar(u8, text, ':') orelse return error.BadOp;
	const kind = std.meta.stringToEnum(Kind, text[0..colon]) orelse return error.BadOp;
	const rest = text[colon + 1 ..];

	if (kind == .move) {
		const comma = std.mem.indexOfScalar(u8, rest, ',') orelse return error.BadOp;
		return .{ .kind = .move, .x = try std.fmt.parseInt(i32, rest[0..comma], 10), .y = try std.fmt.parseInt(i32, rest[comma + 1 ..], 10) };
	}
	return .{ .kind = kind, .value = try std.fmt.parseInt(i32, rest, 10) };
}

/// `yudaemond pointer <op>...`, run inside the sandbox: one virtual pointer
/// on the nested compositor for the whole sequence, so a press can be held.
pub fn pointerArgv(allocator: Allocator, exe: []const u8, ops: []const Op) ![]const []const u8 {
	const out = try allocator.alloc([]const u8, ops.len + 2);
	out[0] = exe;
	out[1] = "pointer";
	for (ops, 0..) |op, index| out[index + 2] = try formatOp(allocator, op);
	return out;
}

pub fn pointerMain(allocator: Allocator, args: []const []const u8) !void {
	const ops = try allocator.alloc(Op, args.len);
	defer allocator.free(ops);
	for (args, 0..) |arg, index| ops[index] = try parseOp(arg);
	if (vpointer_run(ops.ptr, @intCast(ops.len), width, height) != 0) return error.PointerFailed;
}

test "pointer ops survive the argv round trip" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const ops = [_]Op{ .{ .kind = .move, .x = 668, .y = 15 }, .{ .kind = .down, .value = buttonCode("left") }, .{ .kind = .wait, .value = 40 }, .{ .kind = .scroll, .value = -2 } };
	const args = try pointerArgv(arena.allocator(), "yudaemond", &ops);
	try std.testing.expectEqualStrings("move:668,15", args[2]);
	try std.testing.expectEqualStrings("down:272", args[3]);
	for (ops, args[2..]) |op, text| try std.testing.expectEqual(op, try parseOp(text));
	try std.testing.expectError(error.BadOp, parseOp("jump:1"));
}

test "sandbox key chords map QMP names to wtype keysyms" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	const chord = try keyArgv(allocator, &.{ "alt", "spc" }, 30);
	const want = [_][]const u8{ "wtype", "-M", "alt", "-P", "space", "-s", "30", "-p", "space", "-m", "alt" };
	try std.testing.expectEqual(want.len, chord.len);
	for (want, chord) |a, b| try std.testing.expectEqualStrings(a, b);

	try std.testing.expectEqualStrings("Return", try keysym(allocator, "Return"));
	try std.testing.expectEqualStrings("XF86AudioRaiseVolume", try keysym(allocator, "XF86AudioRaiseVolume"));
	try std.testing.expectEqualStrings("F9", try keysym(allocator, "f9"));
	try std.testing.expectEqualStrings("a", try keysym(allocator, "a"));
	try std.testing.expectEqualStrings("logo", modifierOf("meta_l").?);
}

test "sandbox argv binds a private runtime dir over the host one" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const args = try argv(arena.allocator(), .{
		.name = "t",
		.repo = "/home/user/dotfiles",
		.home = "/home/user",
		.runtime = "/run/user/1000",
		.wayland = "wayland-1",
		.dir = "/run/user/1000/yudae-sb/t",
		.state = "/home/user/dotfiles/vm/runs/t",
	});

	const joined = try std.mem.join(arena.allocator(), " ", args);
	try std.testing.expect(std.mem.indexOf(u8, joined, "--bind /run/user/1000/yudae-sb/t /run/user/1000 ") != null);
	try std.testing.expect(std.mem.indexOf(u8, joined, "--ro-bind /run/user/1000/wayland-1 /run/user/1000/host-wayland") != null);
	try std.testing.expect(std.mem.indexOf(u8, joined, "--unshare-pid --tmpfs /tmp") != null);
	try std.testing.expect(std.mem.indexOf(u8, joined, "--overlay-src /home/user/.config --overlay /home/user/dotfiles/vm/runs/t/upper/config /home/user/dotfiles/vm/runs/t/work/config /home/user/.config") != null);
	try std.testing.expect(std.mem.endsWith(u8, joined, "Hyprland -c /home/user/dotfiles/hypr/hyprland.lua"));
}

test "sandbox argv starts a headless host when no host wayland is reachable" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const args = try argv(arena.allocator(), .{
		.name = "t",
		.repo = "/home/user/dotfiles",
		.home = "/home/user",
		.runtime = "/run/user/1000",
		.wayland = "",
		.dir = "/run/user/1000/yudae-sb/t",
		.state = "/home/user/dotfiles/vm/runs/t",
	});

	const joined = try std.mem.join(arena.allocator(), " ", args);
	try std.testing.expect(std.mem.indexOf(u8, joined, "host-wayland") == null);
	try std.testing.expect(std.mem.indexOf(u8, joined, "kwin_wayland --virtual --socket headless-host") != null);
	try std.testing.expect(std.mem.indexOf(u8, joined, "WAYLAND_DISPLAY=headless-host Hyprland -c \"$1\"") != null);
	try std.testing.expect(std.mem.endsWith(u8, joined, " /home/user/dotfiles/hypr/hyprland.lua"));
	try std.testing.expect(!waylandLive(std.testing.io, arena.allocator(), "/run/user/1000", "missing-wayland"));
}
