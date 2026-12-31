const std = @import("std");
const proc = @import("../../lib/sys/proc.zig");
const exec = @import("../../lib/sys/exec.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Paths = struct {
	name: []const u8,
	repo: []const u8,
	home: []const u8,
	homes: [layers.len][]const u8,
	runtime: []const u8,
	wayland: []const u8,
	dir: []const u8,
	state: []const u8,
	bin: []const u8 = "",
	path: []const u8 = "",
	kwin: []const u8 = "",
	wallpaper: []const u8 = "",
	env: []const [2][]const u8 = &.{},
};

const Keep = struct { into: []const u8 = "", names: []const []const u8 };
const Layer = struct { name: []const u8, at: []const u8, keeps: []const Keep };

const layers = [_]Layer{
	.{ .name = "state", .at = ".local/state", .keeps = &.{
		.{ .into = "yudae", .names = &.{ "agent-name", "build", "hypr", "launcher", "marks", "plugins.toml", "plugins.zsh", "settings.lua", "theme.toml", "wallpaper-videos.json", "weather" } },
	} },
	.{ .name = "home-cache", .at = ".cache", .keeps = &.{
		.{ .names = &.{ "fontconfig", "mesa_shader_cache" } },
		.{ .into = "yudae", .names = &.{ "wallpaper", "weather", "launcher", "bar-ink.json" } },
	} },
	.{ .name = "config", .at = ".config", .keeps = &.{
		.{ .names = &.{ "alacritty", "fontconfig", "foot", "ghostty", "gtk-3.0", "gtk-4.0", "hypr", "kdeglobals", "lazygit", "malta", "mimeapps.list", "user-dirs.dirs", "user-dirs.locale", "wireplumber", "xdg-desktop-portal", "zsh" } },
	} },
	.{ .name = "data", .at = ".local/share", .keeps = &.{
		.{ .names = &.{ "applications", "fonts", "icons", "sounds", "themes" } },
		.{ .into = "yudae", .names = &.{ "lupa-cursors", "plugins" } },
	} },
};

/// Each overlay keeps its writes in `<state>/upper/<name>`, so a sandbox
/// survives stop and start, and a snapshot is a copy of `<state>/upper`.
pub const overlay_names = [_][]const u8{ "state", "home-cache", "config", "data", "settings" };

pub const passed_env = [_][]const u8{
	"USER",                   "LOGNAME",            "SHELL",           "LANG",              "LC_ALL",
	"LC_CTYPE",               "LC_NUMERIC",         "LC_TIME",         "LC_MONETARY",       "LC_MEASUREMENT",
	"LC_PAPER",               "TZ",                 "TZDIR",           "LOCALE_ARCHIVE",    "XDG_DATA_DIRS",
	"XDG_CONFIG_DIRS",        "XCURSOR_PATH",       "XCURSOR_THEME",   "XCURSOR_SIZE",      "FONTCONFIG_FILE",
	"FONTCONFIG_PATH",        "TERMINFO_DIRS",      "GTK_PATH",        "GIO_EXTRA_MODULES", "GDK_PIXBUF_MODULE_FILE",
	"QT_PLUGIN_PATH",         "LD_LIBRARY_PATH",    "NIX_LD",          "NIX_LD_LIBRARY_PATH", "PKG_CONFIG_PATH",
	"LIBGL_DRIVERS_PATH",     "LIBVA_DRIVERS_PATH", "LIBVA_DRIVER_NAME", "GBM_BACKEND",     "GBM_BACKENDS_PATH",
	"VK_DRIVER_FILES",        "VK_ICD_FILENAMES",   "VK_LAYER_PATH",   "__GLX_VENDOR_LIBRARY_NAME", "__EGL_VENDOR_LIBRARY_DIRS",
	"__EGL_VENDOR_LIBRARY_FILENAMES", "AQ_DRM_DEVICES",
};

const system_paths = [_][]const u8{ "/nix", "/etc", "/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/run/current-system", "/run/opengl-driver", "/run/opengl-driver-32", "/var/cache/fontconfig" };
const device_paths = [_][]const u8{ "/dev/dri", "/dev/nvidia0", "/dev/nvidiactl", "/dev/nvidia-modeset", "/dev/nvidia-uvm", "/dev/nvidia-uvm-tools", "/dev/nvidia-caps" };

pub fn prepare(io: Io, allocator: Allocator, paths: Paths) !void {
	const cwd = Io.Dir.cwd();
	const root = try std.fs.path.join(allocator, &.{ paths.state, "lower" });
	cwd.deleteTree(io, root) catch {};
	for (layers, paths.homes) |layer, from| for (layer.keeps) |keep| {
		const target = try std.fs.path.join(allocator, &.{ root, layer.name, keep.into });
		try cwd.createDirPath(io, target);
		var copy: std.ArrayList([]const u8) = .empty;
		try copy.appendSlice(allocator, &.{ "cp", "-a", "--reflink=auto", "-t", target });
		const fixed = copy.items.len;
		for (keep.names) |name| {
			const source = try std.fs.path.join(allocator, &.{ from, keep.into, name });
			if (!proc.exists(io, source)) continue;
			const own = try std.fs.path.join(allocator, &.{ paths.repo, "config", name });
			var buffer: [Io.Dir.max_path_bytes]u8 = undefined;
			const linked = if (Io.Dir.readLinkAbsolute(io, source, &buffer)) |_| true else |_| false;
			if (linked and std.mem.eql(u8, layer.name, "config") and proc.exists(io, own)) {
				try cwd.symLink(io, own, try std.fs.path.join(allocator, &.{ target, name }), .{});
			} else try copy.append(allocator, source);
		}
		if (copy.items.len == fixed) continue;
		const result = try exec.run(io, allocator, copy.items);
		result.deinit(allocator);
	};
	for ([_][]const u8{ "upper", "work" }) |kind| {
		for (overlay_names) |name| try cwd.createDirPath(io, try std.fs.path.join(allocator, &.{ paths.state, kind, name }));
	}
}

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
	"\"$2\" --virtual --socket headless-host --no-lockscreen --no-global-shortcuts >/dev/null 2>&1 &\n" ++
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

pub fn mounts(io: Io, allocator: Allocator, paths: Paths) ![]const []const u8 {
	var list: std.ArrayList([]const u8) = .empty;
	const sub = struct {
		fn of(a: Allocator, base: []const u8, rel: []const u8) ![]const u8 {
			return std.fs.path.join(a, &.{ base, rel });
		}
	}.of;

	try list.appendSlice(allocator, &.{ "--unshare-pid", "--unshare-ipc", "--unshare-uts", "--unshare-net", "--clearenv" });
	for (system_paths) |path| try list.appendSlice(allocator, &.{ "--ro-bind-try", path, path });
	try list.appendSlice(allocator, &.{ "--ro-bind", "/sys", "/sys", "--proc", "/proc", "--dev", "/dev" });
	for (device_paths) |path| try list.appendSlice(allocator, &.{ "--dev-bind-try", path, path });
	try list.appendSlice(allocator, &.{ "--tmpfs", "/tmp", "--tmpfs", "/var/tmp", "--perms", "0700", "--tmpfs", paths.home });

	for (layers) |layer| try overlay(allocator, &list, paths, layer.name, try std.fs.path.join(allocator, &.{ paths.state, "lower", layer.name }), try sub(allocator, paths.home, layer.at));

	const local_bin = try sub(allocator, paths.home, ".local/bin");
	try list.appendSlice(allocator, &.{ "--ro-bind-try", local_bin, local_bin });
	const pictures = try sub(allocator, paths.home, "Documents/Wallpaper");
	try list.appendSlice(allocator, &.{ "--ro-bind-try", pictures, pictures });
	if (paths.wallpaper.len > 0) try list.appendSlice(allocator, &.{ "--ro-bind-try", paths.wallpaper, paths.wallpaper });

	try list.appendSlice(allocator, &.{ "--ro-bind", paths.repo, paths.repo });
	for ([_][]const u8{ ".git", ".jj", "vm/runs" }) |hidden| {
		const path = try sub(allocator, paths.repo, hidden);
		const stat = Io.Dir.cwd().statFile(io, path, .{}) catch continue;
		if (stat.kind == .directory) try list.appendSlice(allocator, &.{ "--tmpfs", path });
	}
	const settings = try sub(allocator, paths.repo, "settings");
	if (proc.exists(io, settings)) try overlay(allocator, &list, paths, "settings", settings, settings);
	if (paths.bin.len > 0) try list.appendSlice(allocator, &.{ "--ro-bind", paths.bin, paths.bin });

	if (!std.mem.eql(u8, paths.home, "/home/user")) try list.appendSlice(allocator, &.{ "--symlink", paths.home, "/home/user" });
	const usual = try sub(allocator, paths.home, "dotfiles");
	if (!std.mem.eql(u8, paths.repo, usual)) try list.appendSlice(allocator, &.{ "--symlink", paths.repo, usual });

	try list.appendSlice(allocator, &.{ "--bind", paths.dir, paths.runtime });
	if (paths.wayland.len > 0) {
		const host_wayland = if (std.fs.path.isAbsolute(paths.wayland)) paths.wayland else try sub(allocator, paths.runtime, paths.wayland);
		try list.appendSlice(allocator, &.{ "--ro-bind", host_wayland, try sub(allocator, paths.runtime, "host-wayland") });
	}
	return list.items;
}

fn overlay(allocator: Allocator, list: *std.ArrayList([]const u8), paths: Paths, name: []const u8, lower: []const u8, at: []const u8) !void {
	const upper = try std.fs.path.join(allocator, &.{ paths.state, "upper", name });
	const work = try std.fs.path.join(allocator, &.{ paths.state, "work", name });
	try list.appendSlice(allocator, &.{ "--overlay-src", lower, "--overlay", upper, work, at });
}

pub fn argv(io: Io, allocator: Allocator, paths: Paths) ![]const []const u8 {
	var list: std.ArrayList([]const u8) = .empty;
	const headless = paths.wayland.len == 0;
	if (headless and paths.kwin.len == 0) return error.KwinMissing;

	try list.appendSlice(allocator, &.{ "setsid", "bwrap" });
	try list.appendSlice(allocator, try mounts(io, allocator, paths));
	for (paths.env) |pair| try list.appendSlice(allocator, &.{ "--setenv", pair[0], pair[1] });

	const env = [_][2][]const u8{
		.{ "HOME", paths.home },
		.{ "PATH", if (paths.bin.len > 0) try std.fmt.allocPrint(allocator, "{s}:{s}", .{ paths.bin, paths.path }) else paths.path },
		.{ "XDG_RUNTIME_DIR", paths.runtime },
		.{ "WAYLAND_DISPLAY", if (headless) "headless-host" else "host-wayland" },
		.{ "HYPRLAND_NO_SD_NOTIFY", "1" },
		.{ "HYPRLAND_NO_CRASHREPORTER", "1" },
		.{ "YUDAE_SANDBOX", paths.name },
		.{ "DOTFILES_REPO", paths.repo },
	};
	for (env) |pair| try list.appendSlice(allocator, &.{ "--setenv", pair[0], pair[1] });
	if (paths.bin.len > 0) try list.appendSlice(allocator, &.{ "--setenv", "YUDAE_BIN", paths.bin });

	if (headless) {
		try list.appendSlice(allocator, &.{ "dbus-run-session", "--", "sh", "-c", headless_script, "sh", try std.fs.path.join(allocator, &.{ paths.repo, "config", "hypr", "hyprland.lua" }), paths.kwin });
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

const test_paths: Paths = .{
	.name = "t",
	.repo = "/home/user/dotfiles",
	.home = "/home/user",
	.homes = .{ "/h/state", "/h/cache", "/h/config", "/h/data" },
	.runtime = "/run/user/1000",
	.wayland = "wayland-1",
	.dir = "/run/user/1000/yudae-sb/t",
	.state = "/s/vms/t",
	.path = "/usr/bin",
};

test "sandbox argv binds a private runtime dir and nothing of the host's root" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const joined = try std.mem.join(arena.allocator(), " ", try argv(std.testing.io, arena.allocator(), test_paths));
	try std.testing.expect(std.mem.indexOf(u8, joined, "--bind /run/user/1000/yudae-sb/t /run/user/1000 ") != null);
	try std.testing.expect(std.mem.indexOf(u8, joined, "--ro-bind /run/user/1000/wayland-1 /run/user/1000/host-wayland") != null);
	try std.testing.expect(std.mem.indexOf(u8, joined, "--unshare-net --clearenv") != null);
	try std.testing.expect(std.mem.indexOf(u8, joined, "bind / /") == null);
	try std.testing.expect(std.mem.indexOf(u8, joined, "--overlay-src /s/vms/t/lower/config --overlay /s/vms/t/upper/config /s/vms/t/work/config /home/user/.config") != null);
	try std.testing.expect(std.mem.endsWith(u8, joined, "Hyprland -c /home/user/dotfiles/config/hypr/hyprland.lua"));
}

test "sandbox argv starts a headless host when no host wayland is reachable" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	var paths = test_paths;
	paths.wayland = "";
	try std.testing.expectError(error.KwinMissing, argv(std.testing.io, arena.allocator(), paths));
	paths.kwin = "/k/kwin_wayland";
	const joined = try std.mem.join(arena.allocator(), " ", try argv(std.testing.io, arena.allocator(), paths));
	try std.testing.expect(std.mem.indexOf(u8, joined, "host-wayland") == null);
	try std.testing.expect(std.mem.indexOf(u8, joined, "--virtual --socket headless-host") != null);
	try std.testing.expect(std.mem.indexOf(u8, joined, "WAYLAND_DISPLAY=headless-host Hyprland -c \"$1\"") != null);
	try std.testing.expect(std.mem.endsWith(u8, joined, " /home/user/dotfiles/config/hypr/hyprland.lua /k/kwin_wayland"));
	try std.testing.expect(!waylandLive(std.testing.io, arena.allocator(), "/run/user/1000", "missing-wayland"));
}

test "a sandbox sees no secret and its writes never reach the host" {
	const io = std.testing.io;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const bwrap = [_][]const u8{ "bwrap", "--unshare-net", "--ro-bind", "/", "/", "true" };
	const probe = exec.run(io, a, &bwrap) catch return error.SkipZigTest;
	if (probe.code != 0) return error.SkipZigTest;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	const secrets = [_][]const u8{ "home/.ssh/id", "home/.gnupg/key", "home/.claude/auth", "home/.codex/auth", "home/.config/dome/keys.env", "home/.config/gh/hosts.yml", "home/.config/git/credentials", "home/.config/mozilla/cookies", "home/.local/share/dome/credentials", "home/.local/share/yudae/store/token", "home/.cache/yudae/claude-plan.json", "repo/.git/config", "repo/vm/runs/other/disk" };
	const kept = [_][]const u8{ "home/.config/foot/foot.ini", "home/.local/state/yudae/settings.lua", "home/.cache/yudae/weather/current.json", "home/.local/share/yudae/plugins/p/plugin.toml", "repo/settings/bar.toml", "repo/target/bin/tool", "home/.local/bin/tool" };
	for (secrets ++ kept) |file| {
		try tmp.dir.createDirPath(io, std.fs.path.dirname(file).?);
		try tmp.dir.writeFile(io, .{ .sub_path = file, .data = "sentinel" });
	}
	for ([_][]const u8{ "run", "private", "state" }) |folder| try tmp.dir.createDirPath(io, folder);
	const at = struct {
		fn of(alloc: Allocator, base: []const u8, rel: []const u8) []const u8 {
			return std.fs.path.join(alloc, &.{ base, rel }) catch unreachable;
		}
	}.of;

	const home = at(a, root, "home");
	const paths: Paths = .{
		.name = "t",
		.repo = at(a, root, "repo"),
		.home = home,
		.homes = .{ at(a, home, ".local/state"), at(a, home, ".cache"), at(a, home, ".config"), at(a, home, ".local/share") },
		.runtime = at(a, root, "run"),
		.wayland = "",
		.dir = at(a, root, "private"),
		.state = at(a, root, "state"),
	};
	try prepare(io, a, paths);

	var script: std.Io.Writer.Allocating = .init(a);
	try script.writer.print("cd '{s}' || exit 90\n", .{root});
	for (secrets) |file| try script.writer.print("[ ! -e '{s}' ] || {{ echo 'visible {s}'; exit 91; }}\n", .{ file, file });
	for (kept) |file| try script.writer.print("[ \"$(cat '{s}')\" = sentinel ] || {{ echo 'missing {s}'; exit 92; }}\n", .{ file, file });
	for (kept[0..5]) |file| try script.writer.print("echo changed > '{s}' || {{ echo 'read-only {s}'; exit 93; }}\n", .{ file, file });
	for (kept[5..]) |file| try script.writer.print("(echo changed > '{s}') 2>/dev/null && {{ echo 'writable {s}'; exit 94; }}\n", .{ file, file });
	try script.writer.writeAll("mkdir -p home/.ssh && echo changed > home/.ssh/id || exit 95\n[ -z \"$SSH_AUTH_SOCK$DBUS_SESSION_BUS_ADDRESS\" ] || exit 96\n[ ! -e /run/docker.sock ] && [ ! -e /run/dbus ] || exit 97\n");

	const search = proc.env(io, a, "PATH") orelse "/usr/bin";
	const command = try std.mem.concat(a, []const u8, &.{ &.{"bwrap"}, try mounts(io, a, paths), &.{ "--setenv", "PATH", search, "sh", "-c", script.written() } });
	const result = try exec.run(io, a, command);
	if (result.code != 0) std.debug.print("sandbox test {d}: {s}{s}\n", .{ result.code, result.out, result.err });
	try std.testing.expectEqual(@as(@TypeOf(result.code), 0), result.code);
	for (secrets ++ kept) |file| try std.testing.expectEqualStrings("sentinel", try proc.readFile(io, a, at(a, root, file)));
	try std.testing.expectEqualStrings("changed\n", try proc.readFile(io, a, at(a, paths.state, "upper/config/foot/foot.ini")));
}
