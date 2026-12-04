const std = @import("std");
const sock = @import("primitives/sock.zig");
const proc = @import("primitives/proc.zig");
const hypr = @import("primitives/hypr.zig");
const json = @import("primitives/json.zig");
const configmod = @import("primitives/config.zig");
const hubmod = @import("hub.zig");
const plugins = @import("providers/plugins.zig");
const sleep = @import("primitives/sleep.zig");
const wayland = @import("primitives/wayland.zig");

const linux = std.os.linux;
const Allocator = std.mem.Allocator;
const Io = std.Io;

const Term = opaque {};
extern fn tm_spawn(argv: [*:null]const ?[*:0]const u8, envp: [*:null]const ?[*:0]const u8, cwd: [*:0]const u8, cols: c_int, rows: c_int, pid: *i32) c_int;
extern fn tm_winsize(fd: c_int, cols: c_int, rows: c_int) c_int;
extern fn tm_new(cols: c_int, rows: c_int, fd: c_int) ?*Term;
extern fn tm_free(term: *Term) void;
extern fn tm_resize(term: *Term, cols: c_int, rows: c_int) void;
extern fn tm_feed(term: *Term, bytes: [*]const u8, len: usize) void;
extern fn tm_take_damage(term: *Term) c_int;
extern fn tm_cells(term: *Term, out: [*]u32, fg: u32, bg: u32) void;

pub const magic: u32 = 0x44524759;
pub const version: u8 = 1;
pub const header_len = 22;
pub const cell_len = 12;
pub const default_bg: u32 = 0xffffffff;
pub const cell_w: u16 = 10;
pub const cell_h: u16 = 20;
pub const max_cols = 512;
pub const max_rows = 256;

const fallback_cols = 192;
const fallback_rows = 54;
const default_fg: u32 = 0xd8d8d8;
const default_back: u32 = 0x000000;
const restart_ms = 1000;
const coalesce_ms = 4;
const frame_budget_ms = 20;
const grace_ms = 500;
const read_cap = 1 << 20;
const max_clients = 16;
const sync_hold_ms = 200;

/// Finds `CSI ? 2026 h` and `CSI ? 2026 l` across reads.
pub const Sync = struct {
	at: u8 = 0,

	const prefix = "\x1b[?2026";

	pub fn step(self: *Sync, byte: u8) enum { none, begin, end } {
		if (self.at == prefix.len) {
			self.at = if (byte == prefix[0]) 1 else 0;
			return switch (byte) {
				'h' => .begin,
				'l' => .end,
				else => .none,
			};
		}
		if (byte == prefix[self.at]) {
			self.at += 1;
		} else {
			self.at = if (byte == prefix[0]) 1 else 0;
		}
		return .none;
	}
};

pub const clock_len = 48;
const ink_hold_ms = 400;
const glyph_cover = 0.3;

/// Scene time at `now` (seconds): playing runs at rate 1, easing slows from 1 to 0 over `dur`
/// along `1-(1-u)^k` and lands `dur/k` later, ramping is its mirror (rate `u^(k-1)` from 0 up to 1
/// over `dur`, then 1), still holds.
pub fn sceneTime(mode: Clock.Mode, w: f64, t: f64, dur: f64, k: f64, now: f64) f64 {
	return switch (mode) {
		.still => t,
		.playing => t + (now - w),
		.easing => blk: {
			if (dur <= 0) break :blk t;
			const u = std.math.clamp((now - w) / dur, 0, 1);
			break :blk t + dur * (1 - std.math.pow(f64, 1 - u, k)) / k;
		},
		.ramping => blk: {
			if (dur <= 0) break :blk t + (now - w);
			const u = @max(0, (now - w) / dur);
			if (u >= 1) break :blk t + dur / k + (now - w - dur);
			break :blk t + dur * std.math.pow(f64, u, k) / k;
		},
	};
}

/// The scene clock the program's time calls read through `yudae-clock.so` (`src/c/clockshim.c`):
/// 48 bytes, little-endian, `seq u32` (odd while written), `mode u32` (0 still, 1 playing,
/// 2 easing), then `w`, `t`, `dur`, `k`, `base` as f64, `w` and `base` on CLOCK_MONOTONIC in
/// seconds. The program sees `base + t`. A halted program sees a still clock, so it resumes on the
/// frame it stopped on.
pub const Clock = struct {
	pub const Mode = enum(u32) { still = 0, playing = 1, easing = 2, ramping = 3 };

	page: ?*[clock_len / 4]u32 = null,
	mode: Mode = .still,
	w: f64 = 0,
	t: f64 = 0,
	dur: f64 = 0,
	k: f64 = 3,
	halted: ?f64 = null,
	base: f64 = 0,
	seq: u32 = 0,

	pub fn time(self: *const Clock, now: f64) f64 {
		return sceneTime(self.mode, self.w, self.t, self.dur, self.k, self.halted orelse now);
	}

	fn set(self: *Clock, now: f64, mode: Mode, dur: f64) void {
		self.t = self.time(now);
		self.w = now;
		self.mode = mode;
		self.dur = dur;
		if (self.halted != null) self.halted = now;
		self.write();
	}

	pub fn reset(self: *Clock, now: f64) void {
		self.* = .{ .page = self.page, .seq = self.seq, .k = self.k, .base = now };
		self.write();
	}

	pub fn play(self: *Clock, now: f64) void {
		self.set(now, .playing, 0);
	}

	pub fn ramp(self: *Clock, now: f64, dur: f64) void {
		self.set(now, .ramping, dur);
	}

	pub fn ease(self: *Clock, now: f64, dur: f64) void {
		self.set(now, .easing, dur);
	}

	pub fn still(self: *Clock, now: f64) void {
		self.set(now, .still, 0);
	}

	pub fn halt(self: *Clock, now: f64) void {
		if (self.halted != null) return;
		self.halted = now;
		self.write();
	}

	/// Returns how long the clock was held, so deadlines can move by the same amount.
	pub fn resume_(self: *Clock, now: f64) f64 {
		const since = self.halted orelse return 0;
		self.halted = null;
		self.w += now - since;
		self.write();
		return now - since;
	}

	fn write(self: *Clock) void {
		const page = self.page orelse return;
		const held = self.halted != null;
		var body: [clock_len]u8 = undefined;
		std.mem.writeInt(u32, body[4..8], @intFromEnum(if (held) Mode.still else self.mode), .little);
		std.mem.writeInt(u64, body[8..16], @bitCast(self.w), .little);
		std.mem.writeInt(u64, body[16..24], @bitCast(if (held) self.time(0) else self.t), .little);
		std.mem.writeInt(u64, body[24..32], @bitCast(self.dur), .little);
		std.mem.writeInt(u64, body[32..40], @bitCast(self.k), .little);
		std.mem.writeInt(u64, body[40..48], @bitCast(self.base), .little);
		self.seq +%= 1;
		@atomicStore(u32, &page[0], self.seq, .seq_cst);
		for (1..clock_len / 4) |word| @atomicStore(u32, &page[word], std.mem.readInt(u32, body[word * 4 ..][0..4], .little), .seq_cst);
		self.seq +%= 1;
		@atomicStore(u32, &page[0], self.seq, .seq_cst);
	}
};

pub const InkHook = struct {
	ctx: *anyopaque,
	run: *const fn (ctx: *anyopaque, luma: f64) void,
};

/// Linear-light luminance of the top `rows` of a grid (3 words per cell), the rule wallrender uses
/// for the bar band. A glyph covers about a third of its cell.
pub fn topLuma(cells: []const u32, cols: usize, rows: usize, bg: u32) f64 {
	if (cols == 0 or rows == 0) return -1;
	var sum: f64 = 0;
	for (0..rows * cols) |at| {
		const cp = cells[at * 3];
		const back = if (cells[at * 3 + 2] == default_bg) bg else cells[at * 3 + 2];
		const cover: f64 = if (cp == 0) 0 else glyph_cover;
		sum += mixLuma(back, cells[at * 3 + 1], cover);
	}
	return sum / @as(f64, @floatFromInt(rows * cols));
}

fn mixLuma(back: u32, front: u32, cover: f64) f64 {
	const weights = [3]f64{ 0.2126, 0.7152, 0.0722 };
	var luma: f64 = 0;
	for (0..3) |channel| {
		const shift: u5 = @intCast(16 - channel * 8);
		const b = linear(@intCast(back >> shift & 0xff));
		const f = linear(@intCast(front >> shift & 0xff));
		luma += weights[channel] * (b + (f - b) * cover);
	}
	return luma;
}

fn linear(value: u8) f64 {
	const c = @as(f64, @floatFromInt(value)) / 255.0;
	return if (c <= 0.04045) c / 12.92 else std.math.pow(f64, (c + 0.055) / 1.055, 2.4);
}

pub const Header = struct {
	seq: u32,
	cols: u16,
	rows: u16,
	atlas: u8,
	cell_w: u16 = cell_w,
	cell_h: u16 = cell_h,
	bg: u32,
};

pub fn encodeHeader(out: *[header_len]u8, header: Header) void {
	std.mem.writeInt(u32, out[0..4], magic, .little);
	out[4] = version;
	std.mem.writeInt(u32, out[5..9], header.seq, .little);
	std.mem.writeInt(u16, out[9..11], header.cols, .little);
	std.mem.writeInt(u16, out[11..13], header.rows, .little);
	out[13] = header.atlas;
	std.mem.writeInt(u16, out[14..16], header.cell_w, .little);
	std.mem.writeInt(u16, out[16..18], header.cell_h, .little);
	std.mem.writeInt(u32, out[18..22], header.bg, .little);
}

pub fn decodeHeader(bytes: []const u8) ?Header {
	if (bytes.len < header_len) return null;
	if (std.mem.readInt(u32, bytes[0..4], .little) != magic or bytes[4] != version) return null;
	const header: Header = .{
		.seq = std.mem.readInt(u32, bytes[5..9], .little),
		.cols = std.mem.readInt(u16, bytes[9..11], .little),
		.rows = std.mem.readInt(u16, bytes[11..13], .little),
		.atlas = bytes[13],
		.cell_w = std.mem.readInt(u16, bytes[14..16], .little),
		.cell_h = std.mem.readInt(u16, bytes[16..18], .little),
		.bg = std.mem.readInt(u32, bytes[18..22], .little),
	};
	if (header.cols == 0 or header.rows == 0 or header.cols > max_cols or header.rows > max_rows) return null;
	return header;
}

pub fn frameLen(header: Header) usize {
	return header_len + @as(usize, header.cols) * header.rows * cell_len;
}

pub fn socketPath(io: Io, allocator: Allocator) ![]u8 {
	return std.fmt.allocPrint(allocator, "{s}/yudaemond-grid.sock", .{proc.runtimeDir(io, allocator)});
}

pub fn atlasId(name: []const u8) u8 {
	for (plugins.atlases, 0..) |known, index| {
		if (std.mem.eql(u8, known, name)) return @intCast(index);
	}
	return 0;
}

/// Columns and rows that fill a logical output of `width` x `height` with whole cells.
pub fn gridFor(width: i64, height: i64) [2]u16 {
	if (width <= 0 or height <= 0) return .{ fallback_cols, fallback_rows };
	return .{
		@intCast(std.math.clamp(@divTrunc(width, cell_w), 8, max_cols)),
		@intCast(std.math.clamp(@divTrunc(height, cell_h), 4, max_rows)),
	};
}

pub const Hook = struct {
	ctx: *anyopaque,
	run: *const fn (ctx: *anyopaque, frame: []const u8) void,
};

const Client = struct {
	fd: i32,
	buf: []u8 = &.{},
	len: usize = 0,
	off: usize = 0,
	stale: bool = false,
};

pub const Status = struct {
	id: []const u8,
	title: []const u8,
	atlas: []const u8,
	socket: []const u8,
	state: []const u8,
	cols: u16,
	rows: u16,
	seq: u32,
	clients: usize,
};

/// One terminal wallpaper program in a PTY, parsed by libghostty-vt into a cell grid that is streamed
/// to presenters over a binary socket. The loop thread owns every fd; commands only set state.
pub const Terminal = struct {
	allocator: Allocator,
	io: Io,
	hub: ?*hubmod.Hub = null,
	mutex: std.Io.Mutex = .init,
	wake_fd: i32 = -1,
	server: ?sock.Server = null,
	socket: []u8 = &.{},
	plugin_arena: std.heap.ArenaAllocator,
	spawn_arena: std.heap.ArenaAllocator,
	plugin: ?plugins.Wallpaper = null,
	requested: ?[]u8 = null,
	pid: i32 = 0,
	fd: i32 = -1,
	term: ?*Term = null,
	cols: u16 = fallback_cols,
	rows: u16 = fallback_rows,
	cells: []u32 = &.{},
	frame: []u8 = &.{},
	seq: u32 = 0,
	fg: u32 = default_fg,
	bg: u32 = default_back,
	playing: bool = false,
	locked: bool = false,
	paused: bool = false,
	hidden: bool = false,
	asleep: bool = false,
	frozen: bool = false,
	stopped: bool = false,
	crashes: u32 = 0,
	settle_ms: i64 = 2500,
	settle_at: i64 = 0,
	settle_pending: bool = false,
	ease_ms: i64 = 1800,
	easing_until: i64 = 0,
	clock: Clock = .{},
	clock_path: []u8 = &.{},
	shim: []const u8 = "",
	band_px: std.atomic.Value(i64) = .init(0),
	ink: ?InkHook = null,
	ink_sent: ?bool = null,
	ink_candidate: ?bool = null,
	ink_since: i64 = 0,
	ink_luma: f64 = -1,
	ink_due: bool = false,
	restart_at: i64 = 0,
	dirty: bool = false,
	pending_since: i64 = 0,
	last_data: i64 = 0,
	clients: std.ArrayListUnmanaged(Client) = .empty,
	snapshot: ?Hook = null,
	publish_due: bool = false,
	sync: Sync = .{},
	sync_since: i64 = 0,
	snapshot_due: bool = false,
	find: *const fn (io: Io, arena: Allocator, id: []const u8) ?plugins.Wallpaper = plugins.wallpaper,

	pub fn create(allocator: Allocator, io: Io) !*Terminal {
		const self = try allocator.create(Terminal);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.plugin_arena = .init(allocator),
			.spawn_arena = .init(allocator),
		};
		return self;
	}

	pub fn start(self: *Terminal) !void {
		const efd = linux.eventfd(0, linux.EFD.CLOEXEC | linux.EFD.NONBLOCK);
		if (sock.failed(efd)) return error.EventFd;
		self.wake_fd = @intCast(efd);
		self.socket = try socketPath(self.io, self.allocator);
		self.server = try sock.Server.init(self.socket);
		self.openClock(proc.runtimeDir(self.io, self.allocator)) catch |err| std.debug.print("yudaemond: scene clock: {s}\n", .{@errorName(err)});
		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();
	}

	fn openClock(self: *Terminal, dir: []const u8) !void {
		self.clock_path = try std.fmt.allocPrint(self.allocator, "{s}/yudaemond-clock", .{dir});
		const path = try self.allocator.dupeSentinel(u8, self.clock_path, 0);
		defer self.allocator.free(path);
		const opened = linux.open(path, .{ .ACCMODE = .RDWR, .CREAT = true, .CLOEXEC = true }, 0o644);
		if (sock.failed(opened)) return error.OpenFailed;
		const fd: i32 = @intCast(opened);
		defer _ = linux.close(fd);
		if (sock.failed(linux.ftruncate(fd, 4096))) return error.TruncateFailed;
		const mapped = linux.mmap(null, 4096, .{ .READ = true, .WRITE = true }, .{ .TYPE = .SHARED }, fd, 0);
		if (sock.failed(mapped)) return error.MapFailed;
		self.clock.page = @ptrFromInt(mapped);
		self.clock.reset(nowSec());
		if (self.shim.len == 0) self.shim = shimPath(self.allocator) catch "";
		if (self.shim.len == 0) std.debug.print("yudaemond: no yudae-clock.so next to the daemon; terminal wallpapers stop without easing\n", .{});
	}

	pub fn onInk(self: *Terminal, hook: InkHook) void {
		self.ink = hook;
	}

	pub fn active(self: *Terminal) bool {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		return self.plugin != null or self.requested != null;
	}

	/// Runs plugin `id`; an empty id stops the program and clears the grid.
	pub fn apply(self: *Terminal, id: []const u8) void {
		const copy = self.allocator.dupe(u8, id) catch return;
		self.mutex.lockUncancelable(self.io);
		if (self.requested) |old| self.allocator.free(old);
		self.requested = copy;
		self.mutex.unlock(self.io);
		self.wake();
	}

	pub fn play(self: *Terminal) void {
		self.mutex.lockUncancelable(self.io);
		self.resumeScene();
		self.settle_pending = false;
		self.mutex.unlock(self.io);
		self.changed();
	}

	/// Eases the scene to a stop instead of cutting it: the clock slows to 0 over `ease_ms`.
	pub fn settle(self: *Terminal) void {
		self.mutex.lockUncancelable(self.io);
		self.settle_pending = false;
		self.beginEase(nowMs());
		self.mutex.unlock(self.io);
		self.changed();
	}

	fn resumeScene(self: *Terminal) void {
		self.playing = true;
		self.frozen = false;
		self.settle_at = 0;
		self.easing_until = 0;
		self.clock.play(nowSec());
	}

	fn beginEase(self: *Terminal, now: i64) void {
		self.settle_at = 0;
		if (!self.playing or self.easing_until > 0) return;
		if (self.ease_ms <= 0) return self.stopScene();
		self.clock.ease(nowSec(), @as(f64, @floatFromInt(self.ease_ms)) / 1000.0);
		self.easing_until = now + self.ease_ms;
	}

	fn stopScene(self: *Terminal) void {
		self.easing_until = 0;
		self.playing = false;
		self.clock.still(nowSec());
		self.snapshot_due = true;
		self.publish_due = true;
		if (self.ink_candidate) |verdict| self.sendInk(verdict);
	}

	pub fn pause(self: *Terminal, paused: bool) void {
		self.mutex.lockUncancelable(self.io);
		self.paused = paused;
		self.mutex.unlock(self.io);
		self.changed();
	}

	/// Pause rules and screen-off: the program stops while nothing can see it.
	pub fn hide(self: *Terminal, hidden: bool) void {
		self.mutex.lockUncancelable(self.io);
		const same = self.hidden == hidden;
		self.hidden = hidden;
		self.mutex.unlock(self.io);
		if (!same) self.changed();
	}

	/// The machine is going to sleep: nothing is visible until it wakes.
	pub fn suspendFor(self: *Terminal, asleep: bool) void {
		self.mutex.lockUncancelable(self.io);
		self.asleep = asleep;
		self.mutex.unlock(self.io);
		self.changed();
	}

	/// The lock loops for its whole length; unlocking settles the desktop again.
	pub fn lock(self: *Terminal, locked: bool) void {
		self.mutex.lockUncancelable(self.io);
		const was = self.locked;
		self.locked = locked;
		if (locked and !was and self.plugin != null) {
			self.resumeScene();
			if (self.ease_ms > 0) self.clock.ramp(nowSec(), @as(f64, @floatFromInt(self.ease_ms)) / 1000.0);
		}
		if (was and !locked) self.beginEase(nowMs());
		self.mutex.unlock(self.io);
		if (was != locked) self.saveSnapshot();
		self.changed();
	}

	pub fn onSnapshot(self: *Terminal, hook: Hook) void {
		self.snapshot = hook;
	}

	/// A copy of the latest frame (header + cells), or null when no program ran yet.
	pub fn latest(self: *Terminal, allocator: Allocator) ?[]u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		if (self.frame.len == 0) return null;
		return allocator.dupe(u8, self.frame) catch null;
	}

	pub fn status(self: *Terminal, arena: Allocator) ?Status {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const plugin = self.plugin orelse return null;
		return .{
			.id = arena.dupe(u8, plugin.id) catch return null,
			.title = arena.dupe(u8, plugin.title) catch return null,
			.atlas = arena.dupe(u8, plugin.atlas) catch return null,
			.socket = arena.dupe(u8, self.socket) catch return null,
			.state = self.stateName(),
			.cols = self.cols,
			.rows = self.rows,
			.seq = self.seq,
			.clients = self.clients.items.len,
		};
	}

	fn stateName(self: *Terminal) []const u8 {
		if (self.pid == 0) return if (self.restart_at > 0) "crashed" else if (self.frozen) "frozen" else "off";
		if (self.paused) return "paused";
		if (self.locked) return "locked";
		if (self.playing) return if (self.stopped) "waiting" else if (self.easing_until > 0) "settling" else "playing";
		return "settled";
	}

	fn changed(self: *Terminal) void {
		self.wake();
		if (self.hub) |hub| hub.publish();
	}

	fn wake(self: *Terminal) void {
		if (self.wake_fd < 0) return;
		const one: u64 = 1;
		_ = linux.write(self.wake_fd, std.mem.asBytes(&one), 8);
	}

	fn saveSnapshot(self: *Terminal) void {
		const hook = self.snapshot orelse return;
		const frame = self.latest(self.allocator) orelse return;
		defer self.allocator.free(frame);
		hook.run(hook.ctx, frame);
	}

	fn loop(self: *Terminal) void {
		var fds: [3 + max_clients]linux.pollfd = undefined;
		var buffer: [65536]u8 = undefined;

		while (true) {
			self.mutex.lockUncancelable(self.io);
			const timeout = self.prepare();
			const count = self.pollSet(&fds);
			var due = self.takeDue();
			self.mutex.unlock(self.io);
			self.flushDue(due);

			_ = linux.poll(&fds, count, timeout);

			self.mutex.lockUncancelable(self.io);
			self.handle(fds[0..count], &buffer);
			due = self.takeDue();
			self.mutex.unlock(self.io);
			self.flushDue(due);
		}
	}

	const Due = struct { publish: bool, snapshot: bool, ink: ?f64 };

	fn takeDue(self: *Terminal) Due {
		const due: Due = .{ .publish = self.publish_due, .snapshot = self.snapshot_due, .ink = if (self.ink_due) self.ink_luma else null };
		self.publish_due = false;
		self.snapshot_due = false;
		self.ink_due = false;
		return due;
	}

	fn flushDue(self: *Terminal, due: Due) void {
		if (due.ink) |luma| if (self.ink) |hook| hook.run(hook.ctx, luma);
		if (due.snapshot) self.saveSnapshot();
		if (due.publish) if (self.hub) |hub| hub.publish();
	}

	fn prepare(self: *Terminal) i32 {
		const now = nowMs();

		if (self.requested) |id| {
			self.requested = null;
			defer self.allocator.free(id);
			self.stopChild();
			self.load(id);
			self.publish_due = true;
		}

		if (self.restart_at > 0 and now >= self.restart_at) self.restart_at = 0;
		if (self.plugin != null and self.pid == 0 and !self.frozen and self.restart_at == 0) {
			self.spawnChild() catch {
				self.restart_at = now + restart_ms;
			};
			self.publish_due = true;
		}

		if (self.settle_at > 0 and now >= self.settle_at and !self.locked) self.beginEase(now);
		if (self.easing_until > 0 and now >= self.easing_until and !self.stopped) self.stopScene();

		self.reconcile();

		if (self.dirty and !self.holding(now) and (now - self.last_data >= coalesce_ms or now - self.pending_since >= frame_budget_ms)) self.publishFrame();

		var timeout: i64 = -1;
		if (self.dirty) timeout = if (self.holding(now)) self.sync_since + sync_hold_ms - now else @max(0, @min(self.last_data + coalesce_ms, self.pending_since + frame_budget_ms) - now);
		if (self.settle_at > 0) timeout = minTimeout(timeout, self.settle_at - now);
		if (self.easing_until > 0 and !self.stopped) timeout = minTimeout(timeout, self.easing_until - now);
		if (self.restart_at > 0) timeout = minTimeout(timeout, self.restart_at - now);

		return @intCast(std.math.clamp(timeout, -1, 60_000));
	}

	fn pollSet(self: *Terminal, fds: []linux.pollfd) usize {
		fds[0] = .{ .fd = self.wake_fd, .events = linux.POLL.IN, .revents = 0 };
		fds[1] = .{ .fd = if (self.server) |server| server.fd else -1, .events = linux.POLL.IN, .revents = 0 };
		fds[2] = .{ .fd = if (self.stopped) -1 else self.fd, .events = linux.POLL.IN, .revents = 0 };
		var count: usize = 3;
		for (self.clients.items) |client| {
			var events: i16 = linux.POLL.IN;
			if (client.off < client.len) events |= linux.POLL.OUT;
			fds[count] = .{ .fd = client.fd, .events = events, .revents = 0 };
			count += 1;
		}
		return count;
	}

	fn handle(self: *Terminal, fds: []const linux.pollfd, buffer: []u8) void {
		if (fds[0].revents != 0) {
			var value: u64 = 0;
			_ = linux.read(self.wake_fd, std.mem.asBytes(&value), 8);
		}

		var index: usize = fds.len;
		while (index > 3) {
			index -= 1;
			const slot = index - 3;
			if (slot >= self.clients.items.len) continue;
			const revents = fds[index].revents;
			if (revents == 0) continue;
			const client = &self.clients.items[slot];
			if (revents & (linux.POLL.HUP | linux.POLL.ERR | linux.POLL.NVAL) != 0) {
				self.dropClient(slot);
				continue;
			}
			if (revents & linux.POLL.IN != 0) {
				const got = linux.recvfrom(client.fd, buffer.ptr, buffer.len, linux.MSG.DONTWAIT, null, null);
				if (got == 0 or (sock.failed(got) and errno(got) != .AGAIN)) {
					self.dropClient(slot);
					continue;
				}
			}
			if (revents & linux.POLL.OUT != 0 and !self.flush(client)) self.dropClient(slot);
		}

		if (fds[2].fd >= 0 and fds[2].fd == self.fd and fds[2].revents != 0) self.readChild(buffer);

		if (fds[1].revents & linux.POLL.IN != 0) self.acceptClient();
	}

	fn acceptClient(self: *Terminal) void {
		const server = self.server orelse return;
		const fd = server.accept() catch return;
		if (self.clients.items.len >= max_clients) {
			_ = linux.close(fd);
			return;
		}
		self.clients.append(self.allocator, .{ .fd = fd }) catch {
			_ = linux.close(fd);
			return;
		};
		const client = &self.clients.items[self.clients.items.len - 1];
		if (self.frame.len > 0 and !self.load_frame(client)) {
			self.dropClient(self.clients.items.len - 1);
			return;
		}
		self.publish_due = true;
	}

	fn dropClient(self: *Terminal, slot: usize) void {
		const client = self.clients.orderedRemove(slot);
		_ = linux.close(client.fd);
		self.allocator.free(client.buf);
		self.publish_due = true;
	}

	fn load_frame(self: *Terminal, client: *Client) bool {
		if (client.buf.len < self.frame.len) {
			self.allocator.free(client.buf);
			client.buf = self.allocator.alloc(u8, self.frame.len) catch return false;
		}
		@memcpy(client.buf[0..self.frame.len], self.frame);
		client.len = self.frame.len;
		client.off = 0;
		client.stale = false;
		return self.flush(client);
	}

	/// Writes what the socket takes now. A client still sending an older frame is marked stale and
	/// gets only the newest one once it catches up, so a slow presenter never queues frames.
	fn flush(self: *Terminal, client: *Client) bool {
		while (client.off < client.len) {
			const sent = linux.sendto(client.fd, client.buf[client.off..].ptr, client.len - client.off, linux.MSG.DONTWAIT | linux.MSG.NOSIGNAL, null, 0);
			if (sock.failed(sent)) return errno(sent) == .AGAIN;
			if (sent == 0) return false;
			client.off += sent;
		}
		if (client.stale) return self.load_frame(client);
		return true;
	}

	fn readChild(self: *Terminal, buffer: []u8) void {
		var total: usize = 0;
		while (total < read_cap) {
			const got = linux.read(self.fd, buffer.ptr, buffer.len);
			if (sock.failed(got)) {
				if (errno(got) == .AGAIN or errno(got) == .INTR) break;
				self.childGone();
				return;
			}
			if (got == 0) {
				self.childGone();
				return;
			}
			total += got;
			self.feed(buffer[0..got]);
		}
		const term = self.term orelse return;
		if (tm_take_damage(term) == 0) return;
		const now = nowMs();
		if (!self.dirty) self.pending_since = now;
		self.dirty = true;
		self.last_data = now;
	}

	/// Feeds libghostty-vt and cuts a frame at every end of a synchronized update (`CSI ? 2026 l`), so a
	/// program that brackets its frames never shows half of one.
	fn feed(self: *Terminal, bytes: []const u8) void {
		const term = self.term orelse return;
		var from: usize = 0;
		for (bytes, 0..) |byte, index| {
			switch (self.sync.step(byte)) {
				.none => {},
				.begin => {
					self.sync_since = nowMs();
				},
				.end => {
					tm_feed(term, bytes[from..].ptr, index + 1 - from);
					from = index + 1;
					self.sync_since = 0;
					_ = tm_take_damage(term);
					self.publishFrame();
				},
			}
		}
		if (from < bytes.len) tm_feed(term, bytes[from..].ptr, bytes.len - from);
	}

	fn holding(self: *Terminal, now: i64) bool {
		return self.sync_since > 0 and now - self.sync_since < sync_hold_ms;
	}

	fn publishFrame(self: *Terminal) void {
		self.dirty = false;
		const term = self.term orelse return;
		const plugin = self.plugin orelse return;
		const cell_count = @as(usize, self.cols) * self.rows;
		if (self.cells.len != cell_count * 3) {
			self.allocator.free(self.cells);
			self.cells = self.allocator.alloc(u32, cell_count * 3) catch {
				self.cells = &.{};
				return;
			};
		}
		tm_cells(term, self.cells.ptr, self.fg, self.bg);

		const len = header_len + cell_count * cell_len;
		if (self.frame.len != len) {
			self.allocator.free(self.frame);
			self.frame = self.allocator.alloc(u8, len) catch {
				self.frame = &.{};
				return;
			};
		}
		self.seq +%= 1;
		encodeHeader(self.frame[0..header_len], .{ .seq = self.seq, .cols = self.cols, .rows = self.rows, .atlas = atlasId(plugin.atlas), .bg = self.bg });
		for (self.cells, 0..) |word, at| std.mem.writeInt(u32, self.frame[header_len + at * 4 ..][0..4], word, .little);
		if (plugin.ink.len == 0) self.measureInk();

		var slot: usize = self.clients.items.len;
		while (slot > 0) {
			slot -= 1;
			const client = &self.clients.items[slot];
			if (client.off < client.len) {
				client.stale = true;
				continue;
			}
			if (!self.load_frame(client)) self.dropClient(slot);
		}
	}

	/// The bar ink follows the rows under the bar once a verdict has held for `ink_hold_ms`,
	/// so a scene that flickers across the line does not flip the bar every frame.
	fn measureInk(self: *Terminal) void {
		const band = self.band_px.load(.monotonic);
		const rows: usize = if (band <= 0) 2 else @intCast(std.math.clamp(@divTrunc(band + cell_h - 1, cell_h), 1, self.rows));
		const luma = topLuma(self.cells, self.cols, @min(rows, self.rows), self.bg);
		const verdict = wayland.isBlack(luma);
		const now = nowMs();
		self.ink_luma = luma;
		if (self.ink_candidate != verdict) {
			self.ink_candidate = verdict;
			self.ink_since = now;
		}
		if (self.ink_sent != verdict and (self.ink_sent == null or now - self.ink_since >= ink_hold_ms)) self.sendInk(verdict);
	}

	fn sendInk(self: *Terminal, verdict: bool) void {
		if (self.ink_sent == verdict or self.ink == null) return;
		self.ink_sent = verdict;
		self.ink_due = true;
	}

	fn wantRun(self: *Terminal) bool {
		return self.clients.items.len > 0 and !self.paused and !self.hidden and !self.asleep and (self.playing or self.locked);
	}

	fn reconcile(self: *Terminal) void {
		if (self.pid == 0) return;
		const run = self.wantRun();
		if (run and self.settle_pending and !self.locked) {
			self.settle_pending = false;
			self.settle_at = nowMs() + self.settle_ms;
		}
		if (run and self.stopped) {
			const held: i64 = @intFromFloat(self.clock.resume_(nowSec()) * 1000);
			if (self.easing_until > 0) self.easing_until += held;
			_ = linux.kill(-self.pid, linux.SIG.CONT);
			self.stopped = false;
		} else if (!run and !self.stopped) {
			self.clock.halt(nowSec());
			_ = linux.kill(-self.pid, linux.SIG.STOP);
			self.stopped = true;
		}
	}

	fn load(self: *Terminal, id: []const u8) void {
		_ = self.plugin_arena.reset(.retain_capacity);
		self.plugin = null;
		self.frozen = false;
		self.restart_at = 0;
		self.crashes = 0;
		self.dirty = false;
		self.allocator.free(self.frame);
		self.frame = &.{};
		if (id.len == 0) return;

		const arena = self.plugin_arena.allocator();
		const found = self.find(self.io, arena, id) orelse {
			std.debug.print("yudaemond: wallpaper plugin {s} not found\n", .{id});
			return;
		};
		self.plugin = found;

		if (configmod.Config.load(self.io, arena)) |cfg| {
			self.settle_ms = @max(0, cfg.integer("wallpaperSceneSettleMs", 2500));
			self.ease_ms = std.math.clamp(cfg.integer("wallpaperSceneEaseMs", 1800), 0, 10_000);
		} else |_| {}
		if (found.settle_ms) |ms| self.settle_ms = ms;
		if (found.ease_ms) |ms| self.ease_ms = ms;
		self.clock.k = found.curve orelse 3;

		const size = primarySize(self.io, arena);
		self.cols = size[0];
		self.rows = size[1];
		self.playing = true;
		self.settle_at = 0;
		self.easing_until = 0;
		self.settle_pending = self.settle_ms > 0;
		self.clock.reset(nowSec());
		self.clock.play(nowSec());
		self.ink_sent = null;
		self.ink_candidate = null;
	}

	fn spawnChild(self: *Terminal) !void {
		const plugin = self.plugin orelse return;
		_ = self.spawn_arena.reset(.retain_capacity);
		const arena = self.spawn_arena.allocator();

		const argv = try arena.allocSentinel(?[*:0]const u8, plugin.command.len, null);
		for (plugin.command, 0..) |arg, index| argv[index] = (try arena.dupeSentinel(u8, arg, 0)).ptr;

		var env: std.ArrayListUnmanaged(?[*:0]const u8) = .empty;
		if (proc.environ(self.io, arena)) |block| {
			var it = std.mem.splitScalar(u8, block, 0);
			while (it.next()) |entry| {
				if (entry.len == 0 or overridden(entry)) continue;
				try env.append(arena, (try arena.dupeSentinel(u8, entry, 0)).ptr);
			}
		}
		for ([_][]const u8{ "TERM=xterm-256color", "COLORTERM=truecolor" }) |entry| try env.append(arena, (try arena.dupeSentinel(u8, entry, 0)).ptr);
		try env.append(arena, (try std.fmt.allocPrintSentinel(arena, "COLUMNS={d}", .{self.cols}, 0)).ptr);
		try env.append(arena, (try std.fmt.allocPrintSentinel(arena, "LINES={d}", .{self.rows}, 0)).ptr);
		try env.append(arena, (try std.fmt.allocPrintSentinel(arena, "YUDAE_WALLPAPER={s}", .{plugin.id}, 0)).ptr);
		if (self.clock.page != null and self.shim.len > 0) {
			try env.append(arena, (try std.fmt.allocPrintSentinel(arena, "YUDAE_CLOCK={s}", .{self.clock_path}, 0)).ptr);
			const preload = proc.env(self.io, arena, "LD_PRELOAD") orelse "";
			try env.append(arena, (try std.fmt.allocPrintSentinel(arena, "LD_PRELOAD={s}{s}{s}", .{ self.shim, if (preload.len > 0) ":" else "", preload }, 0)).ptr);
		}
		try env.append(arena, null);
		const envp: [*:null]const ?[*:0]const u8 = @ptrCast(env.items.ptr);

		const cwd = try arena.dupeSentinel(u8, plugin.dir, 0);

		var pid: i32 = 0;
		const fd = tm_spawn(argv.ptr, envp, cwd.ptr, self.cols, self.rows, &pid);
		if (fd < 0) return error.SpawnFailed;

		const term = tm_new(self.cols, self.rows, fd) orelse {
			_ = linux.kill(-pid, linux.SIG.KILL);
			_ = linux.close(fd);
			_ = reap(pid, true);
			return error.TerminalFailed;
		};
		self.pid = pid;
		self.fd = fd;
		self.term = term;
		self.stopped = false;
		_ = self.clock.resume_(nowSec());
		self.dirty = true;
		self.pending_since = nowMs();
		self.last_data = self.pending_since;
	}

	fn childGone(self: *Terminal) void {
		const pid = self.pid;
		self.closeChild();
		const clean = reap(pid, false);
		if (clean) {
			self.frozen = true;
			self.crashes = 0;
		} else {
			if (self.crashes == 0) std.debug.print("yudaemond: wallpaper program {s} exited; restarting\n", .{if (self.plugin) |p| p.id else "?"});
			self.crashes +|= 1;
			self.restart_at = nowMs() + restart_ms;
		}
		self.publish_due = true;
	}

	fn closeChild(self: *Terminal) void {
		if (self.term) |term| {
			if (self.dirty) self.publishFrame();
			tm_free(term);
		}
		self.term = null;
		if (self.fd >= 0) _ = linux.close(self.fd);
		self.fd = -1;
		self.pid = 0;
		self.stopped = false;
	}

	fn stopChild(self: *Terminal) void {
		const pid = self.pid;
		if (pid == 0) return;
		self.closeChild();
		_ = linux.kill(-pid, linux.SIG.TERM);
		_ = linux.kill(-pid, linux.SIG.CONT);
		var waited: u32 = 0;
		while (waited < grace_ms) : (waited += 10) {
			var code: i32 = 0;
			const got = linux.waitpid(pid, &code, linux.W.NOHANG);
			if (sock.failed(got) or got == pid) return;
			sleep.ms(10);
		}
		_ = linux.kill(-pid, linux.SIG.KILL);
		_ = reap(pid, true);
	}

	pub fn shutdown(self: *Terminal) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		self.stopChild();
	}

	/// The size the primary output fits, also re-read whenever play resumes.
	pub fn resize(self: *Terminal, cols: u16, rows: u16) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		if (cols == self.cols and rows == self.rows) return;
		self.cols = cols;
		self.rows = rows;
		if (self.term) |term| {
			tm_resize(term, cols, rows);
			_ = tm_winsize(self.fd, cols, rows);
			self.dirty = true;
			self.pending_since = nowMs();
			self.last_data = self.pending_since;
		}
		self.wake();
	}
};

/// `yudae-clock.so` lives in `../lib/yudae/` from the daemon binary, in the build and installed.
fn shimPath(allocator: Allocator) ![]u8 {
	var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	const got = linux.readlink("/proc/self/exe", &buffer, buffer.len);
	if (sock.failed(got)) return error.NoExe;
	const bin = std.fs.path.dirname(buffer[0..got]) orelse return error.NoExe;
	const path = try std.fmt.allocPrint(allocator, "{s}/../lib/yudae/yudae-clock.so", .{bin});
	const z = try allocator.dupeSentinel(u8, path, 0);
	defer allocator.free(z);
	if (sock.failed(linux.access(z, linux.R_OK))) {
		allocator.free(path);
		return error.Missing;
	}
	return path;
}

fn overridden(entry: []const u8) bool {
	for ([_][]const u8{ "TERM=", "COLORTERM=", "COLUMNS=", "LINES=", "YUDAE_WALLPAPER=", "YUDAE_CLOCK=", "LD_PRELOAD=" }) |prefix| {
		if (std.mem.startsWith(u8, entry, prefix)) return true;
	}
	return false;
}

/// True for a clean `exit(0)`: the program froze itself and waits for play.
fn reap(pid: i32, block: bool) bool {
	var code: i32 = 0;
	var tries: u32 = 0;
	while (true) : (tries += 1) {
		const got = linux.waitpid(pid, &code, if (block) 0 else linux.W.NOHANG);
		if (sock.failed(got)) return false;
		if (got == pid) return linux.W.IFEXITED(@bitCast(code)) and linux.W.EXITSTATUS(@bitCast(code)) == 0;
		if (tries >= 50) {
			_ = linux.kill(-pid, linux.SIG.KILL);
			_ = reap(pid, true);
			return false;
		}
		sleep.ms(2);
	}
}

fn primarySize(io: Io, arena: Allocator) [2]u16 {
	const raw = hypr.request(io, arena, "j/monitors") catch return gridFor(0, 0);
	return gridFor(monitorLogical(arena, raw)[0], monitorLogical(arena, raw)[1]);
}

/// Logical size of the focused output (the first one when none is focused).
pub fn monitorLogical(arena: Allocator, raw: []const u8) [2]i64 {
	const parsed = json.parse(arena, raw) catch return .{ 0, 0 };
	const monitors = json.list(parsed.value);
	if (monitors.len == 0) return .{ 0, 0 };
	var pick = monitors[0];
	for (monitors) |monitor| {
		if (json.field(monitor, "focused")) |focused| if (focused == .bool and focused.bool) {
			pick = monitor;
			break;
		};
	}
	const scale = @max(0.25, json.numberAt(pick, "scale"));
	var width: i64 = @intFromFloat(json.numberAt(pick, "width") / scale);
	var height: i64 = @intFromFloat(json.numberAt(pick, "height") / scale);
	if (@mod(json.integer(json.field(pick, "transform")), 2) == 1) std.mem.swap(i64, &width, &height);
	return .{ width, height };
}

fn minTimeout(current: i64, candidate: i64) i64 {
	const next = @max(0, candidate);
	return if (current < 0) next else @min(current, next);
}

fn errno(result: usize) linux.E {
	return linux.errno(result);
}

fn nowSec() f64 {
	var ts: linux.timespec = undefined;
	_ = linux.clock_gettime(.MONOTONIC, &ts);
	return @as(f64, @floatFromInt(ts.sec)) + @as(f64, @floatFromInt(ts.nsec)) / 1e9;
}

fn nowMs() i64 {
	var ts: linux.timespec = undefined;
	_ = linux.clock_gettime(.MONOTONIC, &ts);
	return ts.sec * 1000 + @divTrunc(ts.nsec, 1000000);
}

/// Text rows of a frame, the way a terminal shows it: one line per row, trailing blanks trimmed.
pub fn frameText(allocator: Allocator, frame: []const u8) ![]u8 {
	const header = decodeHeader(frame) orelse return error.BadFrame;
	if (frame.len < frameLen(header)) return error.BadFrame;
	var out: std.Io.Writer.Allocating = .init(allocator);
	errdefer out.deinit();
	var row: usize = 0;
	while (row < header.rows) : (row += 1) {
		var line: std.ArrayListUnmanaged(u8) = .empty;
		defer line.deinit(allocator);
		var wide = false;
		var col: usize = 0;
		while (col < header.cols) : (col += 1) {
			const at = header_len + (row * header.cols + col) * cell_len;
			const cp = std.mem.readInt(u32, frame[at..][0..4], .little);
			const after_wide = wide;
			wide = isWide(cp);
			if (cp == 0) {
				if (!after_wide) try line.append(allocator, ' ');
				continue;
			}
			var utf8: [4]u8 = undefined;
			const n = std.unicode.utf8Encode(@intCast(@min(cp, 0x10ffff)), &utf8) catch {
				try line.append(allocator, '?');
				continue;
			};
			try line.appendSlice(allocator, utf8[0..n]);
		}
		try out.writer.writeAll(std.mem.trimEnd(u8, line.items, " "));
		try out.writer.writeAll("\n");
	}
	return out.toOwnedSlice();
}

fn isWide(cp: u32) bool {
	return (cp >= 0x1100 and cp <= 0x115f) or (cp >= 0x2e80 and cp <= 0xa4cf) or (cp >= 0xac00 and cp <= 0xd7a3) or (cp >= 0xf900 and cp <= 0xfaff) or (cp >= 0xfe30 and cp <= 0xfe4f) or (cp >= 0xff00 and cp <= 0xff60) or (cp >= 0xffe0 and cp <= 0xffe6) or (cp >= 0x1f300 and cp <= 0x1f64f) or (cp >= 0x1f900 and cp <= 0x1f9ff) or (cp >= 0x20000 and cp <= 0x3fffd);
}

test "a grid header round trips and rejects foreign bytes" {
	var bytes: [header_len]u8 = undefined;
	encodeHeader(&bytes, .{ .seq = 7, .cols = 192, .rows = 54, .atlas = 1, .bg = 0x101010 });
	try std.testing.expectEqualStrings("YGRD", bytes[0..4]);
	const header = decodeHeader(&bytes).?;
	try std.testing.expectEqual(@as(u32, 7), header.seq);
	try std.testing.expectEqual(@as(u16, 192), header.cols);
	try std.testing.expectEqual(@as(u16, 54), header.rows);
	try std.testing.expectEqual(@as(u8, 1), header.atlas);
	try std.testing.expectEqual(cell_w, header.cell_w);
	try std.testing.expectEqual(@as(u32, 0x101010), header.bg);
	try std.testing.expectEqual(@as(usize, header_len + 192 * 54 * 12), frameLen(header));

	bytes[4] = 9;
	try std.testing.expect(decodeHeader(&bytes) == null);
	try std.testing.expect(decodeHeader(bytes[0..10]) == null);
}

test "synchronized updates are found even when a read splits them" {
	var sync: Sync = .{};
	var events: std.ArrayListUnmanaged(u8) = .empty;
	defer events.deinit(std.testing.allocator);
	for ("ab\x1b[?2026hxx\x1b[?20\x1b[?2026") |byte| switch (sync.step(byte)) {
		.begin => try events.append(std.testing.allocator, 'b'),
		.end => try events.append(std.testing.allocator, 'e'),
		.none => {},
	};
	for ("ly\x1b[?2026l") |byte| switch (sync.step(byte)) {
		.begin => try events.append(std.testing.allocator, 'b'),
		.end => try events.append(std.testing.allocator, 'e'),
		.none => {},
	};
	try std.testing.expectEqualStrings("bee", events.items);
}

test "the scene clock eases to a stop and resumes on the frame it stopped" {
	const eps = 1e-9;
	try std.testing.expectApproxEqAbs(@as(f64, 7), sceneTime(.playing, 10, 5, 0, 3, 12), eps);
	try std.testing.expectApproxEqAbs(@as(f64, 5), sceneTime(.easing, 10, 5, 1.5, 3, 10), eps);
	try std.testing.expectApproxEqAbs(@as(f64, 5.5), sceneTime(.easing, 10, 5, 1.5, 3, 11.5), eps);
	try std.testing.expectApproxEqAbs(@as(f64, 5.5), sceneTime(.easing, 10, 5, 1.5, 3, 99), eps);
	const early = sceneTime(.easing, 10, 5, 1.5, 3, 10.001) - 5;
	try std.testing.expectApproxEqAbs(@as(f64, 0.001), early, 1e-5);

	var words: [1024]u32 align(4096) = @splat(0);
	var clock: Clock = .{ .page = words[0 .. clock_len / 4] };
	clock.play(100);
	clock.ease(102, 1.5);
	clock.still(110);
	try std.testing.expectApproxEqAbs(@as(f64, 2.5), clock.time(200), eps);

	clock.play(200);
	clock.halt(201);
	try std.testing.expectApproxEqAbs(@as(f64, 3.5), clock.time(250), eps);
	const bytes = std.mem.sliceAsBytes(words[0 .. clock_len / 4]);
	try std.testing.expectEqual(@as(u32, 0), std.mem.readInt(u32, bytes[4..8], .little));
	try std.testing.expectApproxEqAbs(@as(f64, 3.5), @as(f64, @bitCast(std.mem.readInt(u64, bytes[16..24], .little))), eps);
	try std.testing.expectEqual(@as(u32, 0), std.mem.readInt(u32, bytes[0..4], .little) & 1);

	try std.testing.expectApproxEqAbs(@as(f64, 49), clock.resume_(250), eps);
	try std.testing.expectApproxEqAbs(@as(f64, 4.5), clock.time(251), eps);
	try std.testing.expectEqual(@as(u32, 1), std.mem.readInt(u32, bytes[4..8], .little));
}

test "the lock ramps the scene up as the mirror of the settle" {
	const eps = 1e-9;
	try std.testing.expectApproxEqAbs(@as(f64, 5), sceneTime(.ramping, 10, 5, 1.5, 3, 10), eps);
	try std.testing.expectApproxEqAbs(@as(f64, 5.5), sceneTime(.ramping, 10, 5, 1.5, 3, 11.5), eps);
	try std.testing.expectApproxEqAbs(@as(f64, 6.5), sceneTime(.ramping, 10, 5, 1.5, 3, 12.5), eps);
	const slow = sceneTime(.ramping, 10, 5, 1.5, 3, 10.1) - 5;
	const fast = sceneTime(.ramping, 10, 5, 1.5, 3, 11.5) - sceneTime(.ramping, 10, 5, 1.5, 3, 11.4);
	try std.testing.expect(slow < 0.01 and fast > 0.09);
	const rate_in = (sceneTime(.ramping, 10, 5, 1.5, 3, 11.0) - sceneTime(.ramping, 10, 5, 1.5, 3, 10.999)) / 0.001;
	const rate_out = (sceneTime(.easing, 10, 5, 1.5, 3, 10.501) - sceneTime(.easing, 10, 5, 1.5, 3, 10.5)) / 0.001;
	try std.testing.expectApproxEqAbs(rate_out, rate_in, 1e-3);
}

test "the bar band reads the grid rows under the bar in linear light" {
	const dark = [_]u32{ 0, 0xffffff, default_bg, 0, 0xffffff, default_bg };
	try std.testing.expectApproxEqAbs(@as(f64, 0), topLuma(&dark, 2, 1, 0x000000), 1e-9);
	const white = [_]u32{ 0, 0, 0xffffff, 0, 0, 0xffffff };
	try std.testing.expectApproxEqAbs(@as(f64, 1), topLuma(&white, 2, 1, 0x000000), 1e-9);
	const glyphs = [_]u32{ '@', 0xffffff, default_bg, '@', 0xffffff, default_bg };
	try std.testing.expectApproxEqAbs(@as(f64, glyph_cover), topLuma(&glyphs, 2, 1, 0x000000), 1e-9);
	try std.testing.expect(!wayland.isBlack(topLuma(&dark, 2, 1, 0x000000)));
	try std.testing.expect(wayland.isBlack(topLuma(&white, 2, 1, 0x000000)));
}

test "the grid fills the logical output with whole cells" {
	try std.testing.expectEqual([2]u16{ 192, 54 }, gridFor(1920, 1080));
	try std.testing.expectEqual([2]u16{ 256, 72 }, gridFor(2560, 1440));
	try std.testing.expectEqual([2]u16{ fallback_cols, fallback_rows }, gridFor(0, 0));
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const raw = "[{\"width\":3840,\"height\":2160,\"scale\":1.5,\"transform\":0,\"focused\":false},{\"width\":1080,\"height\":1920,\"scale\":1.0,\"transform\":1,\"focused\":true}]";
	try std.testing.expectEqual([2]i64{ 1920, 1080 }, monitorLogical(arena.allocator(), raw));
}

fn testFrame(io: Io, terminal: *Terminal, want: []const u8) ![]u8 {
	var buffer: [64]u8 = undefined;
	var connection = try sock.Connection.connect(terminal.socket, &buffer);
	defer connection.close();
	const timeout: linux.timeval = .{ .sec = 5, .usec = 0 };
	_ = linux.setsockopt(connection.fd, linux.SOL.SOCKET, linux.SO.RCVTIMEO, std.mem.asBytes(&timeout), @sizeOf(linux.timeval));
	_ = io;

	var frames: u32 = 0;
	while (frames < 200) : (frames += 1) {
		const frame = try readFrame(std.testing.allocator, connection.fd);
		const text = try frameText(std.testing.allocator, frame);
		std.testing.allocator.free(frame);
		if (std.mem.indexOf(u8, text, want) != null) return text;
		std.testing.allocator.free(text);
	}
	return error.NeverDrawn;
}

/// Reads one frame from a grid socket; the caller owns it.
pub fn readFrame(allocator: Allocator, fd: i32) ![]u8 {
	var head: [header_len]u8 = undefined;
	try readExact(fd, &head);
	const header = decodeHeader(&head) orelse return error.BadFrame;
	const frame = try allocator.alloc(u8, frameLen(header));
	errdefer allocator.free(frame);
	@memcpy(frame[0..header_len], &head);
	try readExact(fd, frame[header_len..]);
	return frame;
}

fn readExact(fd: i32, out: []u8) !void {
	var got: usize = 0;
	while (got < out.len) {
		const n = linux.read(fd, out[got..].ptr, out.len - got);
		if (sock.failed(n)) return error.ReadFailed;
		if (n == 0) return error.Closed;
		got += n;
	}
}

var test_root: []const u8 = "";
var test_command: []const []const u8 = &.{ "sh", "run.sh" };

fn findTest(io: Io, arena: Allocator, id: []const u8) ?plugins.Wallpaper {
	_ = io;
	return .{
		.id = id,
		.dir = std.fmt.allocPrint(arena, "{s}/{s}", .{ test_root, id }) catch return null,
		.command = test_command,
		.atlas = "mono",
		.title = id,
		.ink = "",
		.preview = "",
	};
}

const Harness = struct {
	terminal: Terminal,
	stop: std.atomic.Value(bool),
	thread: std.Thread,

	fn begin(self: *Harness) !void {
		const allocator = std.testing.allocator;
		self.terminal = .{ .allocator = allocator, .io = std.testing.io, .plugin_arena = .init(allocator), .spawn_arena = .init(allocator), .find = findTest };
		self.terminal.wake_fd = @intCast(linux.eventfd(0, linux.EFD.CLOEXEC | linux.EFD.NONBLOCK));
		self.terminal.socket = try std.fmt.allocPrint(allocator, "{s}/grid.sock", .{test_root});
		self.terminal.server = try sock.Server.init(self.terminal.socket);
		self.stop = .init(false);
		self.thread = try std.Thread.spawn(.{}, run, .{self});
	}

	fn run(self: *Harness) void {
		const terminal = &self.terminal;
		var fds: [3 + max_clients]linux.pollfd = undefined;
		var scratch: [65536]u8 = undefined;
		while (!self.stop.load(.acquire)) {
			terminal.mutex.lockUncancelable(terminal.io);
			const timeout = terminal.prepare();
			const count = terminal.pollSet(&fds);
			terminal.mutex.unlock(terminal.io);
			_ = linux.poll(&fds, count, @min(if (timeout < 0) 50 else timeout, 50));
			terminal.mutex.lockUncancelable(terminal.io);
			terminal.handle(fds[0..count], &scratch);
			terminal.mutex.unlock(terminal.io);
		}
	}

	fn end(self: *Harness) void {
		const allocator = std.testing.allocator;
		self.stop.store(true, .release);
		self.thread.join();
		const terminal = &self.terminal;
		terminal.stopChild();
		if (terminal.server) |server| server.close();
		std.Io.Dir.cwd().deleteFile(terminal.io, terminal.socket) catch {};
		_ = linux.close(terminal.wake_fd);
		if (terminal.requested) |id| allocator.free(id);
		terminal.plugin_arena.deinit();
		terminal.spawn_arena.deinit();
		allocator.free(terminal.cells);
		allocator.free(terminal.frame);
		allocator.free(terminal.socket);
		allocator.free(terminal.clock_path);
		if (terminal.clock.page) |page| _ = linux.munmap(@ptrCast(page), 4096);
		for (terminal.clients.items) |client| {
			_ = linux.close(client.fd);
			allocator.free(client.buf);
		}
		terminal.clients.deinit(allocator);
	}
};

test "a program printing ANSI ends up as the grid a terminal shows" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	try tmp.dir.createDirPath(io, "scene");
	try tmp.dir.writeFile(io, .{ .sub_path = "scene/run.sh", .data = "printf '\\033[?1049h\\033[2J\\033[H\\033[38;2;255;0;0mhello\\033[0m\\033[1;10Hworld\\033[2;3H%sx%s|' \"$COLUMNS\" \"$LINES\"\nexec sleep 30\n" });

	var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	const len = try tmp.dir.realPath(io, &buffer);
	test_root = buffer[0..len];
	test_command = &.{ "sh", "run.sh" };

	var harness: Harness = undefined;
	try harness.begin();
	defer harness.end();
	const terminal = &harness.terminal;
	terminal.apply("scene");

	const text = try testFrame(io, terminal, "|");
	defer allocator.free(text);
	var lines = std.mem.splitScalar(u8, text, '\n');
	try std.testing.expectEqualStrings("hello    world", lines.next().?);
	const size = try std.fmt.allocPrint(allocator, "  {d}x{d}|", .{ terminal.cols, terminal.rows });
	defer allocator.free(size);
	try std.testing.expectEqualStrings(size, lines.next().?);

	const frame = terminal.latest(allocator).?;
	defer allocator.free(frame);
	try std.testing.expectEqual(@as(u8, 1), frame[13]);
	try std.testing.expectEqual(@as(u32, 'h'), std.mem.readInt(u32, frame[header_len..][0..4], .little));
	try std.testing.expectEqual(@as(u32, 0xff0000), std.mem.readInt(u32, frame[header_len + 4 ..][0..4], .little));
	try std.testing.expectEqual(default_bg, std.mem.readInt(u32, frame[header_len + 8 ..][0..4], .little));
	try std.testing.expectEqual(default_fg, std.mem.readInt(u32, frame[header_len + 9 * cell_len + 4 ..][0..4], .little));

	terminal.mutex.lockUncancelable(io);
	const running = terminal.pid != 0 and !terminal.stopped;
	terminal.mutex.unlock(io);
	try std.testing.expect(running);
}

test "reverse video, wide characters and graphemes land in the right cells" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	try tmp.dir.createDirPath(io, "scene");
	try tmp.dir.writeFile(io, .{ .sub_path = "scene/run.sh", .data = "printf '\\033[2J\\033[H\\033[7mR\\033[0m\\347\\225\\214x\\360\\237\\221\\215\\360\\237\\217\\275y|'\nexec sleep 30\n" });
	var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	test_root = buffer[0..try tmp.dir.realPath(io, &buffer)];
	test_command = &.{ "sh", "run.sh" };

	var harness: Harness = undefined;
	try harness.begin();
	defer harness.end();
	const terminal = &harness.terminal;
	terminal.apply("scene");

	const text = try testFrame(io, terminal, "|");
	defer allocator.free(text);
	const frame = terminal.latest(allocator).?;
	defer allocator.free(frame);
	const cell = struct {
		fn word(bytes: []const u8, at: usize, field: usize) u32 {
			return std.mem.readInt(u32, bytes[header_len + at * cell_len + field * 4 ..][0..4], .little);
		}
	};
	try std.testing.expectEqual(@as(u32, 'R'), cell.word(frame, 0, 0));
	try std.testing.expectEqual(default_back, cell.word(frame, 0, 1));
	try std.testing.expectEqual(default_fg, cell.word(frame, 0, 2));
	try std.testing.expectEqual(@as(u32, 0x754c), cell.word(frame, 1, 0));
	try std.testing.expectEqual(@as(u32, 0), cell.word(frame, 2, 0));
	try std.testing.expectEqual(@as(u32, 'x'), cell.word(frame, 3, 0));
	try std.testing.expectEqual(@as(u32, 0x1f44d), cell.word(frame, 4, 0));
	try std.testing.expectEqual(@as(u32, 0), cell.word(frame, 5, 0));
	try std.testing.expectEqual(@as(u32, 'y'), cell.word(frame, 6, 0));
}

test "the torus example draws the same grid its own text mode prints" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const plugins_dir = try std.fmt.allocPrint(a, "{s}/plugins", .{proc.repo(io, a)});
	const scene = try std.fmt.allocPrint(a, "{s}/ascii-torus/scene.lua", .{plugins_dir});
	if (!proc.exists(io, scene)) return error.SkipZigTest;
	test_root = plugins_dir;
	test_command = &.{ "env", "SCENE_T=1.2", "luajit", "scene.lua" };

	var harness: Harness = undefined;
	try harness.begin();
	defer harness.end();
	const terminal = &harness.terminal;
	terminal.apply("ascii-torus");

	const drawn = try testFrame(io, terminal, "@");
	defer allocator.free(drawn);

	const exec = @import("primitives/exec.zig");
	var map = std.process.Environ.Map.init(allocator);
	defer map.deinit();
	try map.put("COLUMNS", try std.fmt.allocPrint(a, "{d}", .{terminal.cols}));
	try map.put("LINES", try std.fmt.allocPrint(a, "{d}", .{terminal.rows}));
	try map.put("SCENE_T", "1.2");
	try map.put("PATH", "/usr/local/bin:/usr/bin:/bin");
	const result = exec.runWith(io, allocator, &.{ "luajit", "scene.lua", "--text" }, .{ .cwd = try std.fmt.allocPrint(a, "{s}/ascii-torus", .{plugins_dir}), .env = &map }) catch return error.SkipZigTest;
	defer result.deinit(allocator);
	try std.testing.expectEqual(@as(u8, 0), result.code);
	try std.testing.expectEqualStrings(result.out, drawn);
}

test "a settled scene eases to a stop and the lock resumes it from the same moment" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;
	var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	const shim_len = std.Io.Dir.cwd().realPathFile(io, "lib/yudae/yudae-clock.so", &buffer) catch return error.SkipZigTest;
	const shim = try allocator.dupe(u8, buffer[0..shim_len]);
	defer allocator.free(shim);

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	try tmp.dir.createDirPath(io, "scene");
	try tmp.dir.writeFile(io, .{ .sub_path = "scene/run.lua", .data = "local ffi = require('ffi')\nffi.cdef('typedef struct { long s, n; } ts; int clock_gettime(int, ts *); int usleep(unsigned);')\nlocal t = ffi.new('ts')\nwhile true do\n\tffi.C.clock_gettime(1, t)\n\tio.write(string.format('\\27[H%.3f|', tonumber(t.s) + tonumber(t.n) * 1e-9))\n\tio.flush()\n\tffi.C.usleep(20000)\nend\n" });
	var root: [std.Io.Dir.max_path_bytes]u8 = undefined;
	test_root = root[0..try tmp.dir.realPath(io, &root)];
	test_command = &.{ "luajit", "run.lua" };

	var harness: Harness = undefined;
	try harness.begin();
	defer harness.end();
	const terminal = &harness.terminal;
	terminal.mutex.lockUncancelable(io);
	terminal.shim = shim;
	try terminal.openClock(test_root);
	terminal.mutex.unlock(io);
	terminal.apply("scene");

	var connection_buffer: [16]u8 = undefined;
	var connection = try sock.Connection.connect(terminal.socket, &connection_buffer);
	defer connection.close();
	const timeout: linux.timeval = .{ .sec = 5, .usec = 0 };
	_ = linux.setsockopt(connection.fd, linux.SOL.SOCKET, linux.SO.RCVTIMEO, std.mem.asBytes(&timeout), @sizeOf(linux.timeval));

	allocator.free(try readFrame(allocator, connection.fd));
	terminal.mutex.lockUncancelable(io);
	terminal.ease_ms = 300;
	const base = terminal.clock.base;
	terminal.mutex.unlock(io);
	const first = try sceneValue(connection.fd, base, 0);
	_ = try sceneValue(connection.fd, base, first + 0.2);
	terminal.settle();
	sleep.ms(700);
	terminal.mutex.lockUncancelable(io);
	const stopped = terminal.stopped and !terminal.playing;
	const held = terminal.clock.time(nowSec());
	terminal.mutex.unlock(io);
	try std.testing.expect(stopped);

	sleep.ms(600);
	terminal.lock(true);
	const resumed = try sceneValue(connection.fd, base, held + 0.001);
	try std.testing.expect(resumed - held < 0.25);
}

/// Reads frames until the program's printed monotonic time, minus the clock base, passes `after`.
fn sceneValue(fd: i32, base: f64, after: f64) !f64 {
	var tries: u32 = 0;
	while (tries < 400) : (tries += 1) {
		const frame = try readFrame(std.testing.allocator, fd);
		defer std.testing.allocator.free(frame);
		const text = try frameText(std.testing.allocator, frame);
		defer std.testing.allocator.free(text);
		const bar = std.mem.indexOfScalar(u8, text, '|') orelse continue;
		const value = std.fmt.parseFloat(f64, std.mem.trim(u8, text[0..bar], " \n")) catch continue;
		if (value - base >= after) return value - base;
	}
	return error.NeverReached;
}
