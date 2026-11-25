const std = @import("std");
const Io = std.Io;

pub const Report = struct {
    code: u8,
    stdout: []u8,
    stderr: []u8,
};

pub fn exitCode(term: std.process.Child.Term) u8 {
    return switch (term) {
        .exited => |c| c,
        .signal, .stopped => |s| 128 +| @as(u8, @truncate(@backingInt(s))),
        .unknown => 255,
    };
}

pub fn capture(io: Io, gpa: std.mem.Allocator, argv: []const []const u8, cwd: ?[]const u8, limit: usize) !Report {
    const r = std.process.run(gpa, io, .{
        .argv = argv,
        .cwd = if (cwd) |d| .{ .path = d } else .inherit,
        .stdout_limit = .limited(limit),
        .stderr_limit = .limited(limit),
    }) catch |e| switch (e) {
        error.FileNotFound => return .{ .code = 127, .stdout = &.{}, .stderr = try gpa.dupe(u8, "command not found") },
        error.OutOfMemory => return error.OutOfMemory,
        else => return error.SpawnFailed,
    };
    return .{ .code = exitCode(r.term), .stdout = r.stdout, .stderr = r.stderr };
}
