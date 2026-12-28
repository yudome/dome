const std = @import("std");
const wallmod = @import("../lib/media/wallpaper.zig");

const Io = std.Io;

const sizes = [_][2]c_int{ .{ 1920, 1080 }, .{ 2560, 1440 }, .{ 3840, 2160 } };

/// `yudae bench wallpaper <file>...`: image decode time per output size, and how long the still
/// pick of a video takes.
pub fn run(io: Io, args: []const []const u8) !void {
	if (args.len < 2) {
		std.debug.print("usage: yudae bench wallpaper <image|video>...\n", .{});
		std.process.exit(2);
	}

	for (args[1..]) |path| {
		const z = try std.heap.smp_allocator.dupeSentinel(u8, path, 0);
		defer std.heap.smp_allocator.free(z);

		if (wallmod.isVideo(z)) {
			const start = Io.Clock.awake.now(io);
			if (wallmod.analyse(z)) |pick| {
				const ms = @as(f64, @floatFromInt(start.durationTo(Io.Clock.awake.now(io)).nanoseconds)) / 1e6;
				std.debug.print("{s}  still pick {d:.3}s  settle {d}ms  curve {d}  {d} frames  {d:.0} ms\n", .{ std.fs.path.basename(path), pick.frame, pick.settle_ms, pick.curve, pick.frames, ms });
			}
			continue;
		}

		for (sizes) |size| {
			var best: f64 = std.math.inf(f64);
			var got: [2]c_int = .{ 0, 0 };
			for (0..5) |_| {
				const start = Io.Clock.awake.now(io);
				const dims = wallmod.decodeOnce(z, size[0], size[1]) orelse break;
				const ms = @as(f64, @floatFromInt(start.durationTo(Io.Clock.awake.now(io)).nanoseconds)) / 1e6;
				best = @min(best, ms);
				got = dims;
			}
			if (got[0] == 0) {
				std.debug.print("{s}  decode failed\n", .{std.fs.path.basename(path)});
				break;
			}
			std.debug.print("{s}  for {d}x{d}  decoded {d}x{d}  {d:.1} ms\n", .{ std.fs.path.basename(path), size[0], size[1], got[0], got[1], best });
		}
	}
}
