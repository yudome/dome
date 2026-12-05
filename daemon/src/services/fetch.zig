const std = @import("std");
const http = @import("../lib/net/http.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const default_timeout_ms: u64 = 15_000;

const Raced = union(enum) {
	reply: anyerror!http.Reply,
	timer: Io.Cancelable!void,
};

pub fn within(io: Io, allocator: Allocator, timeout_ms: u64, getter: anytype, args: std.meta.ArgsTuple(@TypeOf(getter))) !http.Reply {
	var buffer: [2]Raced = undefined;
	var select = Io.Select(Raced).init(io, &buffer);

	select.concurrent(.reply, getter, args) catch return @call(.auto, getter, args);
	select.concurrent(.timer, Io.sleep, .{ io, Io.Duration.fromMilliseconds(@intCast(timeout_ms)), Io.Clock.awake }) catch {
		while (select.cancel()) |rest| freeRaced(allocator, rest);
		return @call(.auto, getter, args);
	};

	const first = select.await() catch |err| {
		while (select.cancel()) |rest| freeRaced(allocator, rest);
		return err;
	};

	while (select.cancel()) |rest| freeRaced(allocator, rest);

	return switch (first) {
		.reply => |reply| reply,
		.timer => error.Timeout,
	};
}

fn freeRaced(allocator: Allocator, raced: Raced) void {
	switch (raced) {
		.reply => |reply| if (reply) |value| value.deinit(allocator) else |_| {},
		.timer => {},
	}
}

fn clientGet(client: *http.Client, allocator: Allocator, url: []const u8) anyerror!http.Reply {
	return client.get(allocator, url, null, &.{});
}

pub fn getTimed(client: *http.Client, allocator: Allocator, url: []const u8, timeout_ms: u64) !http.Reply {
	return within(client.io, allocator, timeout_ms, clientGet, .{ client, allocator, url });
}

pub fn parseJson(allocator: Allocator, reply: http.Reply) !std.json.Parsed(std.json.Value) {
	if (@intFromEnum(reply.status) >= 400) return error.HttpStatus;

	return std.json.parseFromSlice(std.json.Value, allocator, reply.body, .{ .allocate = .alloc_always });
}

pub fn getJson(client: *http.Client, allocator: Allocator, url: []const u8, timeout_ms: u64) !std.json.Parsed(std.json.Value) {
	const reply = try getTimed(client, allocator, url, timeout_ms);
	defer reply.deinit(allocator);

	return parseJson(allocator, reply);
}

pub const normal_refresh_ms = 240_000;
pub const error_refresh_ms = 300_000;
pub const rate_limit_refresh_ms = 3_600_000;

pub fn getBearer(client: *http.Client, allocator: Allocator, url: []const u8, token: []const u8, extra: []const std.http.Header) !http.Reply {
	const auth = try http.bearer(allocator, token);
	defer allocator.free(auth);

	return client.get(allocator, url, auth, extra);
}

pub fn failureText(status: std.http.Status) []const u8 {
	return switch (status) {
		.too_many_requests => "rate limited",
		.unauthorized => "expired",
		else => "plan unavailable",
	};
}

pub fn cooldownMs(status: std.http.Status) i64 {
	return if (status == .too_many_requests) rate_limit_refresh_ms else error_refresh_ms;
}

test "a failed reply names its failure and backs off by status" {
	try std.testing.expectEqualStrings("rate limited", failureText(.too_many_requests));
	try std.testing.expectEqualStrings("expired", failureText(.unauthorized));
	try std.testing.expectEqualStrings("plan unavailable", failureText(.bad_gateway));
	try std.testing.expectEqual(@as(i64, rate_limit_refresh_ms), cooldownMs(.too_many_requests));
	try std.testing.expectEqual(@as(i64, error_refresh_ms), cooldownMs(.unauthorized));
}

const Fake = struct {
	status: std.http.Status = .ok,
	body: []const u8 = "{\"a\":1}",
	hang: bool = false,

	fn get(self: *Fake, io: Io, allocator: Allocator, url: []const u8) anyerror!http.Reply {
		_ = url;
		if (self.hang) try Io.sleep(io, Io.Duration.fromMilliseconds(60_000), .awake);
		return .{ .status = self.status, .body = try allocator.dupe(u8, self.body) };
	}
};

test "a reply inside the deadline parses as json" {
	var fake = Fake{};
	const reply = try within(std.testing.io, std.testing.allocator, 5_000, Fake.get, .{ &fake, std.testing.io, std.testing.allocator, "u" });
	defer reply.deinit(std.testing.allocator);

	const parsed = try parseJson(std.testing.allocator, reply);
	defer parsed.deinit();

	try std.testing.expectEqual(@as(i64, 1), parsed.value.object.get("a").?.integer);
}

test "a hung transport times out and frees everything" {
	var fake = Fake{ .hang = true };

	try std.testing.expectError(error.Timeout, within(std.testing.io, std.testing.allocator, 20, Fake.get, .{ &fake, std.testing.io, std.testing.allocator, "u" }));
}

test "an error status fails like curl -f" {
	const reply = http.Reply{ .status = .not_found, .body = try std.testing.allocator.dupe(u8, "{}") };
	defer reply.deinit(std.testing.allocator);

	try std.testing.expectError(error.HttpStatus, parseJson(std.testing.allocator, reply));
}
