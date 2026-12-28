const std = @import("std");
const clipboard = @import("../../lib/sys/clipboard.zig");
const exec = @import("../../lib/sys/exec.zig");
const json = @import("../../lib/text/json.zig");
const sock = @import("../../lib/sys/sock.zig");

const linux = std.os.linux;
const Allocator = std.mem.Allocator;
const Io = std.Io;

const Given = struct { image: bool, data: []const u8, used: usize };

fn given(allocator: Allocator, heard: []const u8) !?Given {
	const end = std.mem.indexOfScalar(u8, heard, '\n') orelse return if (heard.len > 4096) error.TooLong else null;
	const parsed = try json.parse(allocator, heard[0..end]);
	defer parsed.deinit();
	const len = std.math.cast(usize, json.integer(json.field(parsed.value, "len"))) orelse return error.BadLength;
	if (len > clipboard.decode_limit) return error.TooLong;
	if (heard.len < end + 1 + len) return null;
	return .{ .image = std.mem.eql(u8, json.textAt(parsed.value, "kind"), "image"), .data = heard[end + 1 ..][0..len], .used = end + 1 + len };
}

pub fn main(io: Io, allocator: Allocator) !void {
	var watch = try exec.spawn(io, .{ .argv = &.{ "wl-paste", "--watch", "echo" }, .stdin = .ignore, .stdout = .pipe, .stderr = .ignore });
	defer watch.kill(io);
	const changes = watch.stdout.?.handle;
	var heard: std.ArrayListUnmanaged(u8) = .empty;
	defer heard.deinit(allocator);
	const buffer = try allocator.alloc(u8, 64 << 10);
	defer allocator.free(buffer);
	var last: ?u64 = null;
	var first = true;
	while (true) {
		var fds = [_]linux.pollfd{ .{ .fd = 0, .events = linux.POLL.IN, .revents = 0 }, .{ .fd = changes, .events = linux.POLL.IN, .revents = 0 } };
		_ = linux.poll(&fds, fds.len, -1);
		if (fds[0].revents != 0) {
			const n = linux.read(0, buffer.ptr, buffer.len);
			if (sock.failed(n) or n == 0) return;
			try heard.appendSlice(allocator, buffer[0..n]);
			while (try given(allocator, heard.items)) |new| {
				last = std.hash.Wyhash.hash(0, new.data);
				if (new.image) clipboard.copyImage(io, new.data) else clipboard.copy(io, new.data);
				heard.replaceRangeAssumeCapacity(0, new.used, &.{});
			}
		}
		if (fds[1].revents != 0) {
			const n = linux.read(changes, buffer.ptr, buffer.len);
			if (sock.failed(n) or n == 0) return error.NoClipboard;
			if (first) {
				first = false;
				continue;
			}
			var arena: std.heap.ArenaAllocator = .init(allocator);
			defer arena.deinit();
			const now = clipboard.share(io, arena.allocator()) catch continue orelse continue;
			const hash = std.hash.Wyhash.hash(0, now.data);
			if (last == hash) continue;
			last = hash;
			var text: [128]u8 = undefined;
			try sock.writeAll(1, try std.fmt.bufPrint(&text, "{{\"clip\":{{\"kind\":\"{s}\",\"len\":{d}}}}}\n", .{ now.kind, now.data.len }));
			try sock.writeAll(1, now.data);
		}
	}
}

test "a copy is taken only once it is whole and never too big" {
	const a = std.testing.allocator;
	try std.testing.expectEqual(@as(?Given, null), try given(a, "{\"kind\":\"text\",\"len\":5}\nab"));
	const got = (try given(a, "{\"kind\":\"text\",\"len\":2}\nabcd")).?;
	try std.testing.expectEqualStrings("ab", got.data);
	try std.testing.expect(!got.image and got.used == 26);
	try std.testing.expectError(error.TooLong, given(a, "{\"kind\":\"image\",\"len\":99999999}\n"));
	try std.testing.expectError(error.BadLength, given(a, "{\"kind\":\"image\",\"len\":-1}\n"));
}
