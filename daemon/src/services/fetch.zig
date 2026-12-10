const std = @import("std");
const http = @import("../lib/net/http.zig");
const proc = @import("../lib/sys/proc.zig");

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

const Age = enum { missing, stale, fresh };

fn fileAge(io: Io, path: []const u8, max_age_ms: i64) Age {
	const stat = std.Io.Dir.cwd().statFile(io, path, .{}) catch return .missing;
	if (stat.size == 0) return .missing;

	const modified: i64 = @intCast(@divTrunc(stat.mtime.nanoseconds, std.time.ns_per_ms));
	const now = Io.Clock.real.now(io).toMilliseconds();

	return if (now - modified < max_age_ms) .fresh else .stale;
}

pub fn download(client: *http.Client, allocator: Allocator, url: []const u8, cache_path: []const u8, max_age_ms: i64, timeout_ms: u64) !?[]const u8 {
	const age = fileAge(client.io, cache_path, max_age_ms);
	if (age == .fresh) return cache_path;

	const reply = getTimed(client, allocator, url, timeout_ms) catch return if (age == .stale) cache_path else null;
	defer reply.deinit(allocator);

	if (reply.status != .ok or reply.body.len == 0) return if (age == .stale) cache_path else null;

	proc.writeFileAtomic(client.io, allocator, cache_path, reply.body) catch |err| {
		if (age == .stale) return cache_path;
		return err;
	};

	return cache_path;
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

const FakeAvatar = struct {
	server: std.Io.net.Server,
	url: []u8,
	response: http.FakeServer,

	fn start(io: Io, allocator: Allocator, status: []const u8, body: []const u8) !FakeAvatar {
		const address = std.Io.net.IpAddress{ .ip4 = std.Io.net.Ip4Address.loopback(0) };
		var server = try address.listen(io, .{});
		errdefer server.deinit(io);

		return .{
			.server = server,
			.url = try std.fmt.allocPrint(allocator, "http://127.0.0.1:{d}/avatar.png", .{server.socket.address.ip4.port}),
			.response = .{ .status = status, .body = body },
		};
	}

	fn deinit(self: *FakeAvatar, io: Io, allocator: Allocator) void {
		self.server.deinit(io);
		allocator.free(self.url);
	}
};

test "a download writes the file once and a fresh file skips the network" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const cache_path = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/avatar.png", .{tmp.sub_path});
	defer allocator.free(cache_path);

	var fake = try FakeAvatar.start(io, allocator, "200 OK", "PNGDATA");
	defer fake.deinit(io, allocator);

	var task = try io.concurrent(http.FakeServer.serve, .{ io, &fake.server, &fake.response });
	defer _ = task.cancel(io);

	var client = http.Client.init(allocator, io);

	const first = try download(&client, allocator, fake.url, cache_path, std.time.ms_per_day, default_timeout_ms);
	try std.testing.expect(first != null);
	try std.testing.expectEqualStrings(cache_path, first.?);

	const body = try proc.readFile(io, allocator, cache_path);
	defer allocator.free(body);
	try std.testing.expectEqualStrings("PNGDATA", body);

	const second = try download(&client, allocator, fake.url, cache_path, std.time.ms_per_day, default_timeout_ms);
	try std.testing.expect(second != null);
	try std.testing.expectEqualStrings(cache_path, second.?);
	try std.testing.expectEqual(@as(u32, 1), fake.response.hits.load(.acquire));
}

test "a download that failed once writes on the next attempt" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const cache_path = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/tailscale/avatar.png", .{tmp.sub_path});
	defer allocator.free(cache_path);

	var fake = try FakeAvatar.start(io, allocator, "500 Internal Server Error", "");
	defer fake.deinit(io, allocator);

	var task = try io.concurrent(http.FakeServer.serve, .{ io, &fake.server, &fake.response });
	defer _ = task.cancel(io);

	var client = http.Client.init(allocator, io);

	const failed = try download(&client, allocator, fake.url, cache_path, std.time.ms_per_day, default_timeout_ms);
	try std.testing.expect(failed == null);
	try std.testing.expect(!proc.exists(io, cache_path));

	fake.response.status = "200 OK";
	fake.response.body = "PNGDATA";

	const retried = try download(&client, allocator, fake.url, cache_path, std.time.ms_per_day, default_timeout_ms);
	try std.testing.expect(retried != null);
	try std.testing.expectEqualStrings(cache_path, retried.?);

	const body = try proc.readFile(io, allocator, cache_path);
	defer allocator.free(body);
	try std.testing.expectEqualStrings("PNGDATA", body);
	try std.testing.expectEqual(@as(u32, 2), fake.response.hits.load(.acquire));
}

test "a failed download keeps a stale file and returns null without one" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const cache_path = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/avatar.png", .{tmp.sub_path});
	defer allocator.free(cache_path);

	var fake = try FakeAvatar.start(io, allocator, "500 Internal Server Error", "");
	defer fake.deinit(io, allocator);

	var task = try io.concurrent(http.FakeServer.serve, .{ io, &fake.server, &fake.response });
	defer _ = task.cancel(io);

	var client = http.Client.init(allocator, io);

	const missing = try download(&client, allocator, fake.url, cache_path, std.time.ms_per_day, default_timeout_ms);
	try std.testing.expect(missing == null);
	try std.testing.expect(!proc.exists(io, cache_path));

	var file = try std.Io.Dir.cwd().createFile(io, cache_path, .{ .truncate = true });
	try file.writeStreamingAll(io, "OLD");
	try file.setTimestamps(io, .{ .modify_timestamp = .{ .new = .{ .nanoseconds = 0 } } });
	file.close(io);

	const stale = try download(&client, allocator, fake.url, cache_path, std.time.ms_per_day, default_timeout_ms);
	try std.testing.expect(stale != null);
	try std.testing.expectEqualStrings(cache_path, stale.?);

	const body = try proc.readFile(io, allocator, cache_path);
	defer allocator.free(body);
	try std.testing.expectEqualStrings("OLD", body);
	try std.testing.expectEqual(@as(u32, 2), fake.response.hits.load(.acquire));
}
