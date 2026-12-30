const std = @import("std");
const exec = @import("exec.zig");
const paths = @import("paths.zig");

const Io = std.Io;

const player = "pw-play";

var warned: std.atomic.Value(bool) = .init(false);

const usual = "/usr/share/";

pub fn play(io: Io, chosen: []const u8) void {
	if (chosen.len == 0) return;
	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const path = if (std.mem.startsWith(u8, chosen, usual)) paths.shared(io, arena.allocator(), chosen[usual.len..]) orelse chosen else chosen;

	std.Io.Dir.cwd().access(io, path, .{}) catch |err| {
		warn(path, err);
		return;
	};

	exec.detach(io, &.{ player, path }) catch |err| warn(path, err);
}

fn warn(path: []const u8, err: anyerror) void {
	if (warned.swap(true, .monotonic)) return;
	std.debug.print("sound: cannot play {s}: {s}\n", .{ path, @errorName(err) });
}
