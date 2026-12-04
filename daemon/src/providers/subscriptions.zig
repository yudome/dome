const std = @import("std");
const hubmod = @import("../hub.zig");
const limits = @import("../primitives/limits.zig");
const opencodemod = @import("opencode.zig");
const codexmod = @import("codex.zig");
const claudemod = @import("claude.zig");
const sleep = @import("../primitives/sleep.zig");
const config = @import("../primitives/config.zig");
const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const interval_ms = 300_000;

const Item = struct {
	id: []const u8,
	title: []const u8,
	plan: limits.Plan,
};

const ItemOut = struct {
	id: []const u8,
	title: []const u8,
	plan: []const u8,
	limits: []const limits.Limit,
	failure: []const u8,
};

const PlanOut = struct {
	title: []const u8,
	icon: []const u8,
	limits: []const limits.Limit,
	failure: []const u8,
};

const RingOut = struct {
	title: []const u8,
	icon: []const u8,
	percent: f64,
	resetsAt: []const u8,
};

const Out = struct {
	list: []ItemOut,
	plans: []PlanOut,
	rings: []RingOut,
	failure: []const u8,
};

/// The opencode row's name and icon, and the use at which a plan earns a ring.
const Shape = struct {
	opencode_title: []const u8 = "OpenCode Go",
	opencode_icon: []const u8 = "opencode",
	ring_warn: f64 = 60,
};

pub const Subscriptions = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	opencode: *opencodemod.Opencode,
	codex: *codexmod.Codex,
	claude: *claudemod.Claude,
	last: []u8 = &.{},
	shape_arena: std.heap.ArenaAllocator,
	shape: Shape = .{},

	pub fn create(allocator: Allocator, io: Io, hub: *Hub, opencode: *opencodemod.Opencode, codex: *codexmod.Codex, claude: *claudemod.Claude) !*Subscriptions {
		const self = try allocator.create(Subscriptions);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.scratch = std.heap.ArenaAllocator.init(allocator),
			.opencode = opencode,
			.codex = codex,
			.claude = claude,
			.shape_arena = std.heap.ArenaAllocator.init(allocator),
		};

		return self;
	}

	pub fn provider(self: *Subscriptions) hubmod.Provider {
		return hubmod.Provider.of(Subscriptions, "subscriptions", self);
	}


	pub fn start(self: *Subscriptions) !void {
		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();
	}

	fn loop(self: *Subscriptions) void {
		var waited: usize = 0;

		while (waited < 40) : (waited += 1) sleep.ms(250);

		while (true) {
			self.refresh();
			sleep.ms(interval_ms);
		}
	}

	pub fn refresh(self: *Subscriptions) void {
		self.loadShape();
		self.opencode.refreshPlan();
		self.codex.refreshPlan();
		self.claude.refreshPlan();
		self.publishIfChanged();
	}

	fn loadShape(self: *Subscriptions) void {
		const cfg = config.Config.load(self.io, self.allocator) catch return;
		defer cfg.deinit();

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		_ = self.shape_arena.reset(.retain_capacity);
		const arena = self.shape_arena.allocator();
		self.shape = .{
			.opencode_title = cfg.string("agentPlanName", arena) orelse "OpenCode Go",
			.opencode_icon = cfg.string("agentPlanIcon", arena) orelse "opencode",
			.ring_warn = cfg.number("agentRingWarnPercent", 60),
		};
	}

	fn publishIfChanged(self: *Subscriptions) void {
		var out: Writer.Allocating = .init(self.allocator);
		defer out.deinit();

		self.render(&out.writer) catch return;

		self.mutex.lockUncancelable(self.io);
		const same = std.mem.eql(u8, self.last, out.written());
		self.mutex.unlock(self.io);

		if (same) return;

		const copy = self.allocator.dupe(u8, out.written()) catch return;

		self.mutex.lockUncancelable(self.io);
		if (self.last.len > 0) self.allocator.free(self.last);
		self.last = copy;
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	pub fn render(self: *Subscriptions, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);
		const arena = self.scratch.allocator();

		const items = [_]Item{
			.{ .id = "opencode", .title = "OpenCode", .plan = self.opencode.planOut(arena) },
			.{ .id = "codex", .title = "ChatGPT", .plan = self.codex.planOut(arena) },
			.{ .id = "claude", .title = "Claude", .plan = self.claude.planOut(arena) },
		};

		var list: std.ArrayListUnmanaged(ItemOut) = .empty;

		for (items) |entry| {
			try list.append(arena, .{
				.id = entry.id,
				.title = entry.title,
				.plan = entry.plan.title,
				.limits = entry.plan.limits,
				.failure = entry.plan.failure,
			});
		}

		const shaped = try shapePlans(arena, list.items, self.shape);
		try writer.print("{f}", .{std.json.fmt(Out{ .list = list.items, .plans = shaped.plans, .rings = shaped.rings, .failure = shaped.failure }, .{})});
	}
};

fn limitNamed(list: []const limits.Limit, title: []const u8) ?limits.Limit {
	for (list) |limit| if (std.ascii.eqlIgnoreCase(limit.title, title)) return limit;
	return null;
}

fn ringFirst(_: void, a: RingOut, b: RingOut) bool {
	if (a.percent != b.percent) return a.percent > b.percent;
	if (a.resetsAt.len == 0 or b.resetsAt.len == 0) return b.resetsAt.len == 0 and a.resetsAt.len > 0;
	return std.mem.order(u8, a.resetsAt, b.resetsAt) == .lt;
}

/// Plans worth a row, rings for the ones past `shape.ring_warn` (fullest first), and the first failure.
fn shapePlans(arena: Allocator, items: []const ItemOut, shape: Shape) !struct { plans: []PlanOut, rings: []RingOut, failure: []const u8 } {
	var plans: std.ArrayListUnmanaged(PlanOut) = .empty;
	var rings: std.ArrayListUnmanaged(RingOut) = .empty;
	var failure: []const u8 = "";

	for (items) |item| {
		if (failure.len == 0) failure = item.failure;
		if (item.limits.len == 0 and item.failure.len == 0) continue;
		if (std.mem.eql(u8, item.failure, "expired")) continue;

		const opencode = std.mem.eql(u8, item.id, "opencode");
		const title = if (opencode) shape.opencode_title else if (item.plan.len > 0) try std.fmt.allocPrint(arena, "{s} {s}", .{ item.title, item.plan }) else item.title;
		const icon = if (opencode) shape.opencode_icon else if (std.mem.eql(u8, item.id, "claude")) "claude" else "openai";
		try plans.append(arena, .{ .title = title, .icon = icon, .limits = item.limits, .failure = item.failure });

		if (item.failure.len > 0) continue;
		const limit = limitNamed(item.limits, "monthly") orelse limitNamed(item.limits, "weekly") orelse continue;
		if (limit.percent < shape.ring_warn) continue;
		try rings.append(arena, .{ .title = title, .icon = icon, .percent = limit.percent, .resetsAt = limit.resetsAt });
	}

	std.mem.sort(RingOut, rings.items, {}, ringFirst);
	return .{ .plans = plans.items, .rings = rings.items, .failure = failure };
}

test "plans skip empty and expired rows and rings sort fullest first" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const week = [_]limits.Limit{.{ .title = "Weekly", .percent = 70, .resetsAt = "2026-01-02" }};
	const month = [_]limits.Limit{.{ .title = "monthly", .percent = 90, .resetsAt = "2026-01-05" }};
	const items = [_]ItemOut{
		.{ .id = "opencode", .title = "OpenCode", .plan = "", .limits = &month, .failure = "" },
		.{ .id = "codex", .title = "ChatGPT", .plan = "Plus", .limits = &week, .failure = "" },
		.{ .id = "claude", .title = "Claude", .plan = "", .limits = &.{}, .failure = "expired" },
	};
	const out = try shapePlans(arena.allocator(), &items, .{ .opencode_title = "Go" });
	try std.testing.expectEqual(@as(usize, 2), out.plans.len);
	try std.testing.expectEqualStrings("ChatGPT Plus", out.plans[1].title);
	try std.testing.expectEqualStrings("Go", out.rings[0].title);
	try std.testing.expectEqualStrings("expired", out.failure);
}
