const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const proc = @import("../../lib/sys/proc.zig");
const fmt = @import("../../lib/text/fmt.zig");
const exec = @import("../../lib/sys/exec.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;

const Out = struct {
	pid: i32,
	bootMs: i64,
	listenMs: i64,
	threads: i64,
	spawns: u64,
};

/// The thread count only moves while the providers are still coming up, so it
/// is read on a slow cadence instead of on every render. A snapshot goes out
/// on every provider tick, and re-reading /proc there made the daemon's own
/// entry differ every time.
const sample_gap_ms: i64 = 2000;

pub const Daemon = struct {
	allocator: Allocator,
	io: Io,
	hub: *hubmod.Hub,
	mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	started: i64,
	listening: i64 = 0,
	last_threads: i64 = 0,
	sampled_ms: i64 = 0,

	pub fn create(allocator: Allocator, io: Io, hub: *hubmod.Hub) !*Daemon {
		const self = try allocator.create(Daemon);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.scratch = std.heap.ArenaAllocator.init(allocator),
			.started = fmt.nowMs(io),
		};

		return self;
	}

	pub const calls = [_]catalog.Call(Daemon){
		.{ .spec = .{ .name = "commands", .summary = "List every provider command with args and safety", .args = &.{}, .safety = .safe, .reads = true }, .run = callCommands },
	};

	pub fn provider(self: *Daemon) hubmod.Provider {
		return hubmod.Provider.of(Daemon, "daemon", self);
	}

	fn callCommands(self: *Daemon, _: json.Value, allocator: Allocator) anyerror![]u8 {
		return self.hub.commands(allocator);
	}

	pub fn call(self: *Daemon, method: []const u8, args: json.Value, allocator: Allocator) ![]u8 {
		return catalog.dispatchCall(Daemon, self, Daemon.calls, method, args, allocator);
	}


	pub fn markListening(self: *Daemon) void {
		self.listening = fmt.nowMs(self.io);
		self.sample();
	}

	fn sample(self: *Daemon) void {
		const pid: i32 = @intCast(std.os.linux.getpid());
		const now = fmt.nowMs(self.io);
		const threads = readThreads(self.io, self.allocator, pid);

		self.mutex.lockUncancelable(self.io);
		self.last_threads = threads;
		self.sampled_ms = now;
		self.mutex.unlock(self.io);
	}

	pub fn render(self: *Daemon, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		const due = fmt.nowMs(self.io) - self.sampled_ms >= sample_gap_ms;
		self.mutex.unlock(self.io);

		if (due) self.sample();

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);

		const out = Out{
			.pid = @intCast(std.os.linux.getpid()),
			.bootMs = self.started,
			.listenMs = self.listening - self.started,
			.threads = self.last_threads,
			.spawns = exec.spawned.load(.monotonic),
		};

		try writer.print("{f}", .{std.json.fmt(out, .{})});
	}
};

fn readThreads(io: Io, allocator: Allocator, pid: i32) i64 {
	const path = std.fmt.allocPrint(allocator, "/proc/{d}/status", .{pid}) catch return 0;
	defer allocator.free(path);

	const body = proc.readFile(io, allocator, path) catch return 0;
	defer allocator.free(body);

	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |line| {
		if (!std.mem.startsWith(u8, line, "Threads:")) continue;
		const value = std.mem.trim(u8, line["Threads:".len..], " \t");
		return std.fmt.parseInt(i64, value, 10) catch 0;
	}

	return 0;
}
