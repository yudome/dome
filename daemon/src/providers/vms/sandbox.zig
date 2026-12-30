const std = @import("std");
const proc = @import("../../lib/sys/proc.zig");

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

pub fn checkout(io: Io, allocator: Allocator, cwd: []const u8) !?[]const u8 {
	if (!std.fs.path.isAbsolute(cwd)) return null;
	var at: ?[]const u8 = cwd;
	while (at) |root| : (at = std.fs.path.dirname(root)) {
		const hypr = try std.fs.path.join(allocator, &.{ root, "config", "hypr", "hyprland.lua" });
		defer allocator.free(hypr);
		const shell = try std.fs.path.join(allocator, &.{ root, "desktop", "shell", "Cargo.toml" });
		defer allocator.free(shell);
		if (proc.exists(io, hypr) and proc.exists(io, shell)) return root;
	}
	return null;
}

test "the checkout is the closest folder with the shell and the Hyprland config" {
	const io = std.testing.io;
	const a = std.testing.allocator;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	defer a.free(root);

	try tmp.dir.createDirPath(io, "tree/config/hypr");
	try tmp.dir.createDirPath(io, "tree/desktop/shell/src");
	try tmp.dir.writeFile(io, .{ .sub_path = "tree/config/hypr/hyprland.lua", .data = "" });
	const inside = try std.fs.path.join(a, &.{ root, "tree", "desktop", "shell", "src" });
	defer a.free(inside);
	const tree = try std.fs.path.join(a, &.{ root, "tree" });
	defer a.free(tree);

	try std.testing.expect(try checkout(io, a, "desktop/shell/src") == null);
	try tmp.dir.writeFile(io, .{ .sub_path = "tree/desktop/shell/Cargo.toml", .data = "" });
	try std.testing.expectEqualStrings(tree, (try checkout(io, a, inside)).?);
	try std.testing.expectEqualStrings(tree, (try checkout(io, a, tree)).?);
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

	try list.appendSlice(allocator, &.{ "setsid", "bwrap", "--dev-bind", "/", "/", "--proc", "/proc", "--unshare-pid", "--tmpfs", "/tmp", "--tmpfs", "/var/tmp" });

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
		try list.appendSlice(allocator, &.{ "dbus-run-session", "--", "sh", "-c", headless_script, "sh", try std.fs.path.join(allocator, &.{ paths.repo, "config", "hypr", "hyprland.lua" }) });
	} else {
		try list.appendSlice(allocator, &.{ "dbus-run-session", "--", "Hyprland", "-c", try std.fs.path.join(allocator, &.{ paths.repo, "config", "hypr", "hyprland.lua" }) });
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

/// Whether `pid` runs inside the sandbox whose namespace init is `init_pid`.
pub fn owns(io: Io, allocator: Allocator, init_pid: i32, pid: i32) bool {
	return proc.descends(io, allocator, init_pid, pid);
}

/// A path inside the sandbox, seen from the host through its init's root.
pub fn hostPath(allocator: Allocator, init_pid: i32, path: []const u8) ![]u8 {
	if (!std.fs.path.isAbsolute(path) or std.mem.indexOf(u8, path, "..") != null) return error.BadPath;
	return std.fmt.allocPrint(allocator, "/proc/{d}/root{s}", .{ init_pid, path });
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
	try std.testing.expect(std.mem.indexOf(u8, joined, "--unshare-pid --tmpfs /tmp --tmpfs /var/tmp ") != null);
	try std.testing.expect(std.mem.indexOf(u8, joined, "--overlay-src /home/user/.config --overlay /home/user/dotfiles/vm/runs/t/upper/config /home/user/dotfiles/vm/runs/t/work/config /home/user/.config") != null);
	try std.testing.expect(std.mem.endsWith(u8, joined, "Hyprland -c /home/user/dotfiles/config/hypr/hyprland.lua"));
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
	try std.testing.expect(std.mem.endsWith(u8, joined, " /home/user/dotfiles/config/hypr/hyprland.lua"));
	try std.testing.expect(!waylandLive(std.testing.io, arena.allocator(), "/run/user/1000", "missing-wayland"));
}
