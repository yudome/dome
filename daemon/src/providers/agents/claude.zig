const std = @import("std");
const http = @import("../../lib/net/http.zig");
const fetch = @import("../../services/fetch.zig");
const json = @import("../../lib/text/json.zig");
const proc = @import("../../lib/sys/proc.zig");
const paths = @import("../../lib/sys/paths.zig");
const limitmod = @import("../../lib/sys/limits.zig");
const watch = @import("../../lib/sys/watch.zig");
const setStr = @import("../../lib/text/str.zig").setStr;
const planmod = @import("quota.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const usage_url = "https://api.anthropic.com/api/oauth/usage";
const normal_refresh_ms = fetch.normal_refresh_ms;
const error_refresh_ms = fetch.error_refresh_ms;
const cache_max_age_ms = 86_400_000;

pub const Claude = struct {
	allocator: Allocator,
	io: Io,
	http: *http.Client,
	mutex: std.Io.Mutex = .init,
	plan: []u8 = &.{},
	failure: []u8 = &.{},
	limits: std.ArrayListUnmanaged(limitmod.Limit) = .empty,
	fetching: bool = false,
	next_refresh: i64 = 0,

	const Cache = struct {
		plan: []const u8,
		savedAt: i64,
		limits: []const limitmod.Limit,
	};

	pub fn create(allocator: Allocator, io: Io, client: *http.Client) !*Claude {
		const self = try allocator.create(Claude);
		self.* = .{ .allocator = allocator, .io = io, .http = client };
		return self;
	}

	pub fn start(self: *Claude) !void {
		self.loadCache();

		const thread = try std.Thread.spawn(.{}, watchLoop, .{self});
		thread.detach();
	}

	fn watchLoop(self: *Claude) void {
		self.refreshPlan();
		const path = self.credentialsPath() catch return;
		defer self.allocator.free(path);
		watch.watchFile(self.io, self.allocator, path, self, reloadThunk) catch {};
	}

	fn reloadThunk(ctx: *anyopaque) void {
		const self: *Claude = @ptrCast(@alignCast(ctx));
		self.refresh(true);
	}

	fn credentialsPath(self: *Claude) ![]u8 {
		const home = proc.home(self.io, self.allocator);
		return std.fmt.allocPrint(self.allocator, "{s}/.claude/.credentials.json", .{home});
	}

	pub fn planOut(self: *Claude, arena: Allocator) limitmod.Plan {
		return planmod.planOut(self.io, &self.mutex, arena, &self.plan, &self.failure, &self.limits);
	}

	pub fn refreshPlan(self: *Claude) void {
		self.refresh(false);
	}

	fn refresh(self: *Claude, force: bool) void {
		if (!self.beginRefresh(force))
			return;

		var cooldown: i64 = normal_refresh_ms;
		defer self.endRefresh(cooldown);

		const path = self.credentialsPath() catch return;
		defer self.allocator.free(path);

		const body = proc.readFile(self.io, self.allocator, path) catch {
			self.clear();
			cooldown = error_refresh_ms;
			return;
		};
		defer self.allocator.free(body);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const creds = json.parse(arena.allocator(), body) catch {
			cooldown = error_refresh_ms;
			return;
		};
		const token = json.textDeep(creds.value, &.{ "claudeAiOauth", "accessToken" });
		const plan = json.textDeep(creds.value, &.{ "claudeAiOauth", "subscriptionType" });

		if (token.len == 0) {
			self.clear();
			cooldown = error_refresh_ms;
			return;
		}

		const expires = json.integer(json.deep(creds.value, &.{ "claudeAiOauth", "expiresAt" }));
		if (expires > 0 and expires <= std.Io.Clock.real.now(self.io).toMilliseconds()) {
			self.setFailure(plan, "expired");
			cooldown = error_refresh_ms;
			return;
		}

		const extra = [_]std.http.Header{.{ .name = "anthropic-beta", .value = "oauth-2025-04-20" }};

		const reply = fetch.getBearer(self.http, self.allocator, usage_url, token, &extra) catch {
			self.setTransientFailure(plan, "plan unreachable");
			cooldown = error_refresh_ms;
			return;
		};
		defer reply.deinit(self.allocator);

		if (!reply.ok()) {
			self.setTransientFailure(plan, fetch.failureText(reply.status));
			cooldown = fetch.cooldownMs(reply.status);
			return;
		}

		const parsed = json.parse(arena.allocator(), reply.body) catch {
			self.setTransientFailure(plan, "plan unavailable");
			cooldown = error_refresh_ms;
			return;
		};

		var next: std.ArrayListUnmanaged(limitmod.Limit) = .empty;

		const windows = [_]struct { key: []const u8, title: []const u8 }{
			.{ .key = "five_hour", .title = "Session" },
			.{ .key = "seven_day", .title = "Weekly" },
		};

		for (windows) |window| {
			const entry = json.field(parsed.value, window.key) orelse continue;
			if (entry == .null) continue;
			planmod.appendLimit(self.allocator, &next, window.title, json.numberAt(entry, "utilization"), json.textAt(entry, "resets_at")) catch continue;
		}

		{
			self.mutex.lockUncancelable(self.io);
			defer self.mutex.unlock(self.io);

			planmod.clearLimits(self.allocator, &self.limits);
			self.limits = next;
			setStr(self.allocator, &self.plan, plan) catch return;
			setStr(self.allocator, &self.failure, if (next.items.len == 0) "no plan" else "") catch return;
		}

		if (next.items.len > 0)
			self.saveCache();
	}

	fn beginRefresh(self: *Claude, force: bool) bool {
		const now = std.Io.Clock.real.now(self.io).toMilliseconds();

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		if (self.fetching or (!force and now < self.next_refresh))
			return false;

		self.fetching = true;
		return true;
	}

	fn endRefresh(self: *Claude, cooldown: i64) void {
		const now = std.Io.Clock.real.now(self.io).toMilliseconds();

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		self.fetching = false;
		self.next_refresh = now + cooldown;
	}

	fn setTransientFailure(self: *Claude, plan: []const u8, message: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		setStr(self.allocator, &self.plan, plan) catch return;
		setStr(self.allocator, &self.failure, if (self.limits.items.len == 0) message else "") catch return;
	}

	fn setFailure(self: *Claude, plan: []const u8, message: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		setStr(self.allocator, &self.plan, plan) catch return;
		setStr(self.allocator, &self.failure, message) catch return;
	}

	fn clear(self: *Claude) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		planmod.clearLimits(self.allocator, &self.limits);
		setStr(self.allocator, &self.failure, "not signed in") catch return;
	}

	fn cachePath(self: *Claude) ![]u8 {
		return @constCast(paths.cacheFile(self.io, self.allocator, "claude-plan.json"));
	}

	fn loadCache(self: *Claude) void {
		const path = self.cachePath() catch return;
		defer self.allocator.free(path);

		const body = proc.readFile(self.io, self.allocator, path) catch return;
		defer self.allocator.free(body);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const parsed = json.parse(arena.allocator(), body) catch return;
		const saved = json.integer(json.field(parsed.value, "savedAt"));
		const now = std.Io.Clock.real.now(self.io).toMilliseconds();

		if (saved > 0 and now - saved > cache_max_age_ms)
			return;

		const plan = json.textAt(parsed.value, "plan");
		const rows = json.listAt(parsed.value, "limits");

		if (rows.len == 0)
			return;

		var next: std.ArrayListUnmanaged(limitmod.Limit) = .empty;

		for (rows) |row| {
			const title = json.textAt(row, "title");
			if (title.len == 0) continue;
			planmod.appendLimit(self.allocator, &next, title, json.numberAt(row, "percent"), json.textAt(row, "resetsAt")) catch continue;
		}

		if (next.items.len == 0) {
			next.deinit(self.allocator);
			return;
		}

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		planmod.clearLimits(self.allocator, &self.limits);
		self.limits = next;
		setStr(self.allocator, &self.plan, plan) catch return;
		setStr(self.allocator, &self.failure, "") catch return;
	}

	fn saveCache(self: *Claude) void {
		const path = self.cachePath() catch return;
		defer self.allocator.free(path);

		var out: std.Io.Writer.Allocating = .init(self.allocator);
		defer out.deinit();

		{
			self.mutex.lockUncancelable(self.io);
			defer self.mutex.unlock(self.io);

			const cache = Cache{
				.plan = self.plan,
				.savedAt = std.Io.Clock.real.now(self.io).toMilliseconds(),
				.limits = self.limits.items,
			};

			out.writer.print("{f}", .{std.json.fmt(cache, .{})}) catch return;
		}

		proc.writeFileAtomic(self.io, self.allocator, path, out.written()) catch {};
	}
};

test "a plan rests between fetches and a credential change skips the rest" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	var client = http.Client.init(allocator, std.testing.io);
	const plan = try Claude.create(allocator, std.testing.io, &client);

	try std.testing.expect(plan.beginRefresh(false));
	plan.endRefresh(60_000);
	try std.testing.expect(!plan.beginRefresh(false));
	try std.testing.expect(plan.beginRefresh(true));
	plan.endRefresh(60_000);
	try std.testing.expect(!plan.beginRefresh(false));

	const title = try allocator.dupe(u8, "Weekly");
	const resets = try allocator.dupe(u8, "2026-11-07T23:00:00+00:00");
	try plan.limits.append(allocator, .{ .title = title, .percent = 16, .resetsAt = resets });

	plan.setTransientFailure("pro", "rate limited");

	try std.testing.expectEqual(@as(usize, 1), plan.limits.items.len);
	try std.testing.expectEqualStrings("", plan.failure);
}
