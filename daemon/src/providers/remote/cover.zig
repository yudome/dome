//! "Hide my screen": the desktop moves to a virtual monitor, the real ones go black, and the
//! seat helper holds this computer's own keyboards and mice.
const std = @import("std");
const linux = std.os.linux;
const hypr = @import("../../lib/desktop/hypr.zig");
const sock = @import("../../lib/sys/sock.zig");
const fmt = @import("../../lib/text/fmt.zig");
const stage = @import("../../services/stage.zig");
const seat = @import("seat.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const beat_ms = 2_000;
const lock_ms = 10_000;
const tick_ms = 200;

pub const End = enum { clean, escape, lost };

pub const Guard = struct {
	ctx: *anyopaque,
	lock: *const fn (ctx: *anyopaque) void,
	/// While on, a daemon that dies comes back locked.
	brace: *const fn (ctx: *anyopaque, on: bool) void,
	/// Ends the session, for a desktop that will not lock.
	leave: *const fn (ctx: *anyopaque) void,
};

pub const Stage = struct {
	raise: *const fn (io: Io, a: Allocator, size: stage.Size) anyerror![]u8 = raise,
	strike: *const fn (io: Io, a: Allocator, back: []const u8) anyerror!void = strike,
	there: *const fn (io: Io, a: Allocator) anyerror!bool = there,
	locked: *const fn (io: Io, a: Allocator) bool = hypr.locked,
};

pub const Cover = struct {
	io: Io,
	allocator: Allocator,
	guard: ?Guard = null,
	stage: Stage = .{},
	path: ?[]const u8 = null,
	lock_ms: i64 = lock_ms,
	ctx: *anyopaque = undefined,
	changed: *const fn (ctx: *anyopaque, end: ?End) void = quiet,
	on: std.atomic.Value(bool) = .init(false),
	by: std.atomic.Value(i64) = .init(0),
	beat_at: std.atomic.Value(i64) = .init(0),
	wish: std.atomic.Value(u8) = .init(keep_on),

	const keep_on = 0;

	fn quiet(_: *anyopaque, _: ?End) void {}

	pub fn covered(self: *Cover) bool {
		return self.on.load(.acquire);
	}

	pub fn beat(self: *Cover) void {
		self.beat_at.store(fmt.nowMs(self.io), .release);
	}

	pub fn end(self: *Cover, how: End) void {
		_ = self.wish.cmpxchgStrong(keep_on, @as(u8, @intFromEnum(how)) + 1, .acq_rel, .acquire);
	}

	pub fn hide(self: *Cover, by: i64, size: stage.Size) !void {
		if (self.on.swap(true, .acq_rel)) return if (self.by.load(.acquire) == by) {} else error.AlreadyHidden;
		errdefer self.on.store(false, .release);
		const guard = self.guard orelse return error.NoLock;
		const work = try self.allocator.create(Work);
		errdefer self.allocator.destroy(work);
		work.* = .{ .cover = self, .guard = guard, .line = undefined, .back = &.{} };
		work.line = sock.Connection.connect(self.path orelse seat.socketPath(), &work.buffer) catch return error.NoSeat;
		errdefer work.line.close();
		guard.brace(guard.ctx, true);
		errdefer guard.brace(guard.ctx, false);
		try work.line.writeLine("{\"hold\":true}");
		const said = try work.line.readLine() orelse return error.NoSeat;
		if (!std.mem.startsWith(u8, said, "{\"held\":")) return error.SeatIsBusy;
		errdefer work.line.writeLine("{\"done\":true}") catch {};
		work.back = try self.stage.raise(self.io, self.allocator, size);
		errdefer self.allocator.free(work.back);
		self.by.store(by, .release);
		self.wish.store(keep_on, .release);
		self.beat();
		const thread = try std.Thread.spawn(.{}, Work.run, .{work});
		thread.detach();
		self.changed(self.ctx, null);
	}

	/// After a crash: the desktop comes back to the real monitor, and the seat may let go once it is locked.
	pub fn mend(self: *Cover) void {
		if (!(self.stage.there(self.io, self.allocator) catch return)) return;
		if (!self.awaitLock(null)) if (self.guard) |guard| guard.leave(guard.ctx);
		self.stage.strike(self.io, self.allocator, "") catch {};
		var buffer: [64]u8 = undefined;
		var line = sock.Connection.connect(self.path orelse seat.socketPath(), &buffer) catch return;
		defer line.close();
		line.writeLine("{\"locked\":true}") catch {};
	}

	/// Tells `line` meanwhile that the seat must keep holding.
	fn awaitLock(self: *Cover, line: ?*sock.Connection) bool {
		const until = fmt.nowMs(self.io) + self.lock_ms;
		while (!self.stage.locked(self.io, self.allocator)) {
			if (fmt.nowMs(self.io) >= until) return false;
			if (line) |held| held.writeLine("{\"alive\":true}") catch {};
			self.io.sleep(.fromMilliseconds(50), .awake) catch return false;
		}
		return true;
	}
};

fn raise(io: Io, a: Allocator, size: stage.Size) anyerror![]u8 {
	return stage.raise(io, a, stage.name, size);
}

fn strike(io: Io, a: Allocator, back: []const u8) anyerror!void {
	return stage.strike(io, a, stage.name, back);
}

fn there(io: Io, a: Allocator) anyerror!bool {
	return stage.there(io, a, stage.name);
}

const Work = struct {
	cover: *Cover,
	guard: Guard,
	line: sock.Connection,
	back: []u8,
	buffer: [1024]u8 = undefined,

	fn run(self: *Work) void {
		const cover = self.cover;
		const how = self.watch();
		if (how != .clean) {
			self.guard.lock(self.guard.ctx);
			if (!cover.awaitLock(&self.line)) self.guard.leave(self.guard.ctx);
		}
		self.line.writeLine("{\"done\":true}") catch {};
		self.line.close();
		cover.stage.strike(cover.io, cover.allocator, self.back) catch |err| std.debug.print("hidden screen: {s}\n", .{@errorName(err)});
		self.guard.brace(self.guard.ctx, false);
		cover.allocator.free(self.back);
		cover.allocator.destroy(self);
		cover.on.store(false, .release);
		cover.changed(cover.ctx, how);
	}

	fn watch(self: *Work) End {
		var ticks: u32 = 0;
		while (true) : (ticks +%= 1) {
			const wish = self.cover.wish.load(.acquire);
			if (wish != Cover.keep_on) return @enumFromInt(wish - 1);
			if (fmt.nowMs(self.cover.io) - self.cover.beat_at.load(.acquire) > beat_ms) return .lost;
			if (ticks % 5 == 4 and !(self.cover.stage.there(self.cover.io, self.cover.allocator) catch false)) return .lost;
			self.line.writeLine("{\"alive\":true}") catch return .lost;
			var fds = [_]linux.pollfd{.{ .fd = self.line.fd, .events = linux.POLL.IN, .revents = 0 }};
			if (!self.line.waiting()) {
				_ = linux.poll(&fds, 1, tick_ms);
				if (fds[0].revents == 0) continue;
			}
			const said = (self.line.readLine() catch return .lost) orelse return .lost;
			if (std.mem.eql(u8, said, "{\"escape\":true}")) return .escape;
		}
	}
};

const Fake = struct {
	var raised: bool = false;
	var locks: std.atomic.Value(u32) = .init(0);
	var stuck: std.atomic.Value(bool) = .init(false);
	var left: std.atomic.Value(bool) = .init(false);
	var braced: std.atomic.Value(bool) = .init(false);
	var last: std.atomic.Value(u8) = .init(9);

	fn raise(_: Io, a: Allocator, _: stage.Size) anyerror![]u8 {
		raised = true;
		return a.dupe(u8, "back");
	}
	fn strike(_: Io, _: Allocator, back: []const u8) anyerror!void {
		if (std.mem.eql(u8, back, "back")) raised = false;
	}
	fn there(_: Io, _: Allocator) anyerror!bool {
		return raised;
	}
	fn isLocked(_: Io, _: Allocator) bool {
		return locks.load(.acquire) > 0 and !stuck.load(.acquire);
	}
	fn lock(_: *anyopaque) void {
		_ = locks.fetchAdd(1, .acq_rel);
	}
	fn leave(_: *anyopaque) void {
		left.store(true, .release);
	}
	fn brace(_: *anyopaque, on: bool) void {
		braced.store(on, .release);
	}
	fn changed(_: *anyopaque, how: ?End) void {
		if (how) |end| last.store(@intFromEnum(end), .release);
	}
	fn wait(want: End) !void {
		for (0..400) |_| {
			if (last.load(.acquire) == @intFromEnum(want)) return;
			try std.testing.io.sleep(.fromMilliseconds(10), .awake);
		}
		return error.Timeout;
	}
};

test "a hidden screen ends clean without a lock, and with one after Esc or silence" {
	const a = std.heap.smp_allocator;
	const path = try std.fmt.allocPrint(a, "/tmp/dome-seat-{d}", .{linux.getpid()});
	defer std.Io.Dir.cwd().deleteFile(std.testing.io, path) catch {};
	const server = try sock.Server.init(path);
	defer server.close();
	var nobody: u8 = 0;
	var cover: Cover = .{
		.io = std.testing.io,
		.allocator = a,
		.path = path,
		.guard = .{ .ctx = &nobody, .lock = Fake.lock, .brace = Fake.brace, .leave = Fake.leave },
		.lock_ms = 300,
		.stage = .{ .raise = Fake.raise, .strike = Fake.strike, .there = Fake.there, .locked = Fake.isLocked },
		.changed = Fake.changed,
	};
	for ([_]End{ .clean, .escape, .lost, .escape }, 0..) |how, round| {
		Fake.stuck.store(round == 3, .release);
		Fake.last.store(9, .release);
		Fake.locks.store(0, .release);
		const helper = try std.Thread.spawn(.{}, struct {
			fn serve(from: sock.Server, with: End) !void {
				const fd = try from.accept();
				var buffer: [1024]u8 = undefined;
				var line: sock.Connection = .{ .fd = fd, .buffer = &buffer };
				defer line.close();
				try std.testing.expectEqualStrings("{\"hold\":true}", (try line.readLine()).?);
				try line.writeLine("{\"held\":2}");
				if (with == .escape) try line.writeLine("{\"escape\":true}");
				while (try line.readLine()) |said| if (std.mem.eql(u8, said, "{\"done\":true}")) return;
				return error.NotDone;
			}
		}.serve, .{ server, how });
		try cover.hide(7, .of(0, 0));
		if (how != .escape) {
			try std.testing.expect(cover.covered() and Fake.raised);
			try std.testing.expectError(error.AlreadyHidden, cover.hide(8, .of(0, 0)));
		}
		if (how == .clean) cover.end(.clean);
		try Fake.wait(how);
		helper.join();
		try std.testing.expect(!cover.covered() and !Fake.raised and !Fake.braced.load(.acquire));
		try std.testing.expectEqual(round == 3, Fake.left.load(.acquire));
		try std.testing.expectEqual(@as(u32, if (how == .clean) 0 else 1), Fake.locks.load(.acquire));
	}
}

test "without the helper nothing is hidden" {
	var nobody: u8 = 0;
	var cover: Cover = .{ .io = std.testing.io, .allocator = std.testing.allocator, .path = "/nowhere/seat", .guard = .{ .ctx = &nobody, .lock = Fake.lock, .brace = Fake.brace, .leave = Fake.leave } };
	try std.testing.expectError(error.NoSeat, cover.hide(1, .of(0, 0)));
	try std.testing.expect(!cover.covered());
}
