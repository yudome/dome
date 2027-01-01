const std = @import("std");
const linux = std.os.linux;
const watch = @import("../lib/sys/watch.zig");

pub const Next = union(enum) {
	ok,
	after: u64,
	fail,
};

pub const Gate = struct {
	ctx: *anyopaque,
	online: *const fn (ctx: *anyopaque) bool,
};

pub const Waiter = struct {
	ctx: *anyopaque,
	wait: *const fn (ctx: *anyopaque, ms: u64) void,
};

pub const Loop = struct {
	interval_ms: u64,
	gate: ?Gate = null,
	waiter: ?Waiter = null,
	first_ms: ?u64 = null,
	max_ms: u64 = 0,
	signal: std.atomic.Value(u32) = .init(0),
	stopped: std.atomic.Value(bool) = .init(false),

	pub fn run(self: *Loop, comptime T: type, ctx: *T, comptime step: fn (*T) Next) void {
		var delay: u64 = 0;

		if (self.first_ms) |ms| self.nap(ms);

		while (!self.stopped.load(.acquire)) {
			const wait = switch (step(ctx)) {
				.ok => blk: {
					delay = 0;
					break :blk self.interval_ms;
				},
				.after => |ms| blk: {
					delay = 0;
					break :blk ms;
				},
				.fail => blk: {
					delay = backoff(self.interval_ms, self.max_ms, delay);
					break :blk delay;
				},
			};

			self.nap(wait);
		}
	}

	pub fn runQueue(self: *Loop, comptime T: type, ctx: *T, comptime step: fn (*T) void) void {
		while (true) {
			self.park();
			if (self.stopped.load(.acquire)) return;
			step(ctx);
		}
	}

	pub fn runWatch(self: *Loop, comptime T: type, ctx: *T, comptime step: fn (*T) void, watcher: *watch.Watcher) void {
		while (!self.stopped.load(.acquire)) {
			_ = watcher.next() catch continue;
			self.nap(self.interval_ms);
			while (watcher.pending()) _ = watcher.next() catch break;
			step(ctx);
		}
	}

	pub fn wake(self: *Loop) void {
		self.signal.store(1, .release);
		_ = linux.futex_3arg(&self.signal, .{ .cmd = .WAKE, .private = true }, 1);
	}

	pub fn stop(self: *Loop) void {
		self.stopped.store(true, .release);
		self.wake();
	}

	fn nap(self: *Loop, ms: u64) void {
		const gate = self.gate orelse return self.sleep(ms);

		if (gate.online(gate.ctx)) return self.sleep(ms);

		var left = ms;

		while (left > 0) {
			const slice = @min(left, 1_000);
			self.sleep(slice);
			left -= slice;
			if (self.stopped.load(.acquire) or gate.online(gate.ctx)) return;
		}
	}

	fn park(self: *Loop) void {
		while (self.signal.swap(0, .acq_rel) == 0) {
			_ = linux.futex_4arg(&self.signal, .{ .cmd = .WAIT, .private = true }, 0, null);
		}
	}

	fn sleep(self: *Loop, ms: u64) void {
		if (self.signal.swap(0, .acq_rel) != 0) return;

		if (self.waiter) |waiter| return waiter.wait(waiter.ctx, ms);

		var request = linux.timespec{
			.sec = @intCast(ms / 1000),
			.nsec = @intCast((ms % 1000) * std.time.ns_per_ms),
		};

		_ = linux.futex_4arg(&self.signal, .{ .cmd = .WAIT, .private = true }, 0, &request);
		self.signal.store(0, .release);
	}
};

pub fn backoff(interval_ms: u64, max_ms: u64, current_ms: u64) u64 {
	if (max_ms <= interval_ms) return interval_ms;
	if (current_ms < interval_ms) return interval_ms;

	return @min(max_ms, current_ms *| 2);
}

const Counter = struct {
	loop: *Loop,
	runs: usize = 0,
	stop_at: usize,
	result: Next = .ok,
	wake_each: bool = false,
	seen: [8]Next = undefined,

	fn step(self: *Counter) Next {
		self.seen[self.runs] = self.result;
		self.runs += 1;
		if (self.wake_each) self.loop.wake();
		if (self.runs >= self.stop_at) self.loop.stop();
		return self.result;
	}
};

test "loop runs the step until stopped" {
	var loop = Loop{ .interval_ms = 1 };
	var counter = Counter{ .loop = &loop, .stop_at = 3 };

	loop.run(Counter, &counter, Counter.step);

	try std.testing.expectEqual(@as(usize, 3), counter.runs);
}

test "first delay runs before the first step" {
	var loop = Loop{ .interval_ms = 1, .first_ms = 1 };
	var counter = Counter{ .loop = &loop, .stop_at = 1 };

	loop.run(Counter, &counter, Counter.step);

	try std.testing.expectEqual(@as(usize, 1), counter.runs);
}

test "wake cuts a long interval short" {
	var loop = Loop{ .interval_ms = 600_000 };
	var counter = Counter{ .loop = &loop, .stop_at = 3, .wake_each = true };

	loop.run(Counter, &counter, Counter.step);

	try std.testing.expectEqual(@as(usize, 3), counter.runs);
}

test "stop before run skips every step" {
	var loop = Loop{ .interval_ms = 600_000 };
	var counter = Counter{ .loop = &loop, .stop_at = 1 };

	loop.stop();
	loop.run(Counter, &counter, Counter.step);

	try std.testing.expectEqual(@as(usize, 0), counter.runs);
}

test "failures and overrides end the loop cleanly" {
	var loop = Loop{ .interval_ms = 1, .max_ms = 4, .stopped = .init(false) };
	var counter = Counter{ .loop = &loop, .stop_at = 2, .result = .fail };

	loop.run(Counter, &counter, Counter.step);
	try std.testing.expectEqual(@as(usize, 2), counter.runs);

	loop.stopped.store(false, .release);
	counter = Counter{ .loop = &loop, .stop_at = 1, .result = .{ .after = 1 } };
	loop.run(Counter, &counter, Counter.step);
	try std.testing.expectEqual(@as(usize, 1), counter.runs);
}

const Link = struct {
	up: bool,

	fn online(ctx: *anyopaque) bool {
		const self: *Link = @ptrCast(@alignCast(ctx));
		self.up = true;
		return false;
	}
};

test "a gated nap waits in slices until the link answers" {
	var link = Link{ .up = false };
	var loop = Loop{ .interval_ms = 1, .gate = .{ .ctx = &link, .online = Link.online } };
	var counter = Counter{ .loop = &loop, .stop_at = 1 };

	loop.run(Counter, &counter, Counter.step);

	try std.testing.expect(link.up);
	try std.testing.expectEqual(@as(usize, 1), counter.runs);
}

const Queue = struct {
	loop: *Loop,
	items: std.atomic.Value(u32) = .init(0),
	done: u32 = 0,

	fn step(self: *Queue) void {
		self.done += self.items.swap(0, .acq_rel);
		if (self.done >= 3) self.loop.stop();
	}
};

test "queue loop runs once per wake and honours a wake sent before it starts" {
	var loop = Loop{ .interval_ms = 0 };
	var queue = Queue{ .loop = &loop };

	queue.items.store(1, .release);
	loop.wake();

	const thread = try std.Thread.spawn(.{}, struct {
		fn go(l: *Loop, q: *Queue) void {
			l.runQueue(Queue, q, Queue.step);
		}
	}.go, .{ &loop, &queue });

	for (0..2) |_| {
		_ = queue.items.fetchAdd(1, .acq_rel);
		loop.wake();
	}
	thread.join();

	try std.testing.expect(queue.done >= 3);
}

test "stop before runQueue skips every step" {
	var loop = Loop{ .interval_ms = 0 };
	var queue = Queue{ .loop = &loop };

	loop.stop();
	loop.runQueue(Queue, &queue, Queue.step);

	try std.testing.expectEqual(@as(u32, 0), queue.done);
}

const Poller = struct {
	waits: usize = 0,
	last: u64 = 0,

	fn wait(ctx: *anyopaque, ms: u64) void {
		const self: *Poller = @ptrCast(@alignCast(ctx));
		self.waits += 1;
		self.last = ms;
	}
};

test "a waiter replaces the timed sleep" {
	var poller = Poller{};
	var loop = Loop{ .interval_ms = 600_000, .waiter = .{ .ctx = &poller, .wait = Poller.wait } };
	var counter = Counter{ .loop = &loop, .stop_at = 2 };

	loop.run(Counter, &counter, Counter.step);

	try std.testing.expectEqual(@as(usize, 2), counter.runs);
	try std.testing.expectEqual(@as(usize, 1), poller.waits);
	try std.testing.expectEqual(@as(u64, 600_000), poller.last);
}

test "backoff doubles from the interval up to the cap" {
	try std.testing.expectEqual(@as(u64, 1000), backoff(1000, 8000, 0));
	try std.testing.expectEqual(@as(u64, 2000), backoff(1000, 8000, 1000));
	try std.testing.expectEqual(@as(u64, 8000), backoff(1000, 8000, 5000));
	try std.testing.expectEqual(@as(u64, 8000), backoff(1000, 8000, 8000));
	try std.testing.expectEqual(@as(u64, 1000), backoff(1000, 0, 4000));
}

test "one reload consumes a burst of directory events" {
	const io = std.testing.io;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const path = try tmp.dir.realPathFileAlloc(io, ".", std.testing.allocator);
	defer std.testing.allocator.free(path);
	var watcher = try watch.Watcher.init();
	defer watcher.close();
	try watcher.add(path);
	try tmp.dir.writeFile(io, .{ .sub_path = "a", .data = "1" });
	try tmp.dir.writeFile(io, .{ .sub_path = "b", .data = "2" });

	var runner: Loop = .{ .interval_ms = 1 };
	runner.runWatch(Loop, &runner, Loop.stop, &watcher);
	try std.testing.expect(!watcher.pending());
}
