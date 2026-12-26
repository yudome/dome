const std = @import("std");
const json = @import("../text/json.zig");
const proc = @import("../sys/proc.zig");
const exec = @import("../sys/exec.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub fn request(io: Io, allocator: Allocator, command: []const u8) ![]u8 {
	if (proc.env(io, allocator, "HYPRLAND_INSTANCE_SIGNATURE")) |signature| {
		if (open(io, allocator, signature)) |stream| return talk(io, allocator, stream, command) else |_| {}
	}

	const signature = try findSignature(io, allocator);
	defer allocator.free(signature);

	return requestSigned(io, allocator, signature, command);
}

pub const Client = struct {
	id: []const u8,
	class: []const u8,
	title: []const u8,
	focused: bool,
	at: struct { x: i64, y: i64, w: i64, h: i64 },

	pub fn of(value: json.Value) ?Client {
		const at = json.listAt(value, "at");
		const size = json.listAt(value, "size");
		if (!json.flag(value, "mapped") or at.len != 2 or size.len != 2) return null;
		return .{
			.id = json.textAt(value, "address"),
			.class = json.textAt(value, "class"),
			.title = json.textAt(value, "title"),
			.focused = json.integer(json.field(value, "focusHistoryID")) == 0,
			.at = .{ .x = json.integer(at[0]), .y = json.integer(at[1]), .w = json.integer(size[0]), .h = json.integer(size[1]) },
		};
	}
};

pub fn clients(io: Io, arena: Allocator) ![]const json.Value {
	return switch ((try json.parse(arena, try request(io, arena, "j/clients"))).value) {
		.array => |list| list.items,
		else => error.NoWindows,
	};
}

pub fn locked(io: Io, allocator: Allocator) bool {
	const body = request(io, allocator, "j/locked") catch return false;
	defer allocator.free(body);
	return std.mem.indexOf(u8, body, "\"locked\": true") != null;
}

pub fn findSignature(io: Io, allocator: Allocator) ![]const u8 {
	if (proc.env(io, allocator, "HYPRLAND_INSTANCE_SIGNATURE")) |value| {
		if (socketLive(io, allocator, value)) return allocator.dupe(u8, value);
	}

	const runtime = proc.runtimeDir(io, allocator);
	const dir_path = try std.fmt.allocPrint(allocator, "{s}/hypr", .{runtime});
	defer allocator.free(dir_path);

	return newestSignature(io, allocator, dir_path);
}

fn socketLive(io: Io, allocator: Allocator, signature: []const u8) bool {
	const runtime = proc.runtimeDir(io, allocator);
	const path = std.fmt.allocPrint(allocator, "{s}/hypr/{s}/.socket.sock", .{ runtime, signature }) catch return false;
	defer allocator.free(path);

	return connects(io, path);
}

fn connects(io: Io, path: []const u8) bool {
	const address = std.Io.net.UnixAddress.init(path) catch return false;
	const stream = address.connect(io) catch return false;
	stream.close(io);

	return true;
}

fn newestSignature(io: Io, allocator: Allocator, base: []const u8) ![]const u8 {
	var dir = std.Io.Dir.cwd().openDir(io, base, .{ .iterate = true }) catch return error.NoHyprland;
	defer dir.close(io);

	var iterator = dir.iterate();
	var live: ?[]u8 = null;
	var live_time: i96 = std.math.minInt(i96);
	var any: ?[]u8 = null;
	var any_time: i96 = std.math.minInt(i96);
	errdefer {
		if (live) |value| allocator.free(value);
		if (any) |value| allocator.free(value);
	}

	while (iterator.next(io) catch null) |entry| {
		if (entry.kind != .directory) continue;

		const socket = try std.fmt.allocPrint(allocator, "{s}/{s}/.socket.sock", .{ base, entry.name });
		const stat = std.Io.Dir.cwd().statFile(io, socket, .{}) catch {
			allocator.free(socket);
			continue;
		};
		const alive = connects(io, socket);
		allocator.free(socket);

		if (alive and stat.mtime.nanoseconds > live_time) {
			if (live) |value| allocator.free(value);
			live = try allocator.dupe(u8, entry.name);
			live_time = stat.mtime.nanoseconds;
		}

		if (any == null or stat.mtime.nanoseconds > any_time) {
			if (any) |value| allocator.free(value);
			any = try allocator.dupe(u8, entry.name);
			any_time = stat.mtime.nanoseconds;
		}
	}

	if (live) |value| {
		if (any) |other| allocator.free(other);
		return value;
	}

	return any orelse error.NoHyprland;
}

test "the newest live instance wins over a stale one" {
	const io = std.testing.io;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const base = try std.fmt.allocPrint(std.testing.allocator, ".zig-cache/tmp/{s}/hypr", .{tmp.sub_path});
	defer std.testing.allocator.free(base);

	var live_server: ?std.Io.net.Server = null;
	defer if (live_server) |*server| server.deinit(io);

	for ([_][]const u8{ "stale", "live", "quiet" }, 0..) |name, at| {
		const dir_path = try std.fmt.allocPrint(std.testing.allocator, "{s}/{s}", .{ base, name });
		defer std.testing.allocator.free(dir_path);
		try std.Io.Dir.cwd().createDirPath(io, dir_path);

		if (at == 2) continue;

		const socket = try std.fmt.allocPrint(std.testing.allocator, "{s}/.socket.sock", .{dir_path});
		defer std.testing.allocator.free(socket);

		if (at == 1) {
			const address = try std.Io.net.UnixAddress.init(socket);
			live_server = try address.listen(io, .{});
			continue;
		}

		var file = try std.Io.Dir.cwd().createFile(io, socket, .{});
		try file.setTimestamps(io, .{ .modify_timestamp = .{ .new = .{ .nanoseconds = std.math.maxInt(i64) } } });
		file.close(io);
	}

	const picked = try newestSignature(io, std.testing.allocator, base);
	defer std.testing.allocator.free(picked);

	try std.testing.expectEqualStrings("live", picked);
}

pub fn requestSigned(io: Io, allocator: Allocator, signature: []const u8, command: []const u8) ![]u8 {
	return talk(io, allocator, try open(io, allocator, signature), command);
}

fn open(io: Io, allocator: Allocator, signature: []const u8) !std.Io.net.Stream {
	const runtime = proc.runtimeDir(io, allocator);
	const path = try std.fmt.allocPrint(allocator, "{s}/hypr/{s}/.socket.sock", .{ runtime, signature });
	defer allocator.free(path);

	const address = try std.Io.net.UnixAddress.init(path);
	return address.connect(io);
}

fn talk(io: Io, allocator: Allocator, stream: std.Io.net.Stream, command: []const u8) ![]u8 {
	defer stream.close(io);

	var write_buffer: [256]u8 = undefined;
	var writer = std.Io.net.Stream.Writer.init(stream, io, &write_buffer);
	try writer.interface.writeAll(command);
	try writer.interface.flush();

	var read_buffer: [8192]u8 = undefined;
	var reader = std.Io.net.Stream.Reader.init(stream, io, &read_buffer);

	var out: std.ArrayList(u8) = .empty;
	errdefer out.deinit(allocator);

	var chunk: [8192]u8 = undefined;
	while (true) {
		const count = reader.interface.readSliceShort(&chunk) catch break;
		if (count == 0) break;
		if (out.items.len + count > 1024 * 1024) break;
		try out.appendSlice(allocator, chunk[0..count]);
	}

	return out.toOwnedSlice(allocator);
}

pub fn ctl(io: Io, allocator: Allocator, args: []const []const u8) !exec.Result {
	const signature = try findSignature(io, allocator);
	defer allocator.free(signature);

	const argv = try allocator.alloc([]const u8, args.len + 3);
	defer allocator.free(argv);
	argv[0] = "hyprctl";
	argv[1] = "--instance";
	argv[2] = signature;
	@memcpy(argv[3..], args);

	return exec.run(io, allocator, argv);
}

pub fn windowDrag(io: Io, allocator: Allocator, on: bool) !void {
	const result = try ctl(io, allocator, &.{ "eval", if (on) "require('binds.actions').windowDrag(true)" else "require('binds.actions').windowDrag(false)" });
	defer result.deinit(allocator);
	if (result.code != 0 or std.mem.startsWith(u8, result.out, "error")) return error.NotSwitched;
}

pub fn monitorPath(io: Io, allocator: Allocator) ?[]u8 {
	const signature = findSignature(io, allocator) catch return null;
	defer allocator.free(signature);

	const runtime = proc.runtimeDir(io, allocator);
	return std.fmt.allocPrint(allocator, "{s}/hypr/{s}/.socket2.sock", .{ runtime, signature }) catch null;
}

pub fn usingLua(io: Io, allocator: Allocator) bool {
	const override = proc.env(io, allocator, "XDG_CONFIG_HOME");

	const base = override orelse
		(std.fmt.allocPrint(allocator, "{s}/.config", .{proc.home(io, allocator)}) catch return false);
	defer if (override == null) allocator.free(base);

	const path = std.fmt.allocPrint(allocator, "{s}/hypr/hyprland.lua", .{base}) catch return false;
	defer allocator.free(path);

	return proc.exists(io, path);
}
