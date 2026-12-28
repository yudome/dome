const std = @import("std");
const sock = @import("../../lib/sys/sock.zig");

const linux = std.os.linux;

const Loud = opaque {};
extern fn loud_open(bitrate: c_int) ?*Loud;
extern fn loud_quiet(bitrate: c_int) ?*Loud;
extern fn loud_next(l: *Loud, wait_ms: c_int, bytes: *[*]const u8, len: *usize, at: *i64) c_int;
extern fn loud_encode(l: *Loud, samples: [*]const f32, bytes: *[*]const u8, len: *usize) c_int;
extern fn loud_close(l: *Loud) void;

const bitrate = 128_000;

fn over() bool {
	var fds = [_]linux.pollfd{.{ .fd = 0, .events = linux.POLL.IN, .revents = 0 }};
	if (linux.poll(&fds, 1, 0) == 0) return false;
	var heard: [256]u8 = undefined;
	const n = linux.read(0, &heard, heard.len);
	return n == 0 or sock.failed(n);
}

pub fn main() !void {
	const l = loud_open(bitrate) orelse {
		try sock.writeAll(1, "{\"trouble\":\"NoSound\"}\n");
		return error.NoSound;
	};
	defer loud_close(l);
	var n: u64 = 0;
	while (!over()) {
		var bytes: [*]const u8 = undefined;
		var len: usize = 0;
		var at: i64 = 0;
		const got = loud_next(l, 200, &bytes, &len, &at);
		if (got < 0) return error.SoundFailed;
		if (got == 0) continue;
		n += 1;
		var text: [128]u8 = undefined;
		try sock.writeAll(1, try std.fmt.bufPrint(&text, "{{\"sound\":{{\"n\":{d},\"at\":{d},\"len\":{d}}}}}\n", .{ n, at, len }));
		try sock.writeAll(1, bytes[0..len]);
	}
}

test "10 ms of sound become one small packet" {
	const l = loud_quiet(bitrate) orelse return error.SkipZigTest;
	defer loud_close(l);
	var samples: [480 * 2]f32 = undefined;
	for (&samples, 0..) |*s, i| s.* = @sin(@as(f32, @floatFromInt(i / 2)) * 0.0576) * 0.5;
	for (0..5) |_| {
		var bytes: [*]const u8 = undefined;
		var len: usize = 0;
		try std.testing.expectEqual(@as(c_int, 1), loud_encode(l, &samples, &bytes, &len));
		try std.testing.expect(len > 10 and len < 1200);
	}
}
