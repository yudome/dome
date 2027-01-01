const std = @import("std");
const json = @import("../../lib/text/json.zig");
const fmt = @import("../../lib/text/fmt.zig");
const proc = @import("../../lib/sys/proc.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const sock = @import("../../lib/sys/sock.zig");
const vsock = @import("vsock.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const environment =
	"export XDG_RUNTIME_DIR=/run/user/1000; " ++
	"export WAYLAND_DISPLAY=$(basename $(ls /run/user/1000/wayland-* 2>/dev/null | grep -v '\\.lock$' | head -1)); " ++
	"export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1); ";

pub fn env(sandbox: bool) []const u8 {
	return if (sandbox) environment else "/home/user/dotfiles/vm/guest/yudae-wl ";
}

/// One guest exec reply holds at most 32 MiB of JSON, and one shell argument 128 KiB, so files
/// travel in pieces: 8 MiB out of the guest, 64 KiB into it.
const pull_piece = 8 * 1024 * 1024;
const push_piece = 64 * 1024;
const max_transfer = 2 * 1024 * 1024 * 1024;

pub fn safePath(path: []const u8) bool {
	if (path.len == 0 or path.len > 256) return false;
	if (std.mem.indexOfScalar(u8, path, '\'') != null) return false;
	return path[0] == '/';
}

pub fn exec(io: Io, allocator: Allocator, target: vsock.Target, argv: []const []const u8) !vsock.Result {
	return retry(vsock.exec, .{ io, allocator, target, argv });
}

pub fn state(io: Io, allocator: Allocator, target: vsock.Target) ![]u8 {
	return retry(vsock.state, .{ io, allocator, target });
}

fn retry(comptime action: anytype, args: anytype) @typeInfo(@TypeOf(action)).@"fn".return_type.? {
	var attempts: usize = 0;
	while (attempts < 40) : (attempts += 1) {
		if (@call(.auto, action, args)) |value| return value else |err| {
			if (err != error.ConnectFailed and err != error.SocketFailed) return err;
		}
		sleep.ms(50);
	}
	return error.ConnectFailed;
}

pub fn push(io: Io, allocator: Allocator, target: vsock.Target, path: []const u8, to: []const u8) ![]u8 {
	if (!safePath(to)) return error.BadPath;

	var file = try std.Io.Dir.cwd().openFile(io, path, .{});
	defer file.close(io);
	const size = (try file.stat(io)).size;
	if (size > max_transfer) return error.TooLarge;

	var buffer: [8192]u8 = undefined;
	var reader = file.reader(io, &buffer);

	const encoder = std.base64.standard.Encoder;
	var offset: usize = 0;
	while (true) {
		var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
		defer arena.deinit();
		const scratch = arena.allocator();

		const piece = try scratch.alloc(u8, push_piece);
		const count = try reader.interface.readSliceShort(piece);
		if (count == 0 and offset > 0) break;
		if (offset + count > max_transfer) return error.TooLarge;

		const encoded = try scratch.alloc(u8, encoder.calcSize(count));
		_ = encoder.encode(encoded, piece[0..count]);

		const command = try std.fmt.allocPrint(scratch, "printf %s '{s}' | base64 -d {s} '{s}'", .{ encoded, if (offset == 0) ">" else ">>", to });
		const result = try exec(io, scratch, target, &.{ "sh", "-lc", command });
		if (result.code != 0) return error.PushFailed;

		offset += count;
		if (count < push_piece) break;
	}

	return std.fmt.allocPrint(allocator, "{{\"path\":\"{s}\",\"bytes\":{d}}}", .{ to, offset });
}

pub fn pull(io: Io, allocator: Allocator, target: vsock.Target, path: []const u8, to: []const u8) ![]u8 {
	if (!safePath(path) or !safePath(to)) return error.BadPath;

	const sized = try exec(io, allocator, target, &.{ "sh", "-lc", try std.fmt.allocPrint(allocator, "stat -c %s '{s}'", .{path}) });
	if (sized.code != 0) return error.PullFailed;
	const size = std.fmt.parseInt(usize, std.mem.trim(u8, sized.out, " \r\n"), 10) catch return error.PullFailed;
	if (size > max_transfer) return error.TooLarge;

	try std.Io.Dir.cwd().createDirPath(io, std.fs.path.dirname(to) orelse ".");
	var file = try std.Io.Dir.cwd().createFile(io, to, .{ .truncate = true });
	defer file.close(io);

	const decoder = std.base64.standard.Decoder;
	var offset: usize = 0;
	while (offset < size) : (offset += pull_piece) {
		var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
		defer arena.deinit();
		const scratch = arena.allocator();

		const command = try std.fmt.allocPrint(scratch, "dd if='{s}' iflag=skip_bytes,count_bytes skip={d} count={d} status=none | base64 -w0", .{ path, offset, pull_piece });
		const result = try exec(io, scratch, target, &.{ "sh", "-lc", command });
		if (result.code != 0) return error.PullFailed;

		const text = std.mem.trim(u8, result.out, " \r\n");
		const bytes = try scratch.alloc(u8, try decoder.calcSizeForSlice(text));
		try decoder.decode(bytes, text);
		try file.writeStreamingAll(io, bytes);
	}

	return std.fmt.allocPrint(allocator, "{{\"path\":\"{s}\",\"bytes\":{d}}}", .{ to, size });
}

const Layout = struct { factor: f64, size: [2]u32 };

pub fn decodeBase64(allocator: Allocator, text: []const u8) ![]u8 {
	const decoder = std.base64.standard.Decoder;
	const bytes = try allocator.alloc(u8, try decoder.calcSizeForSlice(text));
	errdefer allocator.free(bytes);
	try decoder.decode(bytes, text);
	return bytes;
}

fn layoutOf(allocator: Allocator, monitors: []const u8) !Layout {
	const parsed = try json.parse(allocator, monitors);
	var factor: f64 = 0;
	var low = [2]f64{ 0, 0 };
	var high = [2]f64{ 0, 0 };
	for (json.list(parsed.value)) |monitor| {
		const scale = json.numberAt(monitor, "scale");
		if (scale <= 0) continue;
		var size = [2]f64{ @round(json.numberAt(monitor, "width") / scale), @round(json.numberAt(monitor, "height") / scale) };
		if (@mod(json.integer(json.field(monitor, "transform")), 2) == 1) std.mem.swap(f64, &size[0], &size[1]);
		const at = [2]f64{ json.numberAt(monitor, "x"), json.numberAt(monitor, "y") };
		const first = factor == 0;
		if (first) factor = json.numberAt(monitor, "width") / @round(json.numberAt(monitor, "width") / scale);
		for (0..2) |axis| {
			low[axis] = if (first) at[axis] else @min(low[axis], at[axis]);
			high[axis] = if (first) at[axis] + size[axis] else @max(high[axis], at[axis] + size[axis]);
		}
	}
	if (factor == 0) return error.NoMonitor;
	return .{ .factor = factor, .size = .{
		@intFromFloat(@round((high[0] - low[0]) * factor)),
		@intFromFloat(@round((high[1] - low[1]) * factor)),
	} };
}

fn layout(io: Io, allocator: Allocator, target: vsock.Target, prefix: []const u8) !Layout {
	const result = try exec(io, allocator, target, &.{ "sh", "-lc", try std.fmt.allocPrint(allocator, "{s}hyprctl monitors -j", .{prefix}) });
	if (result.code != 0) return error.NoMonitor;
	return layoutOf(allocator, result.out);
}

pub fn screenSize(io: Io, allocator: Allocator, target: vsock.Target, prefix: []const u8) ![2]u32 {
	return (try layout(io, allocator, target, prefix)).size;
}

pub fn screenshot(io: Io, allocator: Allocator, target: vsock.Target, prefix: []const u8, path: []const u8) !void {
	var attempts: usize = 0;
	var stalls: usize = 0;
	var text: []const u8 = "";

	while (attempts < 40) : (attempts += 1) {
		const factor: ?f64 = if (layout(io, allocator, target, prefix)) |found| found.factor else |_| null;

		if (factor) |value| {
			const command = try std.fmt.allocPrint(allocator, "set -o pipefail; {s}timeout 3 grim -s {d} - 2>/dev/null | base64 -w0", .{ prefix, value });
			const result = exec(io, allocator, target, &.{ "sh", "-lc", command }) catch null;
			if (result) |shot| {
				if (shot.code == 124) {
					stalls += 1;
					if (stalls >= 3) return error.ScreenshotStalled;
				}
				if (shot.code == 0) {
					const trimmed = std.mem.trim(u8, shot.out, " \r\n");
					if (trimmed.len > 0) {
						text = trimmed;
						break;
					}
				}
			}
		}

		sleep.ms(250);
	}

	if (text.len == 0) return error.ScreenshotFailed;

	const bytes = try decodeBase64(allocator, text);
	defer allocator.free(bytes);

	if (bytes.len < 8 or !std.mem.eql(u8, bytes[1..4], "PNG")) return error.ScreenshotFailed;
	try proc.writeFile(io, path, bytes);
}

pub fn wait(io: Io, allocator: Allocator, target: vsock.Target, until: []const u8, timeout: i64) ![]u8 {
	const start = fmt.nowMs(io);
	var waited: i64 = 0;

	while (fmt.nowMs(io) - start < timeout) {
		waited = fmt.nowMs(io) - start;

		if (std.mem.eql(u8, until, "guest")) {
			if (vsock.state(io, allocator, target)) |_| {
				return std.fmt.allocPrint(allocator, "{{\"waited\":{d}}}", .{waited});
			} else |_| {}
		} else if (std.mem.startsWith(u8, until, "exec:")) {
			const command = until["exec:".len..];
			const result = vsock.exec(io, allocator, target, &.{ "sh", "-lc", command }) catch null;

			if (result) |value| {
				if (value.code == 0) return std.fmt.allocPrint(allocator, "{{\"waited\":{d},\"out\":\"ok\"}}", .{waited});
			}
		} else if (std.mem.startsWith(u8, until, "sleep:")) {
			const ms = std.fmt.parseInt(i64, until["sleep:".len..], 10) catch 0;
			sleep.ms(@intCast(@max(ms, 0)));
			return std.fmt.allocPrint(allocator, "{{\"waited\":{d}}}", .{ms});
		} else {
			if (vsock.state(io, allocator, target)) |body| {
				if (std.mem.indexOf(u8, body, until) != null) return std.fmt.allocPrint(allocator, "{{\"waited\":{d}}}", .{waited});
			} else |_| {}
		}

		sleep.ms(100);
	}

	return error.Timeout;
}

test "guest paths must be absolute and quote free and the env matches the backend" {
	try std.testing.expect(safePath("/tmp/a.png"));
	try std.testing.expect(!safePath("tmp/a.png"));
	try std.testing.expect(!safePath("/tmp/it's.png"));
	try std.testing.expect(!safePath(""));
	try std.testing.expect(std.mem.startsWith(u8, env(true), "export XDG_RUNTIME_DIR="));
	try std.testing.expect(std.mem.endsWith(u8, env(false), "yudae-wl "));
}

test "wait for a sleep returns without touching the guest" {
	const out = try wait(std.testing.io, std.testing.allocator, .{ .cid = 0 }, "sleep:0", 1000);
	defer std.testing.allocator.free(out);
	try std.testing.expectEqualStrings("{\"waited\":0}", out);
}

const Host = struct {
	server: sock.Server,
	pieces: usize = 0,

	fn serve(self: *Host) void {
		while (true) {
			const fd = self.server.accept() catch return;
			defer _ = std.os.linux.close(fd);
			var buffer: [256 * 1024]u8 = undefined;
			var connection: sock.Connection = .{ .fd = fd, .buffer = &buffer };
			const line = (connection.readLine() catch return) orelse return;
			if (std.mem.indexOf(u8, line, "\"stop\"") != null) return;
			self.pieces += 1;
			connection.writeLine("{\"ok\":true,\"code\":0,\"out\":\"\",\"err\":\"\"}") catch return;
		}
	}
};

test "a push keeps nothing from one piece to the next" {
	const io = std.testing.io;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const pieces = 5;
	const body = try std.testing.allocator.alloc(u8, pieces * push_piece - 1);
	defer std.testing.allocator.free(body);
	@memset(body, 'a');
	try tmp.dir.writeFile(io, .{ .sub_path = "big", .data = body });

	const path = try std.fmt.allocPrint(std.testing.allocator, ".zig-cache/tmp/{s}/big", .{tmp.sub_path});
	defer std.testing.allocator.free(path);
	const address = try std.fmt.allocPrint(std.testing.allocator, "/tmp/yudae-push-{d}", .{std.os.linux.getpid()});
	defer std.testing.allocator.free(address);
	defer std.Io.Dir.cwd().deleteFile(io, address) catch {};

	var host: Host = .{ .server = try sock.Server.init(address) };
	const thread = try std.Thread.spawn(.{ .stack_size = 1024 * 1024 }, Host.serve, .{&host});
	const target: vsock.Target = .{ .path = address };

	var space: [1024]u8 = undefined;
	var small = std.heap.FixedBufferAllocator.init(&space);
	const out = push(io, small.allocator(), target, path, "/tmp/big");
	if (vsock.exec(io, std.testing.allocator, target, &.{"stop"})) |result| result.deinit(std.testing.allocator) else |_| {}
	thread.join();
	host.server.close();

	const want = try std.fmt.allocPrint(std.testing.allocator, "{{\"path\":\"/tmp/big\",\"bytes\":{d}}}", .{body.len});
	defer std.testing.allocator.free(want);
	try std.testing.expectEqualStrings(want, try out);
	try std.testing.expectEqual(@as(usize, pieces), host.pieces);
}

test "push refuses a relative destination before reading anything" {
	try std.testing.expectError(error.BadPath, push(std.testing.io, std.testing.allocator, .{ .cid = 0 }, "/nonexistent", "rel"));
	try std.testing.expectError(error.BadPath, pull(std.testing.io, std.testing.allocator, .{ .cid = 0 }, "/a", "rel"));
}

test "screen size covers every monitor in screenshot pixels" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const one = try layoutOf(a, "[{\"x\":0,\"y\":0,\"width\":2560,\"height\":1440,\"scale\":1.00,\"transform\":0}]");
	try std.testing.expectEqual([2]u32{ 2560, 1440 }, one.size);

	const two = try layoutOf(a, "[{\"x\":0,\"y\":0,\"width\":2560,\"height\":1440,\"scale\":1.6,\"transform\":0},{\"x\":1600,\"y\":0,\"width\":1200,\"height\":896,\"scale\":1.0,\"transform\":1}]");
	try std.testing.expectEqual([2]u32{ 3994, 1920 }, two.size);

	try std.testing.expectError(error.NoMonitor, layoutOf(a, "[]"));
}
