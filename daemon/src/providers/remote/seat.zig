//! `dome-seat`, the small root helper. While the screen is hidden it holds this computer's own
//! keyboards and mice. The kernel gives them back when it ends, however it ends. When nobody is
//! logged in it shows the login screen to `dome-remote`.
const std = @import("std");
const linux = std.os.linux;
const sock = @import("../../lib/sys/sock.zig");
const watch = @import("../../lib/sys/watch.zig");
const json = @import("../../lib/text/json.zig");
const fmt = @import("../../lib/text/fmt.zig");
const greeter = @import("greeter.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const default_socket = "/run/dome/seat.sock";

const key_event = 1;
const escape = 1;
const escape_ms = 3_000;
const silent_ms = 1_500;
const answer_ms = 1_000;
const back_ms = 10_000;
const rest_ms = 60_000;
const idle_ms = 60_000;
const most_lines = 32;
const peer_pidfd = 77;
const calm_ms = 1_000;
const most_devices = 64;
const seen_keys = [_]u16{ 1, 30, 0x110, 0x14a };

const key_bytes = 96;
const grab: u32 = linux.IOCTL.IOW('E', 0x90, c_int);
const keys_known: u32 = linux.IOCTL.IOR('E', 0x20 + key_event, [key_bytes]u8);
const keys_down: u32 = linux.IOCTL.IOR('E', 0x18, [key_bytes]u8);

const Event = extern struct { sec: isize, usec: isize, type: u16, code: u16, value: i32 };

pub fn socketPath() []const u8 {
	return if (std.c.getenv("DOME_SEAT_SOCKET")) |path| std.mem.span(path) else default_socket;
}

/// Esc, and nothing else, is read from the keyboards.
const Escape = struct {
	since: ?i64 = null,

	fn hear(self: *Escape, event: Event, now: i64) void {
		if (event.type != key_event or event.code != escape or event.value == 2) return;
		self.since = if (event.value == 1) now else null;
	}

	fn held(self: Escape, now: i64) bool {
		return if (self.since) |since| now - since >= escape_ms else false;
	}
};

fn has(bits: []const u8, code: u16) bool {
	return bits[code / 8] & @as(u8, 1) << @intCast(code % 8) != 0;
}

const Devices = struct {
	io: Io,
	dir: []const u8,
	fds: [most_devices]i32 = undefined,
	names: [most_devices][32]u8 = undefined,
	len: usize = 0,

	fn look(self: *Devices) void {
		var dir = Io.Dir.openDirAbsolute(self.io, self.dir, .{ .iterate = true }) catch return;
		defer dir.close(self.io);
		var all = dir.iterate();
		while (all.next(self.io) catch null) |entry| if (std.mem.startsWith(u8, entry.name, "event")) self.take(entry.name);
	}

	fn take(self: *Devices, name: []const u8) void {
		if (self.len == most_devices or name.len >= 32) return;
		for (self.names[0..self.len]) |*known| if (std.mem.eql(u8, std.mem.sliceTo(known, 0), name)) return;
		var path: [256]u8 = undefined;
		const full = std.fmt.bufPrintSentinel(&path, "{s}/{s}", .{ self.dir, name }, 0) catch return;
		const opened = linux.open(full, .{ .ACCMODE = .RDONLY, .NONBLOCK = true, .CLOEXEC = true }, 0);
		if (sock.failed(opened)) return;
		const fd: i32 = @intCast(opened);
		if (!hold(self.io, fd)) {
			_ = linux.close(fd);
			return;
		}
		self.names[self.len] = @splat(0);
		@memcpy(self.names[self.len][0..name.len], name);
		self.fds[self.len] = fd;
		self.len += 1;
	}

	fn drop(self: *Devices, i: usize) void {
		_ = linux.close(self.fds[i]);
		self.len -= 1;
		self.fds[i] = self.fds[self.len];
		self.names[i] = self.names[self.len];
	}

	fn free(self: *Devices) void {
		while (self.len > 0) self.drop(self.len - 1);
	}
};

/// Waits for held keys to come up first: a key let go after the grab would stay down for the desktop.
fn hold(io: Io, fd: i32) bool {
	var bits: [key_bytes]u8 = @splat(0);
	if (sock.failed(linux.ioctl(fd, keys_known, @intFromPtr(&bits)))) return false;
	for (seen_keys) |code| {
		if (has(&bits, code)) break;
	} else return false;
	const until = fmt.nowMs(io) + calm_ms;
	while (fmt.nowMs(io) < until) {
		if (sock.failed(linux.ioctl(fd, keys_down, @intFromPtr(&bits)))) return false;
		if (std.mem.allEqual(u8, &bits, 0)) break;
		io.sleep(.fromMilliseconds(10), .awake) catch return false;
	}
	return !sock.failed(linux.ioctl(fd, grab, 1));
}

const End = enum { done, silent, gone, escaped };

/// Runs until the holder says it is done, falls silent or is gone.
fn keep(io: Io, line: *sock.Connection, devices: *Devices) End {
	var plugged: ?watch.Watcher = watch.Watcher.init() catch null;
	defer if (plugged) |*w| w.close();
	var path: [256]u8 = undefined;
	if (plugged) |*w| if (std.fmt.bufPrintSentinel(&path, "{s}", .{devices.dir}, 0)) |dir| w.add(dir) catch {} else |_| {};
	devices.look();

	var said: [32]u8 = undefined;
	line.writeLine(std.fmt.bufPrint(&said, "{{\"held\":{d}}}", .{devices.len}) catch return .gone) catch return .gone;
	var esc: Escape = .{};
	var last = fmt.nowMs(io);
	var told: ?i64 = null;
	while (true) {
		var fds: [most_devices + 2]linux.pollfd = undefined;
		fds[0] = .{ .fd = line.fd, .events = linux.POLL.IN, .revents = 0 };
		fds[1] = .{ .fd = if (plugged) |w| w.fd else -1, .events = linux.POLL.IN, .revents = 0 };
		const count = devices.len;
		for (devices.fds[0..count], fds[2..][0..count]) |fd, *slot| slot.* = .{ .fd = fd, .events = linux.POLL.IN, .revents = 0 };
		_ = linux.poll(&fds, @intCast(count + 2), 50);
		const now = fmt.nowMs(io);

		if (fds[0].revents != 0) while (true) {
			const heard = (line.readLine() catch return .gone) orelse return .gone;
			if (std.mem.eql(u8, heard, "{\"done\":true}")) return if (told == null) .done else .escaped;
			last = now;
			if (!line.waiting()) break;
		};
		var i = count;
		while (i > 0) {
			i -= 1;
			if (fds[i + 2].revents != 0 and !read(devices.fds[i], &esc, now)) devices.drop(i);
		}
		if (fds[1].revents != 0) {
			plugged.?.drain();
			devices.look();
		}
		if (told == null and esc.held(now)) {
			line.writeLine("{\"escape\":true}") catch return .gone;
			told = now;
		}
		if (now - last > silent_ms) return .silent;
		if (told) |at| if (now - at > answer_ms) return .silent;
	}
}

fn read(fd: i32, esc: *Escape, now: i64) bool {
	var events: [32]Event = undefined;
	while (true) {
		const n = linux.read(fd, @ptrCast(&events), @sizeOf(@TypeOf(events)));
		switch (linux.errno(n)) {
			.SUCCESS => if (n == 0) return false,
			.AGAIN => return true,
			else => return false,
		}
		for (events[0 .. n / @sizeOf(Event)]) |event| esc.hear(event, now);
	}
}

/// One holder at a time. After a crash the daemon comes back locked and says so here.
const Seat = struct {
	io: Io,
	dir: []const u8 = "/dev/input",
	/// Where logind says who sits at this computer; null in tests.
	place: ?[]const u8 = null,
	back_ms: i64 = back_ms,
	rest_until: std.atomic.Value(i64) = .init(0),
	lines: std.atomic.Value(u32) = .init(0),
	used: std.atomic.Value(i64) = .init(0),
	busy: std.atomic.Value(bool) = .init(false),
	locked: std.atomic.Value(bool) = .init(false),
	watched: greeter.Watched,

	fn greet(self: *Seat, line: *sock.Connection, first: []const u8) void {
		var room: [16 << 10]u8 = undefined;
		var fixed: std.heap.FixedBufferAllocator = .init(&room);
		const asked = json.parse(fixed.allocator(), first) catch return;
		const ask = greeter.Ask.read(asked.value) orelse return;
		self.showTo(ask, line) catch |err| {
			var said: [64]u8 = undefined;
			line.writeLine(std.fmt.bufPrint(&said, "{{\"trouble\":\"{s}\"}}", .{@errorName(err)}) catch return) catch {};
		};
	}

	/// The login screen has to be the one that this user set up, and to be on the monitor now.
	fn showTo(self: *Seat, ask: greeter.Ask, line: *sock.Connection) !void {
		const peer = peerOf(line.fd) orelse return error.NoGreeter;
		const known = std.c.getpwuid(peer.uid) orelse return error.NoGreeter;
		if (!greeter.setUpBy(self.io, std.mem.span(known.name orelse return error.NoGreeter))) return error.NotYourGreeter;
		if (!self.sits(greeter.uid() orelse return error.NoGreeter)) return error.NoGreeter;
		return greeter.show(self.io, &self.watched, ask, line.fd);
	}

	fn sits(self: *Seat, uid: u32) bool {
		var body: [4096]u8 = undefined;
		const text = Io.Dir.cwd().readFile(self.io, self.place orelse return true, &body) catch return false;
		return activeUid(text) == uid;
	}

	/// Nobody is served, and nothing that it has to remember is left.
	fn idle(self: *Seat, now: i64) bool {
		return self.lines.load(.acquire) == 0 and now >= self.rest_until.load(.acquire) and now - self.used.load(.acquire) >= idle_ms;
	}

	fn serve(self: *Seat, fd: i32) void {
		defer _ = linux.close(fd);
		defer {
			self.used.store(fmt.nowMs(self.io), .release);
			_ = self.lines.fetchSub(1, .acq_rel);
		}
		const holder = holderOf(fd);
		defer if (holder) |pidfd| {
			_ = linux.close(pidfd);
		};
		var buffer: [4096]u8 = undefined;
		var line: sock.Connection = .{ .fd = fd, .buffer = &buffer };
		const first = (line.readLine() catch return) orelse return;
		if (std.mem.eql(u8, first, "{\"locked\":true}")) return self.locked.store(true, .release);
		if (!std.mem.eql(u8, first, "{\"hold\":true}")) return self.greet(&line, first);
		const peer = peerOf(fd) orelse return;
		if (!self.sits(peer.uid) or fmt.nowMs(self.io) < self.rest_until.load(.acquire)) return line.writeLine("{\"trouble\":\"NotNow\"}") catch {};
		if (self.busy.swap(true, .acquire)) return line.writeLine("{\"trouble\":\"SeatIsBusy\"}") catch {};
		defer self.busy.store(false, .release);
		self.locked.store(false, .release);

		var devices: Devices = .{ .io = self.io, .dir = self.dir };
		defer devices.free();
		const end = keep(self.io, &line, &devices);
		if (end == .done) return;
		if (end == .escaped) return self.rest_until.store(fmt.nowMs(self.io) + rest_ms, .release);
		if (end == .silent) if (holder) |pidfd| {
			_ = linux.pidfd_send_signal(pidfd, .KILL, null, 0);
		};
		const until = fmt.nowMs(self.io) + self.back_ms;
		while (!self.locked.load(.acquire) and fmt.nowMs(self.io) < until) self.io.sleep(.fromMilliseconds(20), .awake) catch return;
	}
};

const Peer = extern struct { pid: i32, uid: u32, gid: u32 };

fn peerOf(fd: i32) ?Peer {
	var peer: Peer = undefined;
	var len: linux.socklen_t = @sizeOf(Peer);
	return if (sock.failed(linux.getsockopt(fd, linux.SOL.SOCKET, linux.SO.PEERCRED, @ptrCast(&peer), &len))) null else peer;
}

/// The process that connected, and never another one that got its number later.
fn holderOf(fd: i32) ?i32 {
	var pidfd: i32 = -1;
	var len: linux.socklen_t = @sizeOf(i32);
	return if (sock.failed(linux.getsockopt(fd, linux.SOL.SOCKET, peer_pidfd, @ptrCast(&pidfd), &len))) null else pidfd;
}

fn activeUid(text: []const u8) ?u32 {
	var lines = std.mem.tokenizeScalar(u8, text, '\n');
	while (lines.next()) |line| if (std.mem.startsWith(u8, line, "ACTIVE_UID=")) return std.fmt.parseInt(u32, line["ACTIVE_UID=".len..], 10) catch null;
	return null;
}

/// systemd owns the socket, and only this computer's user may open it. It starts this again for the next
/// line, so a seat without work ends.
pub fn run(io: Io) !void {
	if (linux.geteuid() != 0) return error.RootRequired;
	if (std.c.getenv("LISTEN_FDS") == null) return error.NoSocket;
	const server: sock.Server = .{ .fd = 3, .path = default_socket };
	_ = linux.fcntl(server.fd, linux.F.SETFD, linux.FD_CLOEXEC);
	var seat: Seat = .{ .io = io, .place = "/run/systemd/seats/seat0", .watched = .{ .io = io } };
	seat.used.store(fmt.nowMs(io), .release);
	const greets = try std.Thread.spawn(.{}, greeter.Watched.listen, .{&seat.watched});
	greets.detach();
	while (true) {
		var fds = [_]linux.pollfd{.{ .fd = server.fd, .events = linux.POLL.IN, .revents = 0 }};
		_ = linux.poll(&fds, 1, idle_ms / 4);
		if (fds[0].revents == 0) if (seat.idle(fmt.nowMs(io))) return else continue;
		const fd = server.accept() catch {
			io.sleep(.fromMilliseconds(100), .awake) catch {};
			continue;
		};
		if (seat.lines.fetchAdd(1, .acq_rel) >= most_lines) {
			_ = seat.lines.fetchSub(1, .acq_rel);
			_ = linux.close(fd);
			continue;
		}
		const thread = std.Thread.spawn(.{}, Seat.serve, .{ &seat, fd }) catch {
			_ = seat.lines.fetchSub(1, .acq_rel);
			_ = linux.close(fd);
			continue;
		};
		thread.detach();
	}
}

fn tap(code: u16, value: i32) Event {
	return .{ .sec = 0, .usec = 0, .type = key_event, .code = code, .value = value };
}

test "only Esc held for three seconds counts" {
	var esc: Escape = .{};
	esc.hear(tap(30, 1), 0);
	try std.testing.expect(!esc.held(9_000));
	esc.hear(tap(escape, 1), 10_000);
	esc.hear(tap(escape, 2), 12_000);
	try std.testing.expect(!esc.held(12_999));
	try std.testing.expect(esc.held(13_000));
	esc.hear(tap(escape, 0), 13_100);
	try std.testing.expect(!esc.held(20_000));
}

const Pair = struct {
	seat: Seat,
	line: sock.Connection,
	thread: std.Thread,

	fn open(self: *Pair, buffer: []u8, dir: []const u8) !void {
		var fds: [2]i32 = undefined;
		if (sock.failed(linux.socketpair(linux.AF.UNIX, linux.SOCK.STREAM | linux.SOCK.CLOEXEC, 0, &fds))) return error.SocketFailed;
		self.seat = .{ .io = std.testing.io, .dir = dir, .back_ms = 1_400, .lines = .init(1), .watched = .{ .io = std.testing.io, .dir = dir } };
		self.line = .{ .fd = fds[0], .buffer = buffer };
		self.thread = try std.Thread.spawn(.{}, Seat.serve, .{ &self.seat, fds[1] });
		try self.line.writeLine("{\"hold\":true}");
		try std.testing.expectEqualStrings("{\"held\":0}", (try self.line.readLine()).?);
	}

	fn took(self: *Pair, began: i64) i64 {
		self.thread.join();
		return fmt.nowMs(std.testing.io) - began;
	}
};

test "a seat ends after a quiet minute, and not while it serves or rests" {
	var seat: Seat = .{ .io = std.testing.io, .watched = .{ .io = std.testing.io } };
	seat.used.store(1_000, .release);
	try std.testing.expect(!seat.idle(60_999));
	try std.testing.expect(seat.idle(61_000));
	seat.lines.store(1, .release);
	try std.testing.expect(!seat.idle(90_000));
	seat.lines.store(0, .release);
	seat.rest_until.store(95_000, .release);
	try std.testing.expect(!seat.idle(90_000));
	try std.testing.expect(seat.idle(95_000));
}

test "only whoever sits here may hold, and logind says who that is" {
	try std.testing.expectEqual(1000, activeUid("IS_VTCONSOLE=1\nACTIVE=3\nACTIVE_UID=1000\nSESSIONS=3 5\n"));
	try std.testing.expectEqual(null, activeUid("ACTIVE=3\nSESSIONS=3\n"));
}

test "the seat lets go at once when told, and within three seconds when the holder is gone" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const dir = try tmp.dir.realPathFileAlloc(std.testing.io, ".", std.testing.allocator);
	defer std.testing.allocator.free(dir);
	var buffer: [256]u8 = undefined;

	var told: Pair = undefined;
	try told.open(&buffer, dir);
	const now = fmt.nowMs(std.testing.io);
	try told.line.writeLine("{\"done\":true}");
	try std.testing.expect(told.took(now) < 500);
	told.line.close();

	var gone: Pair = undefined;
	try gone.open(&buffer, dir);
	const then = fmt.nowMs(std.testing.io);
	gone.line.close();
	const took = gone.took(then);
	try std.testing.expect(took >= 1_400 and took < 3_000);

	var back: Pair = undefined;
	try back.open(&buffer, dir);
	const again = fmt.nowMs(std.testing.io);
	back.line.close();
	try std.testing.io.sleep(.fromMilliseconds(100), .awake);
	back.seat.locked.store(true, .release);
	try std.testing.expect(back.took(again) < 600);
}
