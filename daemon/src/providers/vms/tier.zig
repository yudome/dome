const std = @import("std");

pub const Tier = enum { hot, warm, parked, off };

pub const hot_idle: i64 = 300000;
pub const warm_idle: i64 = 900000;
pub const parked_idle: i64 = 3600000;

pub fn next(tier: Tier, used_ms: i64, cpu_pct: f64, now: i64) Tier {
	const idle = now - used_ms;
	return switch (tier) {
		.hot => if (idle > hot_idle and cpu_pct < 1.0) .warm else .hot,
		.warm => if (idle > warm_idle) .parked else .warm,
		.parked => if (idle > parked_idle) .off else .parked,
		.off => .off,
	};
}

pub fn fullBytes(mem_mb: u32) u64 {
	return @as(u64, mem_mb) * 1024 * 1024;
}

pub fn sleepBytes(mem_mb: u32) u64 {
	return fullBytes(@min(mem_mb, @max(mem_mb / 4, 768)));
}

pub fn idleDestroy(destroy_ms: i64, used_ms: i64, now: i64) bool {
	return destroy_ms > 0 and now - used_ms > destroy_ms;
}

test "a sleeping guest keeps 768 MB or a quarter, and never more than it has" {
	try std.testing.expectEqual(fullBytes(768), sleepBytes(2048));
	try std.testing.expectEqual(fullBytes(2048), sleepBytes(8192));
	try std.testing.expectEqual(fullBytes(512), sleepBytes(512));
}

test "the idle destroy ignores the off switch and fires past the deadline" {
	try std.testing.expect(!idleDestroy(0, 0, 86400000));
	try std.testing.expect(!idleDestroy(1000, 5000, 5500));
	try std.testing.expect(idleDestroy(1000, 5000, 7000));
}

test "a vm steps down one tier once idle long enough" {
	try std.testing.expectEqual(Tier.hot, next(.hot, 0, 0, hot_idle));
	try std.testing.expectEqual(Tier.warm, next(.hot, 0, 0.5, hot_idle + 1));
	try std.testing.expectEqual(Tier.hot, next(.hot, 0, 40.0, hot_idle + 1));
	try std.testing.expectEqual(Tier.parked, next(.warm, 0, 0, warm_idle + 1));
	try std.testing.expectEqual(Tier.off, next(.parked, 0, 0, parked_idle + 1));
	try std.testing.expectEqual(Tier.off, next(.off, 0, 0, parked_idle * 9));
}
