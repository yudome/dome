const std = @import("std");
const audio = @import("audio.zig");
const cgroup = @import("cgroup.zig");
const qmp = @import("qmp.zig");
const proc = @import("../../lib/sys/proc.zig");
const exec = @import("../../lib/sys/exec.zig");
const fmt = @import("../../lib/text/fmt.zig");
const sleep = @import("../../lib/sys/sleep.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub fn audioMode(comptime Mode: type, io: Io, allocator: Allocator, binary: []const u8) Mode {
	if (audio.alsaAvailable(io, allocator) and audio.qemuHas(io, allocator, binary, "alsa") and audio.ensureSink(io, allocator)) return .alsa;
	if (audio.qemuHas(io, allocator, binary, "pa") and audio.ensureSink(io, allocator)) return .pa;
	return .none;
}

pub fn audioFallback(comptime Mode: type, io: Io, allocator: Allocator, binary: []const u8) Mode {
	return if (audio.qemuHas(io, allocator, binary, "pa")) .pa else .none;
}

pub const Env = struct { pulse_sink: bool = false, alsa_config: []const u8 = "", virgl: []const u8 = "" };

pub fn qemuEnv(allocator: Allocator, argv: []const []const u8, env: Env) ![]const []const u8 {
	if (!env.pulse_sink and env.alsa_config.len == 0 and env.virgl.len == 0) return argv;
	const out = try allocator.alloc([]const u8, argv.len + 4);
	var at: usize = 0;
	out[at] = "env";
	at += 1;
	if (env.pulse_sink) {
		out[at] = "PULSE_SINK=yudae-vm";
		at += 1;
	}
	if (env.virgl.len > 0) {
		out[at] = try std.fmt.allocPrint(allocator, "RENDER_SERVER_EXEC_PATH={s}", .{env.virgl});
		at += 1;
	}
	if (env.alsa_config.len > 0) {
		out[at] = try std.fmt.allocPrint(allocator, "ALSA_CONFIG_PATH={s}", .{env.alsa_config});
		at += 1;
	}
	@memcpy(out[at .. at + argv.len], argv);
	return out[0 .. at + argv.len];
}

pub const Sidecar = struct {
	pid: i32 = 0,
	child: ?std.process.Child = null,
	group: bool = false,

	pub fn adopt(self: *Sidecar, child: std.process.Child) void {
		self.pid = child.id orelse 0;
		self.child = child;
	}

	pub fn stop(self: *Sidecar, io: Io) void {
		if (self.pid > 0) if (self.group) killGroup(self.pid) else kill(self.pid);
		if (self.child) |*child| _ = child.wait(io) catch {};
		self.child = null;
		self.pid = 0;
	}
};

pub fn kill(pid: i32) void {
	std.posix.kill(pid, std.posix.SIG.TERM) catch return;
}

pub fn killGroup(pid: i32) void {
	std.posix.kill(-pid, std.posix.SIG.KILL) catch {
		std.posix.kill(pid, std.posix.SIG.KILL) catch {};
	};
}

pub fn waitFile(io: Io, path: []const u8, timeout_ms: i64) !bool {
	const start = fmt.nowMs(io);

	while (fmt.nowMs(io) - start < timeout_ms) {
		if (proc.exists(io, path)) return true;
		sleep.ms(2);
	}

	return false;
}

pub const Launch = struct {
	argv: []const []const u8,
	socket: []const u8,
	timeout_ms: i64,
	spawn_error: anyerror,
	socket_error: anyerror,
};

pub fn launch(io: Io, slot: *Sidecar, options: Launch) anyerror!void {
	const child = exec.spawn(io, .{ .argv = options.argv, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch return options.spawn_error;
	slot.adopt(child);
	errdefer slot.stop(io);
	if (!try waitFile(io, options.socket, options.timeout_ms)) return options.socket_error;
}

const host_overhead_mb = 512;

pub const Qemu = struct {
	argv: []const []const u8,
	dir: []const u8,
	name: []const u8,
	mem_mb: u32,
	cores: u32,
	attach: []const i32,
	timeout_ms: i64 = 10000,
	group: bool = true,
};

pub const Running = struct {
	pid: i32,
	child: std.process.Child,
	group: ?cgroup.Cgroup,
	qmp: *qmp.Qmp,
};

pub fn runQemu(io: Io, allocator: Allocator, spec: Qemu) !Running {
	const socket = try std.fs.path.join(allocator, &.{ spec.dir, "qmp.sock" });
	Io.Dir.cwd().deleteFile(io, socket) catch {};

	var child = exec.spawn(io, .{ .argv = spec.argv, .stdin = .ignore, .stdout = .ignore, .stderr = .inherit }) catch return error.QemuSpawnFailed;
	const pid: i32 = child.id orelse 0;
	errdefer {
		if (pid > 0) kill(pid);
		_ = child.wait(io) catch {};
	}

	const group: ?cgroup.Cgroup = if (spec.group) cgroup.Cgroup.create(io, allocator, spec.name, spec.mem_mb + host_overhead_mb, spec.cores) catch |err| blk: {
		std.debug.print("cgroup {s}: {s}\n", .{ spec.name, @errorName(err) });
		break :blk null;
	} else null;
	errdefer if (group) |value| value.destroy(io);

	if (group) |value| {
		value.attach(io, pid);
		for (spec.attach) |other| value.attach(io, other);
	}

	const pidfile = try std.fs.path.join(allocator, &.{ spec.dir, "qemu.pid" });
	const pid_text = try std.fmt.allocPrint(allocator, "{d}\n", .{pid});
	proc.writeFile(io, pidfile, pid_text) catch {};

	if (!try waitFile(io, socket, spec.timeout_ms)) return error.QmpSocket;

	const client = try allocator.create(qmp.Qmp);
	errdefer allocator.destroy(client);
	try client.init(io, socket);

	return .{ .pid = pid, .child = child, .group = group, .qmp = client };
}

test "qemu runs bare without audio and behind env with a sink, alsa config or render server" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const argv: []const []const u8 = &.{ "qemu", "-m", "1G" };

	try std.testing.expectEqual(argv.ptr, (try qemuEnv(a, argv, .{})).ptr);

	const pulse = try qemuEnv(a, argv, .{ .pulse_sink = true });
	try std.testing.expectEqual(@as(usize, 5), pulse.len);
	try std.testing.expectEqualStrings("env", pulse[0]);
	try std.testing.expectEqualStrings("PULSE_SINK=yudae-vm", pulse[1]);
	try std.testing.expectEqualStrings("qemu", pulse[2]);

	const alsa = try qemuEnv(a, argv, .{ .alsa_config = "/r/vm/asound.conf" });
	try std.testing.expectEqual(@as(usize, 5), alsa.len);
	try std.testing.expectEqualStrings("ALSA_CONFIG_PATH=/r/vm/asound.conf", alsa[1]);
	try std.testing.expectEqualStrings("1G", alsa[4]);

	const virgl = try qemuEnv(a, argv, .{ .virgl = "/v/virgl_render_server" });
	try std.testing.expectEqualStrings("RENDER_SERVER_EXEC_PATH=/v/virgl_render_server", virgl[1]);
	try std.testing.expectEqualStrings("qemu", virgl[2]);
}

test "a launch that never makes its socket leaves no child behind" {
	const io = std.testing.io;
	var slot: Sidecar = .{};
	try std.testing.expectError(error.SocketTimeout, launch(io, &slot, .{
		.argv = &.{ "sleep", "30" },
		.socket = "/tmp/yudae-boot-test-missing.sock",
		.timeout_ms = 60,
		.spawn_error = error.SpawnFailed,
		.socket_error = error.SocketTimeout,
	}));
	try std.testing.expectEqual(@as(i32, 0), slot.pid);
	try std.testing.expect(slot.child == null);
}

test "a launch whose binary is missing reports the spawn error and keeps no pid" {
	const io = std.testing.io;
	var slot: Sidecar = .{};
	try std.testing.expectError(error.SpawnFailed, launch(io, &slot, .{
		.argv = &.{"/nonexistent/yudae-binary"},
		.socket = "/tmp/yudae-boot-test-none.sock",
		.timeout_ms = 10,
		.spawn_error = error.SpawnFailed,
		.socket_error = error.SocketTimeout,
	}));
	try std.testing.expectEqual(@as(i32, 0), slot.pid);
}

test "a launch that makes its socket stays adopted until stopped" {
	const io = std.testing.io;
	const path = "/tmp/yudae-boot-test-ready.sock";
	std.Io.Dir.cwd().deleteFile(io, path) catch {};
	defer std.Io.Dir.cwd().deleteFile(io, path) catch {};
	var slot: Sidecar = .{};
	try launch(io, &slot, .{
		.argv = &.{ "sh", "-c", "touch " ++ path ++ "; exec sleep 30" },
		.socket = path,
		.timeout_ms = 3000,
		.spawn_error = error.SpawnFailed,
		.socket_error = error.SocketTimeout,
	});
	const pid = slot.pid;
	try std.testing.expect(pid > 0);
	slot.stop(io);
	try std.testing.expectEqual(@as(i32, 0), slot.pid);
	try std.testing.expectError(error.ProcessNotFound, std.posix.kill(pid, @enumFromInt(0)));
}

test "a qemu that never opens its qmp socket is killed and reaped" {
	const io = std.testing.io;
	const dir = "/tmp/yudae-boot-test-qemu";
	try Io.Dir.cwd().createDirPath(io, dir);
	defer Io.Dir.cwd().deleteTree(io, dir) catch {};

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const argv: []const []const u8 = &.{ "sleep", "30" };
	try std.testing.expectError(error.QmpSocket, runQemu(io, arena.allocator(), .{
		.argv = argv,
		.dir = dir,
		.name = "boot-test",
		.mem_mb = 64,
		.cores = 1,
		.attach = &.{},
		.timeout_ms = 200,
		.group = false,
	}));

	const body = try proc.readFile(io, arena.allocator(), dir ++ "/qemu.pid");
	const pid = try std.fmt.parseInt(i32, std.mem.trim(u8, body, " \n"), 10);
	try std.testing.expectError(error.ProcessNotFound, std.posix.kill(pid, @enumFromInt(0)));
}

test "a qemu that cannot spawn reports the spawn error" {
	const io = std.testing.io;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	try std.testing.expectError(error.QemuSpawnFailed, runQemu(io, arena.allocator(), .{
		.argv = &.{"/nonexistent/yudae-qemu"},
		.dir = "/tmp",
		.name = "boot-test",
		.mem_mb = 64,
		.cores = 1,
		.attach = &.{},
		.group = false,
	}));
}
