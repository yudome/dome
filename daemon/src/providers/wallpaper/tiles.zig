const std = @import("std");
const sock = @import("../../lib/sys/sock.zig");
const proc = @import("../../lib/sys/proc.zig");

const linux = std.os.linux;
const max_side = 4096;

extern fn wr_tile(path: [*:0]const u8, w: c_int, h: c_int, dst: [*]u8) c_int;

pub const Request = struct { w: u16, h: u16, path: []const u8 };

pub fn parse(line: []const u8) ?Request {
	var words = std.mem.splitScalar(u8, line, ' ');
	const w = std.fmt.parseInt(u16, words.next() orelse return null, 10) catch return null;
	const h = std.fmt.parseInt(u16, words.next() orelse return null, 10) catch return null;
	const file = words.rest();
	if (w == 0 or h == 0 or w > max_side or h > max_side) return null;
	if (file.len == 0 or file[0] != '/' or std.mem.indexOfScalar(u8, file, 0) != null) return null;
	return .{ .w = w, .h = h, .path = file };
}

pub fn path(io: std.Io, allocator: std.mem.Allocator) ![]u8 {
	return std.fmt.allocPrint(allocator, "{s}/yudaemond-tiles.sock", .{proc.runtimeDir(io, allocator)});
}

pub fn start(io: std.Io, allocator: std.mem.Allocator) !void {
	const server = try sock.Server.init(try path(io, allocator));
	const thread = try std.Thread.spawn(.{}, accept, .{server});
	thread.detach();
}

fn accept(server: sock.Server) void {
	while (true) {
		const fd = server.accept() catch continue;
		const timeout: linux.timeval = .{ .sec = 5, .usec = 0 };
		_ = linux.setsockopt(fd, linux.SOL.SOCKET, linux.SO.SNDTIMEO, std.mem.asBytes(&timeout), @sizeOf(linux.timeval));
		_ = linux.setsockopt(fd, linux.SOL.SOCKET, linux.SO.RCVTIMEO, std.mem.asBytes(&timeout), @sizeOf(linux.timeval));
		const thread = std.Thread.spawn(.{}, serve, .{fd}) catch {
			_ = linux.close(fd);
			continue;
		};
		thread.detach();
	}
}

fn serve(fd: i32) void {
	defer _ = linux.close(fd);
	const allocator = std.heap.smp_allocator;

	var buffer: [4096]u8 = undefined;
	var connection: sock.Connection = .{ .fd = fd, .buffer = &buffer };
	const line = (connection.readLine() catch return) orelse return;
	const request = parse(line) orelse return sock.writeAll(fd, "0 0\n") catch {};

	const name = allocator.dupeSentinel(u8, request.path, 0) catch return;
	defer allocator.free(name);
	const pixels = allocator.alloc(u8, @as(usize, request.w) * request.h * 4) catch return;
	defer allocator.free(pixels);

	if (wr_tile(name, request.w, request.h, pixels.ptr) != 0) return sock.writeAll(fd, "0 0\n") catch {};

	var head: [32]u8 = undefined;
	sock.writeAll(fd, std.fmt.bufPrint(&head, "{d} {d}\n", .{ request.w, request.h }) catch return) catch return;
	sock.writeAll(fd, pixels) catch return;
}

test "tile requests take a bounded size and an absolute path" {
	const ok = parse("682 384 /home/user/Pictures/a b.jpg").?;
	try std.testing.expectEqual(@as(u16, 682), ok.w);
	try std.testing.expectEqual(@as(u16, 384), ok.h);
	try std.testing.expectEqualStrings("/home/user/Pictures/a b.jpg", ok.path);
	try std.testing.expect(parse("0 10 /a.jpg") == null);
	try std.testing.expect(parse("5000 10 /a.jpg") == null);
	try std.testing.expect(parse("10 10 a.jpg") == null);
	try std.testing.expect(parse("10 /a.jpg") == null);
	try std.testing.expect(parse("x 10 /a.jpg") == null);
}
