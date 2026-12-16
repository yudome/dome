const std = @import("std");
const exec = @import("exec.zig");

const Io = std.Io;

const player = "pw-play";

var warned: std.atomic.Value(bool) = .init(false);

pub fn play(io: Io, path: []const u8) void {
	if (path.len == 0) return;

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
