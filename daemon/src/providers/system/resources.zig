const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const fmt = @import("../../lib/text/fmt.zig");
const gpu = @import("../../lib/sys/gpu.zig");
const proc = @import("../../lib/sys/proc.zig");
const System = @import("system.zig").System;

const alerts = @import("../remote/alerts.zig");
const exec = @import("../../lib/sys/exec.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const linux = std.os.linux;

const fresh_ms = 900;
const stale_ms = 5_000;
const first_ms = 250;
const kept = 60;
const most_rows = 60;
const few_rows = 12;
const quiet_pct = 10;
const ticks_a_second = 100;
const sector = 512;

pub const Sort = enum { cpu, memory, gpu, disk };

pub const Wish = struct { sort: Sort = .cpu, query: []const u8 = "", open: i32 = 0, graphs: bool = false };

const Point = struct { cpu: f64 = 0, memory: f64 = 0, gpu: f64 = 0, disk: f64 = 0, down: f64 = 0, up: f64 = 0 };

const Row = struct {
	pid: i32,
	started: i64,
	name: []const u8,
	cpu: f64 = 0,
	memory: u64 = 0,
	gpu: u64 = 0,
	disk: f64 = 0,
	count: u32 = 1,

	fn weight(self: Row, sort: Sort) f64 {
		return switch (sort) {
			.cpu => self.cpu,
			.memory => @floatFromInt(self.memory),
			.gpu => @floatFromInt(self.gpu),
			.disk => self.disk,
		};
	}

	fn before(sort: Sort, a: Row, b: Row) bool {
		const left = a.weight(sort);
		const right = b.weight(sort);
		return if (left != right) left > right else if (a.memory != b.memory) a.memory > b.memory else a.pid < b.pid;
	}
};

const Task = struct { row: Row, parent: i32, exe: []const u8, shared: u64, root: usize = 0 };

const Disk = struct { path: []const u8, used: u64, total: u64 };

const Counted = struct { ticks: i64, disk: u64, started: i64 };

const Sample = struct {
	at: i64 = 0,
	cores: u32 = 1,
	now: Point = .{},
	celsius: ?f64 = null,
	used: u64 = 0,
	total: u64 = 0,
	card: ?gpu.Load = null,
	disks: []const Disk = &.{},
	tasks: []Task = &.{},
};

const Totals = struct { cpu: [4]i64 = @splat(0), disk: u64 = 0, down: u64 = 0, up: u64 = 0 };

const Statvfs = extern struct { bsize: c_ulong, frsize: c_ulong, blocks: u64, bfree: u64, bavail: u64, files: u64, ffree: u64, favail: u64, fsid: c_ulong, flag: c_ulong, namemax: c_ulong, spare: [6]c_int };
extern "c" fn statvfs(path: [*:0]const u8, out: *Statvfs) c_int;

pub const Resources = struct {
	mutex: Io.Mutex = .init,
	arenas: [2]std.heap.ArenaAllocator = @splat(.init(std.heap.smp_allocator)),
	side: u1 = 0,
	sample: Sample = .{},
	totals: Totals = .{},
	counted: std.array_hash_map.Auto(i32, Counted) = .empty,
	history: [kept]Point = @splat(.{}),
	points: usize = 0,
	nvml: ?gpu.Nvml = null,
	asked: bool = false,

	pub fn look(self: *Resources, io: Io, allocator: Allocator, wish: Wish) ![]u8 {
		self.mutex.lockUncancelable(io);
		defer self.mutex.unlock(io);
		const age = fmt.nowMs(io) - self.sample.at;
		if (age < 0 or age > stale_ms) {
			self.points = 0;
			try self.take(io);
			try io.sleep(.fromMilliseconds(first_ms), .awake);
			self.points = 0;
			try self.take(io);
		} else if (age >= fresh_ms) try self.take(io);
		return self.tell(allocator, wish);
	}

	pub fn glance(self: *Resources, io: Io, a: Allocator) !alerts.Reading {
		a.free(try self.look(io, a, .{}));
		self.mutex.lockUncancelable(io);
		defer self.mutex.unlock(io);
		const s = &self.sample;
		const disks = try a.alloc(alerts.Disk, s.disks.len);
		for (disks, s.disks) |*to, disk| to.* = .{ .path = try a.dupe(u8, disk.path), .used = disk.used, .total = disk.total };
		return .{ .disks = disks, .celsius = s.celsius orelse 0, .card_celsius = if (s.card) |card| card.celsius orelse 0 else 0, .memory = share(s.used, s.total), .failed = try failedUnits(io, a) };
	}

	fn take(self: *Resources, io: Io) !void {
		const side = self.side +% 1;
		const arena = &self.arenas[side];
		_ = arena.reset(.retain_capacity);
		const a = arena.allocator();
		const at = fmt.nowMs(io);
		const seconds = @max(0.001, fmt.seconds(at - self.sample.at));
		var next: Sample = .{ .at = at };

		const stat = try proc.readFile(io, a, "/proc/stat");
		const net = netBytes(io, a, proc.readFileOr(io, a, "/proc/net/dev"));
		const totals: Totals = .{
			.cpu = cpuLine(stat),
			.disk = diskBytes(io, a, proc.readFileOr(io, a, "/proc/diskstats")),
			.down = net.down,
			.up = net.up,
		};
		next.cores = @intCast(@max(1, std.mem.count(u8, stat, "\ncpu")));
		next.celsius = gpu.heatOf(io, a, "/sys/class/hwmon", &.{ "coretemp", "k10temp", "zenpower" });
		const meminfo = try proc.readFile(io, a, "/proc/meminfo");
		next.total = meminfoBytes(meminfo, "MemTotal:");
		next.used = next.total -| meminfoBytes(meminfo, "MemAvailable:");

		if (!self.asked) self.nvml = gpu.Nvml.open();
		self.asked = true;
		const seen: ?gpu.Seen = if (self.nvml) |*card| try card.see(a) else gpu.fromKernel(io, a, "/sys/class/drm");
		if (seen) |card| next.card = card.load;
		next.disks = try disksOf(a, proc.readFileOr(io, a, "/proc/self/mounts"));

		next.now = .{
			.cpu = System.percentOf(self.totals.cpu, totals.cpu) * 100,
			.memory = share(next.used, next.total),
			.gpu = if (next.card) |card| card.pct else 0,
			.disk = rate(self.totals.disk, totals.disk, seconds),
			.down = rate(self.totals.down, totals.down, seconds),
			.up = rate(self.totals.up, totals.up, seconds),
		};
		next.tasks = try self.tasksOf(io, a, seconds, next.cores, if (seen) |card| card.shares else &.{});
		self.totals = totals;
		self.sample = next;
		self.side = side;
		self.history[self.points % kept] = next.now;
		self.points += 1;
	}

	fn tasksOf(self: *Resources, io: Io, a: Allocator, seconds: f64, cores: u32, shares: []const gpu.Share) ![]Task {
		const list = try proc.listProcesses(io, a);
		const out = try a.alloc(Task, list.len);
		var counted: std.array_hash_map.Auto(i32, Counted) = .empty;
		errdefer counted.deinit(std.heap.smp_allocator);
		for (list, out) |*info, *task| {
			const now: Counted = .{ .ticks = info.ticks, .disk = processDisk(io, a, info.pid), .started = info.started };
			const old = self.counted.get(info.pid);
			const was = if (old) |o| (if (o.started == now.started) o else now) else now;
			try counted.put(std.heap.smp_allocator, info.pid, now);
			task.* = .{
				.parent = info.parent,
				.shared = @intCast(@max(0, info.shared_kb) * 1024),
				.exe = exeOf(io, a, info.pid),
				.row = .{
					.pid = info.pid,
					.started = info.started,
					.name = try a.dupe(u8, info.name()),
					.cpu = @as(f64, @floatFromInt(@max(0, now.ticks - was.ticks))) * 100 / ticks_a_second / seconds / @as(f64, @floatFromInt(cores)),
					.memory = @intCast(@max(0, info.rss_kb) * 1024),
					.disk = rate(was.disk, now.disk, seconds),
					.gpu = for (shares) |one| {
						if (one.pid == info.pid) break one.bytes;
					} else 0,
				},
			};
		}
		self.counted.deinit(std.heap.smp_allocator);
		self.counted = counted;
		try link(a, out);
		return out;
	}

	fn tell(self: *Resources, allocator: Allocator, wish: Wish) ![]u8 {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const s = &self.sample;
		const apps = try group(a, s.tasks);
		const top = try topLine(a, s, apps);
		const rows = try chosen(a, apps, s.tasks, wish);

		const count = if (wish.graphs) @min(self.points, kept) else 0;
		const most: usize = if (wish.graphs) most_rows else few_rows;
		const history = try a.alloc(Point, count);
		for (history, 0..) |*point, index| point.* = rounded(self.history[(self.points - count + index) % kept]);

		var inside: std.ArrayList(Row) = .empty;
		if (wish.open > 0) {
			for (s.tasks) |task| if (s.tasks[task.root].row.pid == wish.open) try inside.append(a, task.row);
			sortmod.stable(Row, inside.items, wish.sort, Row.before);
		}
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{
			.top = top,
			.cores = s.cores,
			.now = rounded(s.now),
			.celsius = s.celsius,
			.used = s.used,
			.total = s.total,
			.card = s.card,
			.disks = s.disks,
			.history = history,
			.count = rows.len,
			.apps = rows[0..@min(rows.len, most)],
			.inside = inside.items[0..@min(inside.items.len, most)],
		}, .{})});
	}
};

fn rounded(p: Point) Point {
	return .{ .cpu = @round(p.cpu * 10) / 10, .memory = @round(p.memory * 10) / 10, .gpu = @round(p.gpu), .disk = @round(p.disk), .down = @round(p.down), .up = @round(p.up) };
}

fn rate(before: u64, after: u64, seconds: f64) f64 {
	return @as(f64, @floatFromInt(after -| before)) / seconds;
}

fn share(part: u64, whole: u64) f64 {
	return if (whole == 0) 0 else @as(f64, @floatFromInt(part)) * 100 / @as(f64, @floatFromInt(whole));
}

fn cpuLine(stat: []const u8) [4]i64 {
	var out: [4]i64 = @splat(0);
	var fields = std.mem.tokenizeScalar(u8, stat[0 .. std.mem.findScalar(u8, stat, '\n') orelse stat.len], ' ');
	_ = fields.next();
	for (&out) |*slot| slot.* = std.fmt.parseInt(i64, fields.next() orelse "0", 10) catch 0;
	return out;
}

fn meminfoBytes(body: []const u8, key: []const u8) u64 {
	const at = std.mem.find(u8, body, key) orelse return 0;
	var fields = std.mem.tokenizeAny(u8, body[at + key.len ..], " \n");
	return (std.fmt.parseInt(u64, fields.next() orelse "0", 10) catch 0) * 1024;
}

fn realDisk(name: []const u8) bool {
	for ([_][]const u8{ "loop", "ram", "zram", "dm-", "md" }) |start| if (std.mem.startsWith(u8, name, start)) return false;
	return true;
}

fn diskBytes(io: Io, a: Allocator, body: []const u8) u64 {
	var total: u64 = 0;
	var lines = std.mem.tokenizeScalar(u8, body, '\n');
	while (lines.next()) |line| {
		var fields = std.mem.tokenizeScalar(u8, line, ' ');
		_ = fields.next();
		_ = fields.next();
		const name = fields.next() orelse continue;
		if (!realDisk(name)) continue;
		const path = std.fmt.allocPrint(a, "/sys/block/{s}", .{name}) catch continue;
		if (!proc.exists(io, path)) continue;
		var index: usize = 0;
		while (fields.next()) |field| : (index += 1) {
			if (index == 2 or index == 6) total += (std.fmt.parseInt(u64, field, 10) catch 0) * sector;
		}
	}
	return total;
}

const Net = struct { down: u64 = 0, up: u64 = 0 };

fn netBytes(io: Io, a: Allocator, body: []const u8) Net {
	var net: Net = .{};
	var lines = std.mem.tokenizeScalar(u8, body, '\n');
	while (lines.next()) |line| {
		const name = std.mem.trim(u8, line[0 .. std.mem.findScalar(u8, line, ':') orelse continue], " ");
		const path = std.fmt.allocPrint(a, "/sys/class/net/{s}/device", .{name}) catch continue;
		if (!proc.exists(io, path)) continue;
		net.down += proc.devBytes(body, name, true);
		net.up += proc.devBytes(body, name, false);
	}
	return net;
}

fn processDisk(io: Io, a: Allocator, pid: i32) u64 {
	var buffer: [32]u8 = undefined;
	const path = std.fmt.bufPrint(&buffer, "/proc/{d}/io", .{pid}) catch return 0;
	const body = proc.readFile(io, a, path) catch return 0;
	var total: u64 = 0;
	var lines = std.mem.tokenizeScalar(u8, body, '\n');
	while (lines.next()) |line| {
		for ([_][]const u8{ "read_bytes: ", "write_bytes: " }) |key| {
			if (std.mem.startsWith(u8, line, key)) total += std.fmt.parseInt(u64, line[key.len..], 10) catch 0;
		}
	}
	return total;
}

fn exeOf(io: Io, a: Allocator, pid: i32) []const u8 {
	var path: [32]u8 = undefined;
	var target: [Io.Dir.max_path_bytes]u8 = undefined;
	const at = std.fmt.bufPrint(&path, "/proc/{d}/exe", .{pid}) catch return "";
	const len = Io.Dir.readLinkAbsolute(io, at, &target) catch return "";
	return a.dupe(u8, target[0..len]) catch "";
}

fn disksOf(a: Allocator, mounts: []const u8) ![]const Disk {
	var out: std.ArrayList(Disk) = .empty;
	var sources: std.ArrayList([]const u8) = .empty;
	var lines = std.mem.tokenizeScalar(u8, mounts, '\n');
	next: while (lines.next()) |line| {
		var fields = std.mem.tokenizeScalar(u8, line, ' ');
		const source = fields.next() orelse continue;
		const path = fields.next() orelse continue;
		const root = std.mem.eql(u8, path, "/");
		if (!root and (!std.mem.startsWith(u8, source, "/dev/") or std.mem.startsWith(u8, source, "/dev/loop") or std.mem.startsWith(u8, path, "/boot") or std.mem.startsWith(u8, path, "/efi"))) continue;
		for (sources.items) |known| if (std.mem.eql(u8, known, source)) continue :next;
		var info: Statvfs = undefined;
		if (statvfs(try a.dupeSentinel(u8, path, 0), &info) != 0 or info.blocks == 0) continue;
		try sources.append(a, source);
		const used = (info.blocks - info.bfree) * info.frsize;
		try out.append(a, .{ .path = path, .used = used, .total = used + info.bavail * info.frsize });
	}
	return out.items;
}

fn link(a: Allocator, tasks: []Task) !void {
	var places: std.array_hash_map.Auto(i32, usize) = .empty;
	for (tasks, 0..) |*task, index| {
		task.root = index;
		try places.put(a, task.row.pid, index);
	}
	for (tasks, 0..) |*task, index| {
		if (task.exe.len == 0) continue;
		var at = index;
		for (0..tasks.len) |_| {
			const up = places.get(tasks[at].parent) orelse break;
			if (up == at or !std.mem.eql(u8, tasks[up].exe, task.exe)) break;
			at = up;
		}
		task.root = at;
	}
}

fn group(a: Allocator, tasks: []const Task) ![]Row {
	var places: std.array_hash_map.Auto(usize, struct { row: Row, shared: u64 }) = .empty;
	for (tasks) |task| {
		const slot = try places.getOrPut(a, task.root);
		const root = tasks[task.root].row;
		if (!slot.found_existing) slot.value_ptr.* = .{ .row = .{ .pid = root.pid, .started = root.started, .name = root.name, .count = 0 }, .shared = 0 };
		const row = &slot.value_ptr.row;
		row.cpu += task.row.cpu;
		row.gpu += task.row.gpu;
		row.disk += task.row.disk;
		row.count += 1;
		row.memory += task.row.memory -| task.shared;
		slot.value_ptr.shared = @max(slot.value_ptr.shared, @min(task.shared, task.row.memory));
	}
	const out = try a.alloc(Row, places.count());
	for (places.values(), out) |one, *row| {
		row.* = one.row;
		row.memory += one.shared;
	}
	return out;
}

fn chosen(a: Allocator, apps: []const Row, tasks: []const Task, wish: Wish) ![]Row {
	const query = std.mem.trim(u8, wish.query, " ");
	var out: std.ArrayList(Row) = .empty;
	for (apps) |app| {
		const hit = query.len == 0 or for (tasks) |task| {
			if (tasks[task.root].row.pid == app.pid and std.ascii.findIgnoreCase(task.row.name, query) != null) break true;
		} else false;
		if (hit) try out.append(a, app);
	}
	sortmod.stable(Row, out.items, wish.sort, Row.before);
	return out.items;
}

fn topLine(a: Allocator, s: *const Sample, apps: []const Row) ![]const u8 {
	const card = if (s.card) |c| @max(c.pct, share(c.used, c.total)) else 0;
	const loads = [_]struct { sort: Sort, pct: f64, what: []const u8 }{
		.{ .sort = .cpu, .pct = s.now.cpu, .what = "the processor" },
		.{ .sort = .memory, .pct = s.now.memory, .what = "the memory" },
		.{ .sort = .gpu, .pct = card, .what = "the graphics card" },
	};
	var most = loads[0];
	for (loads[1..]) |one| if (one.pct > most.pct) {
		most = one;
	};
	if (most.pct < quiet_pct or apps.len == 0) return "Nothing much is going on.";
	var first = apps[0];
	for (apps[1..]) |app| if (Row.before(most.sort, app, first)) {
		first = app;
	};
	const text = try std.fmt.allocPrint(a, "{d:.0}% of {s} is in use", .{ most.pct, most.what });
	const whole: f64 = switch (most.sort) {
		.memory => @floatFromInt(s.used),
		.gpu => if (s.card) |c| @floatFromInt(c.used) else 0,
		else => most.pct,
	};
	const part = if (whole > 0) first.weight(most.sort) / whole else 0;
	if (part < 0.1) return std.fmt.allocPrint(a, "{s}.", .{text});
	return std.fmt.allocPrint(a, "{s}, {s} by {s}.", .{ text, if (part >= 0.5) "most of it" else "the biggest part", first.name });
}

fn failedUnits(io: Io, a: Allocator) ![]const []const u8 {
	var all: std.ArrayList([]const u8) = .empty;
	for ([_][]const u8{ "--user", "--system" }) |whose| {
		const said = exec.run(io, a, &.{ "systemctl", whose, "list-units", "--failed", "--plain", "--no-legend", "--type=service" }) catch continue;
		try unitNames(a, said.out, &all);
	}
	return all.items;
}

fn unitNames(a: Allocator, text: []const u8, all: *std.ArrayList([]const u8)) !void {
	var lines = std.mem.splitScalar(u8, text, '\n');
	while (lines.next()) |line| {
		var words = std.mem.tokenizeScalar(u8, line, ' ');
		const name = words.next() orelse continue;
		if (std.mem.endsWith(u8, name, ".service")) try all.append(a, name);
	}
}

test "failed services are read by name" {
	var all: std.ArrayList([]const u8) = .empty;
	defer all.deinit(std.testing.allocator);
	try unitNames(std.testing.allocator, "foo.service loaded failed failed Foo it\n\nbar@1.service loaded failed failed Bar\n", &all);
	try std.testing.expectEqualDeep(@as([]const []const u8, &.{ "foo.service", "bar@1.service" }), all.items);
}

/// The sign, the lock and the remote connection run in these.
const ours = [_][]const u8{ "dome-shell", "yudaemond", "dome-remote", "dome-seat", "Hyprland" };

pub fn end(allocator: Allocator, pid: i32, started: i64, force: bool) ![]u8 {
	if (pid <= 1) return error.NoSuchProcess;
	const opened = linux.pidfd_open(pid, 0);
	if (linux.errno(opened) != .SUCCESS) return error.NoSuchProcess;
	const fd: i32 = @intCast(opened);
	defer _ = linux.close(fd);
	var path: [32]u8 = undefined;
	const stat = try std.fmt.bufPrintSentinel(&path, "/proc/{d}/stat", .{pid}, 0);
	var body: [1024]u8 = undefined;
	const file = linux.open(stat, .{ .CLOEXEC = true }, 0);
	if (linux.errno(file) != .SUCCESS) return error.NoSuchProcess;
	defer _ = linux.close(@intCast(file));
	const got = linux.read(@intCast(file), &body, body.len);
	if (linux.errno(got) != .SUCCESS or proc.statField(body[0..got], 19) != started) return error.NoSuchProcess;
	const name_from = std.mem.findScalar(u8, body[0..got], '(') orelse return error.NoSuchProcess;
	const name_to = std.mem.findScalarLast(u8, body[0..got], ')') orelse return error.NoSuchProcess;
	for (ours) |name| if (std.mem.eql(u8, name, body[name_from + 1 .. name_to])) return error.Protected;
	return switch (linux.errno(linux.pidfd_send_signal(fd, if (force) .KILL else .TERM, null, 0))) {
		.SUCCESS => std.fmt.allocPrint(allocator, "{{\"name\":{f}}}", .{std.json.fmt(body[name_from + 1 .. name_to], .{})}),
		.PERM => error.NotYours,
		else => error.NoSuchProcess,
	};
}

fn madeUp(pid: i32, parent: i32, name: []const u8, exe: []const u8, cpu: f64, memory: u64, shared: u64) Task {
	return .{ .parent = parent, .exe = exe, .shared = shared, .row = .{ .pid = pid, .started = 1, .name = name, .cpu = cpu, .memory = memory } };
}

test "a browser is one row, its shared memory counts once, and a second copy stays apart" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var tasks = [_]Task{
		madeUp(12, 11, "Web Content", "/b/fox", 30, 500, 100),
		madeUp(10, 1, "fox", "/b/fox", 5, 400, 200),
		madeUp(11, 10, "Socket", "/b/fox", 1, 150, 100),
		madeUp(20, 1, "fox", "/b/fox", 2, 100, 50),
		madeUp(30, 10, "helper", "/b/other", 9, 90, 0),
		madeUp(40, 2, "kworker", "", 0, 0, 0),
		madeUp(41, 2, "kworker", "", 0, 0, 0),
	};
	try link(a, &tasks);
	const apps = try group(a, &tasks);
	try std.testing.expectEqual(5, apps.len);
	const first = (try chosen(a, apps, &tasks, .{}))[0];
	try std.testing.expectEqualStrings("fox", first.name);
	try std.testing.expectEqual(10, first.pid);
	try std.testing.expectEqual(36, first.cpu);
	try std.testing.expectEqual(3, first.count);
	try std.testing.expectEqual(400 + 200 + 50 + 200, first.memory);
	const found = try chosen(a, apps, &tasks, .{ .query = "web" });
	try std.testing.expectEqual(1, found.len);
	try std.testing.expectEqual(10, found[0].pid);

	var sample: Sample = .{ .now = .{ .cpu = 47, .memory = 20 } };
	try std.testing.expectEqualStrings("47% of the processor is in use, most of it by fox.", try topLine(a, &sample, apps));
	sample.now.cpu = 90;
	try std.testing.expectEqualStrings("90% of the processor is in use, the biggest part by fox.", try topLine(a, &sample, apps));
	for (apps) |*app| app.cpu = 0.2;
	try std.testing.expectEqualStrings("90% of the processor is in use.", try topLine(a, &sample, apps));
	sample.now = .{ .cpu = 3, .memory = 4 };
	try std.testing.expectEqualStrings("Nothing much is going on.", try topLine(a, &sample, apps));
}

test "looking twice in a second takes one sample, and this process is in it" {
	const a = std.testing.allocator;
	const io = std.testing.io;
	var self: Resources = .{};
	defer for (&self.arenas) |*arena| arena.deinit();
	defer self.counted.deinit(std.heap.smp_allocator);
	const me: i32 = linux.getpid();
	a.free(try self.look(io, a, .{}));
	const at = self.sample.at;
	const again = try self.look(io, a, .{ .sort = .memory });
	defer a.free(again);
	try std.testing.expectEqual(at, self.sample.at);
	try std.testing.expect(std.mem.find(u8, again, "\"history\":[]") != null);
	const graphs = try self.look(io, a, .{ .graphs = true });
	defer a.free(graphs);
	try std.testing.expect(std.mem.find(u8, graphs, "\"history\":[{") != null);
	try std.testing.expect(self.sample.total > self.sample.used and self.sample.used > 0 and self.sample.disks.len > 0);
	for (self.sample.tasks) |task| {
		if (task.row.pid == me) return try std.testing.expect(task.row.memory > 0 and task.exe.len > 0);
	}
	return error.NotListed;
}

test "a process is ended only when it is still the same one" {
	const io = std.testing.io;
	var child = try std.process.spawn(io, .{ .argv = &.{ "sleep", "30" } });
	const pid = child.id.?;
	const info = proc.readProcess(io, std.testing.allocator, pid).?;
	try std.testing.expect(info.started > 0 and info.parent == linux.getpid());
	try std.testing.expectError(error.NoSuchProcess, end(std.testing.allocator, pid, info.started + 1, true));
	try std.testing.expectError(error.NoSuchProcess, end(std.testing.allocator, 1, 0, true));
	try std.testing.expect(proc.running(io, std.testing.allocator, pid));
	const ended = try end(std.testing.allocator, pid, info.started, false);
	defer std.testing.allocator.free(ended);
	try std.testing.expectEqualStrings("{\"name\":\"sleep\"}", ended);
	const term = try child.wait(io);
	try std.testing.expect(term == .signal);
}
