const std = @import("std");
const proc = @import("../../lib/sys/proc.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

pub const Budget = struct {
	mem_mb: u32,
	cores: u32,
};

pub fn fits(limit: Budget, used: Budget, gl_used: usize, want: Budget, gl: bool) error{ BudgetFull, GlBudgetFull }!void {
	if (used.mem_mb + want.mem_mb > limit.mem_mb) return error.BudgetFull;
	if (used.cores + want.cores > limit.cores) return error.BudgetFull;
	if (gl and gl_used >= @max(limit.cores / 2, 1)) return error.GlBudgetFull;
}

pub fn held(size: Budget, parked: bool, rss_kb: u64) Budget {
	if (!parked) return size;
	return .{ .mem_mb = @intCast(@min(size.mem_mb, rss_kb / 1024)), .cores = 0 };
}

pub fn detect(io: Io, allocator: Allocator, vms_mb: u64) Budget {
	const body = proc.readFile(io, allocator, "/proc/meminfo") catch "";
	defer allocator.free(body);

	const total_mb = fieldMb(body, "MemTotal:");
	const available_mb = fieldMb(body, "MemAvailable:") +| @as(u32, @intCast(@min(vms_mb, total_mb)));
	const cpus = std.Thread.getCpuCount() catch 1;

	// A VM can grow to its full size. Budget against what the host can give now
	// (three quarters of MemAvailable), never under half of the installed RAM:
	// a 1 GB host reserve is kept for the daemon and the desktop.
	return .{
		.mem_mb = memMb(total_mb, available_mb),
		.cores = @max(@as(u32, @intCast(cpus)), 1),
	};
}

fn memMb(total_mb: u32, available_mb: u32) u32 {
	const floor = @min(total_mb, @max(total_mb / 2, 1024));
	const usable = if (available_mb > 0) available_mb * 3 / 4 else total_mb / 2;
	const cap = @max(floor, if (total_mb > 1024) total_mb - 1024 else total_mb);
	return std.math.clamp(usable, floor, cap);
}

fn fieldMb(body: []const u8, name: []const u8) u32 {
	const at = std.mem.indexOf(u8, body, name) orelse return 0;
	var index = at + name.len;
	while (index < body.len and (body[index] == ' ' or body[index] == '\t')) index += 1;
	var end = index;
	while (end < body.len and std.ascii.isDigit(body[end])) end += 1;
	const kb = std.fmt.parseInt(u64, body[index..end], 10) catch 0;
	return @intCast(kb / 1024);
}

test "the memory budget follows available memory" {
	const body = "MemTotal:       16328644 kB\nMemAvailable:   12700172 kB\n";
	const total = fieldMb(body, "MemTotal:");
	const available = fieldMb(body, "MemAvailable:");
	try std.testing.expectEqual(@as(u32, 15945), total);
	try std.testing.expectEqual(@as(u32, 12402), available);
	try std.testing.expect(available * 3 / 4 > total / 2);
}

test "a parked vm holds only what it has in RAM" {
	const size: Budget = .{ .mem_mb = 4096, .cores = 2 };
	try std.testing.expectEqual(size, held(size, false, 95688));
	try std.testing.expectEqual(Budget{ .mem_mb = 93, .cores = 0 }, held(size, true, 95688));
	try std.testing.expectEqual(Budget{ .mem_mb = 4096, .cores = 0 }, held(size, true, 9 * 1024 * 1024));
}

test "a small guest still gets a budget" {
	try std.testing.expectEqual(@as(u32, 1024), memMb(1900, 1500));
	try std.testing.expectEqual(@as(u32, 512), memMb(512, 400));
	try std.testing.expectEqual(@as(u32, 9301), memMb(15945, 12402));
}

test "fits refuses memory, cores and gl overflow in that order" {
	const limit: Budget = .{ .mem_mb = 8192, .cores = 4 };
	try fits(limit, .{ .mem_mb = 4096, .cores = 2 }, 1, .{ .mem_mb = 4096, .cores = 2 }, true);
	try std.testing.expectError(error.BudgetFull, fits(limit, .{ .mem_mb = 4097, .cores = 0 }, 0, .{ .mem_mb = 4096, .cores = 1 }, false));
	try std.testing.expectError(error.BudgetFull, fits(limit, .{ .mem_mb = 0, .cores = 3 }, 0, .{ .mem_mb = 1, .cores = 2 }, false));
	try std.testing.expectError(error.GlBudgetFull, fits(limit, .{ .mem_mb = 0, .cores = 0 }, 2, .{ .mem_mb = 1, .cores = 1 }, true));
	try fits(limit, .{ .mem_mb = 0, .cores = 0 }, 2, .{ .mem_mb = 1, .cores = 1 }, false);
	try fits(.{ .mem_mb = 8, .cores = 1 }, .{ .mem_mb = 0, .cores = 0 }, 0, .{ .mem_mb = 1, .cores = 1 }, true);
}
