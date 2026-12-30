const std = @import("std");
const entrymod = @import("../lib/desktop/entry.zig");
const exec = @import("../lib/sys/exec.zig");
const proc = @import("../lib/sys/proc.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Found = struct { id: []const u8, path: []const u8, entry: entrymod.Entry };
pub const Request = struct { action: []const u8 = "", path: []const u8 = "", uri: []const u8 = "" };

pub const scope = [_][]const u8{ "systemd-run", "--user", "--scope", "--collect", "--quiet", "--" };

pub fn scopedArgv(arena: Allocator, argv: []const []const u8) ![]const []const u8 {
	return std.mem.concat(arena, []const u8, &.{ &scope, argv });
}

pub fn scoped(io: Io, arena: Allocator, argv: []const []const u8) ![]const []const u8 {
	const path_env = proc.env(io, arena, "PATH") orelse "/usr/bin:/bin";
	if (!exec.runnable("systemd-run", path_env)) return argv;
	const socket = try std.fmt.allocPrint(arena, "{s}/systemd/private", .{proc.runtimeDir(io, arena)});
	if (!proc.exists(io, socket)) return argv;
	return scopedArgv(arena, argv);
}

pub fn appDirs(io: Io, arena: Allocator) ![]const []const u8 {
	var out: std.ArrayList([]const u8) = .empty;
	const data = proc.dataHome(io, arena);
	try out.append(arena, try std.fmt.allocPrint(arena, "{s}/applications", .{data}));
	try out.append(arena, "/var/lib/flatpak/exports/share/applications");
	try out.append(arena, try std.fmt.allocPrint(arena, "{s}/flatpak/exports/share/applications", .{data}));
	var parts = std.mem.tokenizeScalar(u8, proc.env(io, arena, "XDG_DATA_DIRS") orelse "/usr/local/share:/usr/share", ':');
	while (parts.next()) |dir| try out.append(arena, try std.fmt.allocPrint(arena, "{s}/applications", .{dir}));
	return out.items;
}

pub fn locale(io: Io, arena: Allocator) []const u8 {
	for ([_][]const u8{ "LC_ALL", "LC_MESSAGES", "LANG" }) |key| if (proc.env(io, arena, key)) |value| if (value.len > 0) return value;
	return "";
}

pub fn find(io: Io, arena: Allocator, dirs: []const []const u8, wanted: []const u8) !Found {
	const id = if (std.mem.endsWith(u8, wanted, ".desktop")) wanted[0 .. wanted.len - 8] else wanted;
	if (id.len == 0 or std.mem.indexOfScalar(u8, id, '/') != null) return error.NoApp;
	for (dirs) |dir| {
		const path = try search(io, arena, dir, "", id, 0) orelse continue;
		const entry = try entrymod.parse(arena, try proc.readFile(io, arena, path), locale(io, arena));
		if (entry.deleted) return error.NoApp;
		return .{ .id = id, .path = path, .entry = entry };
	}
	return error.NoApp;
}

fn search(io: Io, arena: Allocator, path: []const u8, prefix: []const u8, id: []const u8, depth: usize) !?[]const u8 {
	var dir = Io.Dir.cwd().openDir(io, path, .{ .iterate = true }) catch return null;
	defer dir.close(io);
	var names = dir.iterate();
	while (names.next(io) catch null) |item| {
		const child = try std.fmt.allocPrint(arena, "{s}/{s}", .{ path, item.name });
		if (item.kind == .directory) {
			if (depth < 4) if (try search(io, arena, child, try std.fmt.allocPrint(arena, "{s}{s}-", .{ prefix, item.name }), id, depth + 1)) |found| return found;
			continue;
		}
		if (!std.mem.endsWith(u8, item.name, ".desktop")) continue;
		const stem = item.name[0 .. item.name.len - 8];
		if (std.mem.eql(u8, stem, id) or (std.mem.startsWith(u8, id, prefix) and std.mem.eql(u8, id[prefix.len..], stem))) return child;
	}
	return null;
}

pub fn command(arena: Allocator, found: Found, request: Request, terminal: []const u8) ![]const []const u8 {
	const entry = found.entry;
	var line = entry.exec;
	if (request.action.len > 0) line = for (entry.actions) |action| {
		if (std.mem.eql(u8, action.id, request.action)) break action.exec;
	} else return error.NoAppAction;

	var out: std.ArrayList([]const u8) = .empty;
	try out.appendSlice(arena, &scope);
	if (line.len == 0) {
		if (!entry.dbus) return error.BadExec;
		try out.appendSlice(arena, if (request.action.len > 0) &.{ "gapplication", "action", found.id, request.action } else &.{ "gapplication", "launch", found.id });
		if (request.uri.len > 0 and request.action.len == 0) try out.append(arena, request.uri);
		return out.items;
	}
	const words = try entrymod.argv(arena, line, .{ .path = request.path, .uri = request.uri, .icon = entry.icon, .name = entry.name, .file = found.path });
	if (entry.terminal) {
		if (terminal.len == 0) return error.NoTerminal;
		try out.appendSlice(arena, try entrymod.argv(arena, terminal, .{}));
		try out.append(arena, "-e");
	}
	try out.appendSlice(arena, words);
	if (request.uri.len > 0 and request.action.len == 0 and !entrymod.takesTarget(line)) try out.append(arena, if (request.path.len > 0) request.path else request.uri);
	return out.items;
}

const readable = [_][]const u8{ "env", "QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1", "GNOME_ACCESSIBILITY=1", "ACCESSIBILITY_ENABLED=1" };

pub fn withControls(arena: Allocator, argv: []const []const u8) ![]const []const u8 {
	return std.mem.concat(arena, []const u8, &.{ &readable, argv });
}

pub const Running = struct {
	allocator: Allocator,
	refs: std.atomic.Value(u32) = .init(2),
	code: std.atomic.Value(i32) = .init(-1),
	pid: i32 = 0,

	pub fn start(io: Io, allocator: Allocator, argv: []const []const u8) !*Running {
		const self = try allocator.create(Running);
		errdefer allocator.destroy(self);
		self.* = .{ .allocator = allocator };
		const child = try exec.spawn(io, .{ .argv = argv, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore });
		self.pid = child.id orelse 0;
		const thread = std.Thread.spawn(.{}, wait, .{ self, io, child }) catch {
			self.release();
			return self;
		};
		thread.detach();
		return self;
	}

	fn wait(self: *Running, io: Io, child: std.process.Child) void {
		var owned = child;
		const code: i32 = if (owned.wait(io)) |term| switch (term) {
			.exited => |status| status,
			else => 255,
		} else |_| 255;
		self.code.store(code, .release);
		self.release();
	}

	pub fn release(self: *Running) void {
		if (self.refs.fetchSub(1, .acq_rel) == 1) self.allocator.destroy(self);
	}
};

test "a scoped command carries the shared systemd prefix" {
	var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena_state.deinit();
	const argv = try scopedArgv(arena_state.allocator(), &.{ "/bin/echo", "hi" });
	for (&scope, argv[0..scope.len]) |want, got| try std.testing.expectEqualStrings(want, got);
	try std.testing.expectEqualStrings("/bin/echo", argv[scope.len]);
	try std.testing.expectEqualStrings("hi", argv[scope.len + 1]);
}

test "an app id finds the nearest entry, and a deleted one hides the rest" {
	const io = std.testing.io;
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	for ([_][]const u8{ "user", "system/kde" }) |dir| try tmp.dir.createDirPath(io, dir);
	try tmp.dir.writeFile(io, .{ .sub_path = "system/kde/view.desktop", .data = "[Desktop Entry]\nName=View\nExec=\"my view\" %f\nActions=new;\n[Desktop Action new]\nExec=view --new\n" });
	try tmp.dir.writeFile(io, .{ .sub_path = "system/top.desktop", .data = "[Desktop Entry]\nName=Top\nExec=top\nTerminal=true\n" });
	try tmp.dir.writeFile(io, .{ .sub_path = "system/gone.desktop", .data = "[Desktop Entry]\nName=Gone\nExec=gone\n" });
	try tmp.dir.writeFile(io, .{ .sub_path = "user/gone.desktop", .data = "[Desktop Entry]\nHidden=true\n" });
	const dirs = [_][]const u8{ try std.fmt.allocPrint(a, "{s}/user", .{root}), try std.fmt.allocPrint(a, "{s}/system", .{root}) };
	try std.testing.expectError(error.NoApp, find(io, a, &dirs, "gone"));
	try std.testing.expectError(error.NoApp, find(io, a, &dirs, "../top"));

	const view = try find(io, a, &dirs, "kde-view.desktop");
	const opened = try command(a, view, .{ .path = "/a b", .uri = "file:///a%20b" }, "");
	try std.testing.expectEqualStrings("my view", opened[scope.len]);
	try std.testing.expectEqualStrings("/a b", opened[scope.len + 1]);
	try std.testing.expectEqualStrings("--new", (try command(a, view, .{ .action = "new" }, ""))[scope.len + 1]);
	try std.testing.expectError(error.NoAppAction, command(a, view, .{ .action = "old" }, ""));

	const shown = try withControls(a, opened);
	try std.testing.expectEqualStrings("env", shown[0]);
	try std.testing.expectEqualStrings("my view", shown[readable.len + scope.len]);

	const top = try command(a, try find(io, a, &dirs, "top"), .{}, "ghostty +new-window");
	for ([_][]const u8{ "ghostty", "+new-window", "-e", "top" }, top[scope.len..]) |want, got| try std.testing.expectEqualStrings(want, got);
}
