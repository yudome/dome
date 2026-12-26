const std = @import("std");
const linux = std.os.linux;
const fmt = @import("../lib/text/fmt.zig");
const Target = @import("../lib/target.zig").Target;

const Allocator = std.mem.Allocator;
const Io = std.Io;

const max_done = 256;
const max_cancelled = 64;
const max_kept = 64 * 1024;
const confirm_ms = 60_000;

pub const State = struct {
	generation: u64 = 0,
	present: bool = true,
	locked: bool = false,
	human: bool = false,

	pub fn blocked(self: State) ?anyerror {
		if (!self.present) return error.TargetGone;
		if (self.human) return error.HumanControl;
		if (self.locked) return error.Locked;
		return null;
	}
};

pub const Probe = struct {
	ctx: *anyopaque,
	state: *const fn (ctx: *anyopaque, target: Target) State,
};

pub const Runner = struct {
	ctx: *anyopaque,
	run: *const fn (ctx: *anyopaque, allocator: Allocator) anyerror![]u8,
};

pub const Op = struct {
	id: []const u8,
	task: []const u8,
	target: Target,
	generation: u64,
	wait_ms: u64 = 10_000,
	needs_confirm: bool = false,
	confirmed_ms: i64 = 0,
	fingerprint: u64,
};

pub const Current = struct {
	ctx: *anyopaque,
	task: []const u8,
	cut: *const fn (ctx: *anyopaque, task: []const u8) bool,
};

pub threadlocal var current: ?Current = null;

pub fn stopped() bool {
	const now = current orelse return false;
	return now.cut(now.ctx, now.task);
}

const Entry = struct {
	id: []u8,
	task: []u8,
	lane: []u8,
	target: Target,
	fingerprint: u64,
	done: bool = false,
	reply: []u8 = &.{},
	failure: ?anyerror = null,

	fn free(self: *Entry, allocator: Allocator) void {
		allocator.free(self.id);
		allocator.free(self.task);
		allocator.free(self.lane);
		allocator.free(self.reply);
		allocator.destroy(self);
	}
};

pub const Actions = struct {
	allocator: Allocator,
	io: Io,
	probe: Probe,
	mutex: Io.Mutex = .init,
	entries: std.ArrayList(*Entry) = .empty,
	cancelled: std.ArrayList([]u8) = .empty,
	changed: std.atomic.Value(u32) = .init(0),

	pub fn deinit(self: *Actions) void {
		for (self.entries.items) |entry| entry.free(self.allocator);
		self.entries.deinit(self.allocator);
		for (self.cancelled.items) |task| self.allocator.free(task);
		self.cancelled.deinit(self.allocator);
	}

	pub fn execute(self: *Actions, op: Op, runner: Runner, allocator: Allocator) ![]u8 {
		if (op.id.len == 0 or op.task.len == 0) return error.BadOperation;
		const deadline = fmt.nowMs(self.io) + @as(i64, @intCast(@min(op.wait_ms, 60_000)));

		self.mutex.lockUncancelable(self.io);
		if (self.find(op.id) != null) {
			defer self.mutex.unlock(self.io);
			while (true) {
				const entry = self.find(op.id) orelse return error.ReplyNotKept;
				if (entry.fingerprint != op.fingerprint) return error.OperationReused;
				if (entry.done) {
					if (entry.failure) |failure| return failure;
					return allocator.dupe(u8, entry.reply);
				}
				if (!self.wait(deadline)) return error.StillRunning;
			}
		}
		const entry = self.admit(op) catch |err| {
			self.mutex.unlock(self.io);
			return err;
		};
		self.mutex.unlock(self.io);

		const result = self.turn(entry, op, deadline, runner, allocator);

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		if (result) |reply| {
			if (reply.len > max_kept) entry.failure = error.ReplyNotKept else entry.reply = self.allocator.dupe(u8, reply) catch blk: {
				entry.failure = error.ReplyNotKept;
				break :blk &.{};
			};
		} else |err| entry.failure = err;
		entry.done = true;
		self.notify();
		return result;
	}

	fn turn(self: *Actions, entry: *Entry, op: Op, deadline: i64, runner: Runner, allocator: Allocator) ![]u8 {
		{
			self.mutex.lockUncancelable(self.io);
			defer self.mutex.unlock(self.io);
			while (!self.first(entry)) {
				if (self.isCancelled(op.task)) return error.Cancelled;
				if (!self.wait(deadline)) return error.DeadlineExceeded;
			}
		}
		const state = self.probe.state(self.probe.ctx, op.target);
		if (state.blocked()) |why| return why;
		if (state.generation != op.generation) return error.TargetChanged;
		if (op.needs_confirm) {
			const age = fmt.nowMs(self.io) - op.confirmed_ms;
			if (op.confirmed_ms <= 0) return error.NeedsConfirm;
			if (age < 0 or age > confirm_ms) return error.ConfirmExpired;
		}
		{
			self.mutex.lockUncancelable(self.io);
			defer self.mutex.unlock(self.io);
			if (self.isCancelled(op.task)) return error.Cancelled;
		}
		current = .{ .ctx = self, .task = op.task, .cut = cut };
		defer current = null;
		return runner.run(runner.ctx, allocator);
	}

	fn cut(ctx: *anyopaque, task: []const u8) bool {
		const self: *Actions = @ptrCast(@alignCast(ctx));
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		return self.isCancelled(task);
	}

	pub fn cancel(self: *Actions, task: []const u8) void {
		if (task.len == 0) return;
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		if (self.isCancelled(task)) return;
		const copy = self.allocator.dupe(u8, task) catch return;
		self.cancelled.append(self.allocator, copy) catch return self.allocator.free(copy);
		if (self.cancelled.items.len > max_cancelled) self.allocator.free(self.cancelled.orderedRemove(0));
		self.notify();
	}

	pub fn allow(self: *Actions, task: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		for (self.cancelled.items, 0..) |item, index| {
			if (!std.mem.eql(u8, item, task)) continue;
			return self.allocator.free(self.cancelled.orderedRemove(index));
		}
	}

	pub fn write(self: *Actions, writer: *Io.Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		var open: usize = 0;
		for (self.entries.items) |entry| open += @intFromBool(!entry.done);
		try writer.print("{{\"open\":{d}}}", .{open});
	}

	fn admit(self: *Actions, op: Op) !*Entry {
		if (self.isCancelled(op.task)) return error.Cancelled;
		if (self.entries.items.len >= max_done) {
			for (self.entries.items, 0..) |old, index| {
				if (!old.done) continue;
				_ = self.entries.orderedRemove(index);
				old.free(self.allocator);
				break;
			} else return error.Busy;
		}
		const entry = try self.allocator.create(Entry);
		errdefer self.allocator.destroy(entry);
		const id = try self.allocator.dupe(u8, op.id);
		errdefer self.allocator.free(id);
		const task = try self.allocator.dupe(u8, op.task);
		errdefer self.allocator.free(task);
		const lane = try self.allocator.dupe(u8, op.target.name);
		errdefer self.allocator.free(lane);
		entry.* = .{ .id = id, .task = task, .lane = lane, .target = .{ .kind = op.target.kind, .name = lane }, .fingerprint = op.fingerprint };
		try self.entries.append(self.allocator, entry);
		return entry;
	}

	fn find(self: *Actions, id: []const u8) ?*Entry {
		for (self.entries.items) |entry| if (std.mem.eql(u8, entry.id, id)) return entry;
		return null;
	}

	fn first(self: *Actions, wanted: *Entry) bool {
		for (self.entries.items) |entry| {
			if (entry.done or !entry.target.sameLane(wanted.target)) continue;
			return entry == wanted;
		}
		return false;
	}

	fn isCancelled(self: *Actions, task: []const u8) bool {
		for (self.cancelled.items) |item| if (std.mem.eql(u8, item, task)) return true;
		return false;
	}

	fn notify(self: *Actions) void {
		_ = self.changed.fetchAdd(1, .release);
		_ = linux.futex_3arg(&self.changed, .{ .cmd = .WAKE, .private = true }, std.math.maxInt(i32));
	}

	fn wait(self: *Actions, deadline: i64) bool {
		const left = deadline - fmt.nowMs(self.io);
		if (left <= 0) return false;
		const seen = self.changed.load(.acquire);
		self.mutex.unlock(self.io);
		const request: linux.timespec = .{ .sec = @divTrunc(left, 1000), .nsec = @rem(left, 1000) * std.time.ns_per_ms };
		_ = linux.futex_4arg(&self.changed, .{ .cmd = .WAIT, .private = true }, seen, &request);
		self.mutex.lockUncancelable(self.io);
		return true;
	}
};

const Bench = struct {
	state: State = .{ .generation = 1 },
	log: [8]u8 = undefined,
	len: std.atomic.Value(usize) = .init(0),

	fn probe(ctx: *anyopaque, _: Target) State {
		const self: *Bench = @ptrCast(@alignCast(ctx));
		return self.state;
	}

	fn actions(self: *Bench) Actions {
		return .{ .allocator = std.testing.allocator, .io = std.testing.io, .probe = .{ .ctx = self, .state = probe } };
	}
};

const Step = struct {
	bench: *Bench,
	mark: u8,
	hold_ms: i64 = 0,
	fail: bool = false,
	actions: *Actions = undefined,
	op: Op = undefined,
	result: anyerror!void = {},

	fn run(ctx: *anyopaque, allocator: Allocator) anyerror![]u8 {
		const self: *Step = @ptrCast(@alignCast(ctx));
		if (self.hold_ms > 0) try std.testing.io.sleep(.fromMilliseconds(self.hold_ms), .awake);
		self.bench.log[self.bench.len.fetchAdd(1, .monotonic)] = self.mark;
		if (self.fail) return error.Broken;
		return allocator.dupe(u8, "{\"ok\":1}");
	}

	fn go(self: *Step) void {
		const reply = self.actions.execute(self.op, .{ .ctx = self, .run = run }, std.testing.allocator) catch |err| {
			self.result = err;
			return;
		};
		std.testing.allocator.free(reply);
	}
};

fn testOp(id: []const u8, target: []const u8) Op {
	return .{ .id = id, .task = "s/1", .target = Target.parse(target) catch unreachable, .generation = 1, .fingerprint = 7, .wait_ms = 2000 };
}

fn waitOpen(actions: *Actions, count: usize) !void {
	for (0..400) |_| {
		actions.mutex.lockUncancelable(std.testing.io);
		var open: usize = 0;
		for (actions.entries.items) |entry| open += @intFromBool(!entry.done);
		actions.mutex.unlock(std.testing.io);
		if (open == count) return;
		try std.testing.io.sleep(.fromMilliseconds(5), .awake);
	}
	return error.NeverOpened;
}

test "one target runs in order while another does not wait" {
	var bench: Bench = .{};
	var actions = bench.actions();
	defer actions.deinit();
	var steps = [_]Step{
		.{ .bench = &bench, .mark = 'c', .hold_ms = 150, .op = testOp("1", "host/0x1") },
		.{ .bench = &bench, .mark = 't', .op = testOp("2", "host/0x2") },
		.{ .bench = &bench, .mark = 'v', .op = testOp("3", "vm:a") },
	};
	var threads: [3]std.Thread = undefined;
	for (&steps, &threads, 0..) |*step, *thread, index| {
		step.actions = &actions;
		thread.* = try std.Thread.spawn(.{}, Step.go, .{step});
		if (index < 2) try waitOpen(&actions, index + 1);
	}
	for (threads) |thread| thread.join();
	for (&steps) |*step| try step.result;
	try std.testing.expectEqualStrings("vct", bench.log[0..3]);
}

test "asking again returns the first outcome and never runs it twice" {
	var bench: Bench = .{};
	var actions = bench.actions();
	defer actions.deinit();
	var step: Step = .{ .bench = &bench, .mark = 'x', .actions = &actions, .op = testOp("1", "host") };
	step.go();
	step.go();
	try step.result;
	step.op.fingerprint = 8;
	step.go();
	try std.testing.expectError(error.OperationReused, step.result);

	var broken: Step = .{ .bench = &bench, .mark = 'y', .fail = true, .actions = &actions, .op = testOp("2", "host") };
	broken.go();
	broken.go();
	try std.testing.expectError(error.Broken, broken.result);
	try std.testing.expectEqualStrings("xy", bench.log[0..bench.len.load(.monotonic)]);
}

test "a cancelled task drops what waits and refuses what arrives late" {
	var bench: Bench = .{};
	var actions = bench.actions();
	defer actions.deinit();
	var click: Step = .{ .bench = &bench, .mark = 'c', .hold_ms = 150, .actions = &actions, .op = testOp("1", "host") };
	var typed: Step = .{ .bench = &bench, .mark = 't', .actions = &actions, .op = testOp("2", "host") };
	const one = try std.Thread.spawn(.{}, Step.go, .{&click});
	try waitOpen(&actions, 1);
	const two = try std.Thread.spawn(.{}, Step.go, .{&typed});
	try waitOpen(&actions, 2);
	actions.cancel("s/1");
	two.join();
	one.join();
	try std.testing.expectError(error.Cancelled, typed.result);
	var late: Step = .{ .bench = &bench, .mark = 'l', .actions = &actions, .op = testOp("3", "host") };
	late.go();
	try std.testing.expectError(error.Cancelled, late.result);
	late.op.task = "s/2";
	late.result = {};
	late.go();
	try late.result;
	actions.allow("s/1");
	late.op = testOp("4", "host");
	late.go();
	try late.result;
	try std.testing.expectEqualStrings("cll", bench.log[0..bench.len.load(.monotonic)]);
}

test "a running action learns that its task was cancelled" {
	const Long = struct {
		actions: *Actions,
		before: bool = true,
		after: bool = false,

		fn run(ctx: *anyopaque, allocator: Allocator) anyerror![]u8 {
			const self: *@This() = @ptrCast(@alignCast(ctx));
			self.before = stopped();
			self.actions.cancel(current.?.task);
			self.after = stopped();
			return allocator.dupe(u8, "{}");
		}
	};
	var bench: Bench = .{};
	var actions = bench.actions();
	defer actions.deinit();
	var long: Long = .{ .actions = &actions };
	std.testing.allocator.free(try actions.execute(testOp("1", "host"), .{ .ctx = &long, .run = Long.run }, std.testing.allocator));
	try std.testing.expect(!long.before and long.after);
	try std.testing.expect(current == null and !stopped());
}

test "a lost, taken, locked or changed target and a stale approval never run" {
	var bench: Bench = .{};
	var actions = bench.actions();
	defer actions.deinit();
	const cases = [_]struct { State, anyerror }{
		.{ .{ .generation = 1, .present = false }, error.TargetGone },
		.{ .{ .generation = 1, .human = true }, error.HumanControl },
		.{ .{ .generation = 1, .locked = true }, error.Locked },
		.{ .{ .generation = 2 }, error.TargetChanged },
	};
	for (cases, 0..) |case, index| {
		bench.state = case[0];
		var step: Step = .{ .bench = &bench, .mark = 'x', .actions = &actions, .op = testOp(&.{@as(u8, @intCast('a' + index))}, "vm:a") };
		step.go();
		try std.testing.expectError(case[1], step.result);
	}
	bench.state = .{ .generation = 1 };
	const now = fmt.nowMs(std.testing.io);
	for ([_]i64{ 0, now - confirm_ms - 1000, now + 5000 }, [_]anyerror{ error.NeedsConfirm, error.ConfirmExpired, error.ConfirmExpired }, 0..) |at, want, index| {
		var step: Step = .{ .bench = &bench, .mark = 'x', .actions = &actions, .op = testOp(&.{@as(u8, @intCast('m' + index))}, "vm:a") };
		step.op.needs_confirm = true;
		step.op.confirmed_ms = at;
		step.go();
		try std.testing.expectError(want, step.result);
	}
	try std.testing.expectEqual(@as(usize, 0), bench.len.load(.monotonic));
}
