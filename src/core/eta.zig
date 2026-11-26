const std = @import("std");

pub const Estimator = struct {
    started: i64 = 0,
    last_ms: i64 = 0,
    last_bytes: u64 = 0,
    last_progress_ms: i64 = 0,
    rate: f64 = 0,

    const sample_ms = 200;
    const stale_ms = 3000;
    const tau_ms = 1000;

    pub fn sample(self: *Estimator, got: u64, now: i64) void {
        if (self.started == 0) {
            self.started = now;
            self.last_ms = now;
            self.last_bytes = got;
            self.last_progress_ms = now;
            return;
        }
        if (got > self.last_bytes) self.last_progress_ms = now;
        const dt = now - self.last_ms;
        if (dt < sample_ms) return;
        if (now - self.last_progress_ms >= stale_ms) {
            self.rate = 0;
        } else if (got > self.last_bytes) {
            const bytes: f64 = @floatFromInt(got - self.last_bytes);
            const secs: f64 = @floatFromInt(dt);
            const inst = bytes * 1000.0 / secs;
            const alpha = secs / (secs + tau_ms);
            self.rate = if (self.rate == 0) inst else self.rate + alpha * (inst - self.rate);
        }
        self.last_ms = now;
        self.last_bytes = got;
    }

    pub fn remaining(self: *const Estimator, got: u64, total: u64) ?u64 {
        if (total == 0 or got >= total or self.rate < 1) return null;
        const left: f64 = @floatFromInt(total - got);
        return @intFromFloat(left / self.rate * 1000.0);
    }
};

pub fn format(buf: []u8, ms: u64) []const u8 {
    const secs = (ms + 999) / 1000;
    if (secs < 60) return std.fmt.bufPrint(buf, "{d}s", .{secs}) catch "";
    if (secs < 3600) return std.fmt.bufPrint(buf, "{d}m {d:0>2}s", .{ secs / 60, secs % 60 }) catch "";
    return std.fmt.bufPrint(buf, "{d}h {d:0>2}m", .{ secs / 3600, secs % 3600 / 60 }) catch "";
}

test "steady rate estimates remaining time" {
    var e: Estimator = .{};
    const total = 5_000_000;
    e.sample(0, 0);
    e.sample(1_000_000, 1000);
    e.sample(2_000_000, 2000);
    try std.testing.expectEqual(@as(?u64, 3000), e.remaining(2_000_000, total));
}

test "stalled download drops the rate" {
    var e: Estimator = .{};
    e.sample(0, 0);
    e.sample(1_000_000, 1000);
    e.sample(1_000_000, 2000);
    e.sample(1_000_000, 5000);
    try std.testing.expectEqual(@as(?u64, null), e.remaining(1_000_000, 5_000_000));
}

test "format" {
    var buf: [16]u8 = undefined;
    try std.testing.expectEqualStrings("9s", format(&buf, 8_400));
    try std.testing.expectEqualStrings("1m 05s", format(&buf, 65_000));
    try std.testing.expectEqualStrings("1h 02m", format(&buf, 3_720_000));
}
