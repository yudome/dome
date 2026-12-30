const std = @import("std");
const sortmod = @import("../lib/sort.zig");
const json = @import("../lib/text/json.zig");
const proc = @import("../lib/sys/proc.zig");
const sock = @import("../lib/sys/sock.zig");
const exec = @import("../lib/sys/exec.zig");
const sleep = @import("../lib/sys/sleep.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

const usage =
	\\usage: yudae mem [--json] [--seconds N] [--maps N] [name...]
	\\       yudae mem measure [--seconds 45] [--json] [name...]
	\\       yudae mem check [--profile host|vm] [--budget file] [--seconds N]
	\\       yudae mem leak [--profile host|vm] [--budget file]
	\\       yudae mem (blame|cpu) [surface] [--json] [--budget file]
	\\
;

const default_names = [_][]const u8{ "dome-shell", "Hyprland", "yudaemond" };

pub const Kind = enum { heap, js, gpu, driver, shm, files, code };

pub fn kindOf(name: []const u8) Kind {
	if (name.len == 0 or name[0] == '[') return if (std.mem.eql(u8, name, "[vdso]") or std.mem.eql(u8, name, "[vvar]") or std.mem.eql(u8, name, "[vsyscall]")) .code else .heap;
	if (std.mem.indexOf(u8, name, "JSGCHeap") != null) return .js;
	if (std.mem.startsWith(u8, name, "/dev/nvidia") or std.mem.startsWith(u8, name, "/dev/dri") or std.mem.startsWith(u8, name, "anon_inode:")) return .gpu;
	for ([_][]const u8{ "nvidia", "LLVM", "gallium", "libGL", "libEGL", "mesa", "vulkan", "libdrm", "/dri/" }) |driver| {
		if (std.mem.indexOf(u8, name, driver) != null) return .driver;
	}
	if (std.mem.startsWith(u8, name, "/memfd:") or std.mem.startsWith(u8, name, "/dev/shm") or std.mem.startsWith(u8, name, "/SYSV")) return .shm;
	if (std.mem.indexOf(u8, name, ".so") != null or std.mem.indexOf(u8, name, "/bin/") != null) return .code;
	return .files;
}

const Mapping = struct { name: []const u8, pss_kb: i64 };
const Entry = struct { key: []const u8, value: i64 };

const Sample = struct {
	name: []const u8,
	pid: i32,
	rss_kb: i64 = 0,
	anon_kb: i64 = 0,
	file_kb: i64 = 0,
	shmem_kb: i64 = 0,
	swap_kb: i64 = 0,
	pss_kb: i64 = 0,
	kinds: [std.enums.values(Kind).len]i64 = @splat(0),
	threads: i64 = 0,
	ticks: i64 = 0,
	cpu: f64 = 0,
	wakeups: f64 = 0,
	spawns: i64 = 0,
	cgroup: []const u8 = "",
	events: []const Entry = &.{},
	stat: []const Entry = &.{},
	smaps: bool = false,
	maps: []Mapping = &.{},
};

fn field(body: []const u8, key: []const u8) i64 {
	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |line| {
		if (!std.mem.startsWith(u8, line, key) or line.len <= key.len or line[key.len] != ':') continue;
		var words = std.mem.tokenizeAny(u8, line[key.len + 1 ..], " \t");
		return std.fmt.parseInt(i64, words.next() orelse "0", 10) catch 0;
	}
	return 0;
}

pub fn foldSmaps(allocator: Allocator, body: []const u8, sample: *Sample) !void {
	var named: std.StringHashMapUnmanaged(i64) = .empty;
	var current: []const u8 = "";
	var lines = std.mem.splitScalar(u8, body, '\n');

	while (lines.next()) |line| {
		const first = line[0 .. std.mem.indexOfScalar(u8, line, ' ') orelse line.len];
		if (first.len > 0 and first[first.len - 1] != ':' and std.mem.indexOfScalar(u8, first, '-') != null) {
			var words = std.mem.tokenizeScalar(u8, line, ' ');
			for (0..5) |_| _ = words.next();
			current = std.mem.trim(u8, words.rest(), " ");
			continue;
		}
		const marker = if (std.mem.startsWith(u8, line, "Pss:")) "Pss:" else if (std.mem.startsWith(u8, line, "SwapPss:")) "SwapPss:" else continue;

		var words = std.mem.tokenizeAny(u8, line[marker.len..], " \t");
		const kb = std.fmt.parseInt(i64, words.next() orelse "0", 10) catch 0;
		sample.pss_kb += kb;
		sample.kinds[@intFromEnum(kindOf(current))] += kb;

		const key = if (current.len == 0) "[anon]" else current;
		const entry = try named.getOrPut(allocator, key);
		if (!entry.found_existing) entry.value_ptr.* = 0;
		entry.value_ptr.* += kb;
	}

	var maps = try allocator.alloc(Mapping, named.count());
	var entries = named.iterator();
	var index: usize = 0;
	while (entries.next()) |entry| : (index += 1) maps[index] = .{ .name = entry.key_ptr.*, .pss_kb = entry.value_ptr.* };
	sortmod.stable(Mapping, maps, {}, struct {
		fn more(_: void, a: Mapping, b: Mapping) bool {
			return a.pss_kb > b.pss_kb;
		}
	}.more);
	sample.maps = maps;
	sample.smaps = true;
}

fn measure(io: Io, allocator: Allocator, info: proc.ProcessInfo) Sample {
	var sample: Sample = .{ .name = allocator.dupe(u8, info.name()) catch "", .pid = info.pid, .ticks = info.ticks };

	const status = proc.readFile(io, allocator, std.fmt.allocPrint(allocator, "/proc/{d}/status", .{info.pid}) catch return sample) catch "";
	sample.rss_kb = field(status, "VmRSS");
	sample.anon_kb = field(status, "RssAnon");
	sample.file_kb = field(status, "RssFile");
	sample.shmem_kb = field(status, "RssShmem");
	sample.swap_kb = field(status, "VmSwap");
	sample.threads = field(status, "Threads");

	const path = std.fmt.allocPrint(allocator, "/proc/{d}/smaps", .{info.pid}) catch return sample;
	if (proc.readFileLimit(io, allocator, path, 64 * 1024 * 1024)) |smaps| {
		foldSmaps(allocator, smaps, &sample) catch {};
	} else |_| {}

	return sample;
}

fn wanted(name: []const u8, names: []const []const u8) bool {
	for (names) |entry| if (std.mem.eql(u8, entry, name)) return true;
	return false;
}

const Wake = struct { pid: i32, count: i64 };
const Spawns = struct { pid: i32, value: i64 };

fn spawns(io: Io, allocator: Allocator) ?Spawns {
	const body = sock.state(io, allocator) catch return null;
	const parsed = json.parse(allocator, body) catch return null;
	const daemon = json.field(parsed.value, "daemon") orelse return null;
	const pid = json.integer(json.field(daemon, "pid"));
	if (pid <= 0) return null;
	return .{ .pid = @intCast(pid), .value = json.integer(json.field(daemon, "spawns")) };
}

fn readEntries(io: Io, allocator: Allocator, path: []const u8) ![]const Entry {
	const body = try proc.readFileLimit(io, allocator, path, 16 * 1024 * 1024);
	var list: std.ArrayList(Entry) = .empty;
	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |line| {
		var words = std.mem.tokenizeAny(u8, line, " \t");
		const key = words.next() orelse continue;
		const value = std.fmt.parseInt(i64, words.next() orelse continue, 10) catch continue;
		try list.append(allocator, .{ .key = key, .value = value });
	}
	return list.toOwnedSlice(allocator);
}

fn serviceGroup(io: Io, allocator: Allocator, pid: i32) []const u8 {
	if (pid <= 0) return "";
	const path = std.fmt.allocPrint(allocator, "/proc/{d}/cgroup", .{pid}) catch return "";
	const body = proc.readFile(io, allocator, path) catch return "";
	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |line| {
		if (!std.mem.startsWith(u8, line, "0::")) continue;
		return std.mem.trim(u8, line[3..], " \t");
	}
	return "";
}

fn mainDaemon(io: Io, allocator: Allocator, pid: i32) bool {
	const group = serviceGroup(io, allocator, pid);
	if (!std.mem.endsWith(u8, group, "/yudaemond.service")) return false;
	const path = std.fmt.allocPrint(allocator, "/proc/{d}/cmdline", .{pid}) catch return false;
	const body = proc.readFileLimit(io, allocator, path, 4096) catch return false;
	var args = std.mem.splitScalar(u8, body, 0);
	_ = args.next();
	while (args.next()) |arg| if (std.mem.eql(u8, arg, "run")) return true;
	return false;
}

fn readService(io: Io, allocator: Allocator, pid: i32) !?Sample {
	const group = serviceGroup(io, allocator, pid);
	if (group.len == 0) return null;
	const base = try std.fmt.allocPrint(allocator, "/sys/fs/cgroup{s}", .{group});
	const events = readEntries(io, allocator, try std.fmt.allocPrint(allocator, "{s}/memory.events", .{base})) catch &.{};
	const stat = readEntries(io, allocator, try std.fmt.allocPrint(allocator, "{s}/memory.stat", .{base})) catch &.{};
	return .{ .name = "", .pid = pid, .cgroup = base, .events = events, .stat = stat };
}

fn collect(io: Io, allocator: Allocator, names: []const []const u8, seconds: u64) ![]Sample {
	const before = try proc.listProcesses(io, allocator);
	const self_pid = std.os.linux.getpid();
	const spawns_before = spawns(io, allocator);
	var wakes: std.ArrayList(Wake) = .empty;
	for (before) |old| {
		if (old.pid == self_pid or !wanted(old.name(), names)) continue;
		if (std.mem.eql(u8, old.name(), "yudaemond") and !mainDaemon(io, allocator, old.pid)) continue;
		try wakes.append(allocator, .{ .pid = old.pid, .count = proc.wakeups(io, allocator, old.pid) });
	}
	if (seconds > 0) sleep.ms(seconds * 1000);
	const after = try proc.listProcesses(io, allocator);
	const spawns_after = spawns(io, allocator);

	var out: std.ArrayList(Sample) = .empty;
	for (after) |info| {
		if (info.pid == self_pid or !wanted(info.name(), names)) continue;
		if (std.mem.eql(u8, info.name(), "yudaemond") and !mainDaemon(io, allocator, info.pid)) continue;

		var sample = measure(io, allocator, info);
		for (before) |old| {
			if (old.pid != info.pid or seconds == 0) continue;
			sample.cpu = @as(f64, @floatFromInt(info.ticks - old.ticks)) / @as(f64, @floatFromInt(seconds));
		}
		if (seconds > 0) {
			for (wakes.items) |wake| {
				if (wake.pid != info.pid) continue;
				sample.wakeups = @as(f64, @floatFromInt(@max(0, proc.wakeups(io, allocator, info.pid) - wake.count))) / @as(f64, @floatFromInt(seconds));
				break;
			}
			if (spawns_before) |b| if (spawns_after) |a| {
				if (b.pid == info.pid and a.pid == info.pid) sample.spawns = @max(0, a.value - b.value);
			};
		}
		if (std.mem.eql(u8, info.name(), "yudaemond")) {
			if (try readService(io, allocator, info.pid)) |service| {
				sample.cgroup = service.cgroup;
				sample.events = service.events;
				sample.stat = service.stat;
			}
		}
		try out.append(allocator, sample);
	}

	return out.toOwnedSlice(allocator);
}

fn mb(kb: i64) f64 {
	return @as(f64, @floatFromInt(kb)) / 1024.0;
}

fn mbBytes(bytes: i64) f64 {
	return @as(f64, @floatFromInt(bytes)) / (1024.0 * 1024.0);
}

fn writeEntries(w: *Io.Writer, entries: []const Entry) !void {
	try w.writeAll("{");
	for (entries, 0..) |entry, at| {
		if (at > 0) try w.writeAll(",");
		try json.encodeText(w, entry.key);
		try w.print(":{d}", .{entry.value});
	}
	try w.writeAll("}");
}

fn writeJson(w: *Io.Writer, samples: []const Sample, maps: usize) !void {
	try w.writeAll("[");
	for (samples, 0..) |sample, index| {
		if (index > 0) try w.writeAll(",");
		try w.print("{{\"name\":\"{s}\",\"pid\":{d},\"rssKb\":{d},\"anonKb\":{d},\"fileKb\":{d},\"shmemKb\":{d},\"swapKb\":{d},\"pssKb\":{d},\"threads\":{d},\"cpu\":{d:.2},\"wakeups\":{d:.2},\"spawns\":{d},\"smaps\":{s}", .{ sample.name, sample.pid, sample.rss_kb, sample.anon_kb, sample.file_kb, sample.shmem_kb, sample.swap_kb, sample.pss_kb, sample.threads, sample.cpu, sample.wakeups, sample.spawns, if (sample.smaps) "true" else "false" });
		try w.writeAll(",\"pssKbBy\":{");
		for (std.enums.values(Kind), 0..) |kind, at| {
			if (at > 0) try w.writeAll(",");
			try w.print("\"{s}\":{d}", .{ @tagName(kind), sample.kinds[@intFromEnum(kind)] });
		}
		if (sample.cgroup.len > 0) {
			try w.writeAll("},\"cgroup\":");
			try json.encodeText(w, sample.cgroup);
			try w.writeAll(",\"events\":");
			try writeEntries(w, sample.events);
			try w.writeAll(",\"stat\":");
			try writeEntries(w, sample.stat);
		} else try w.writeAll("}");
		try w.writeAll(",\"maps\":[");
		for (sample.maps[0..@min(maps, sample.maps.len)], 0..) |map, at| {
			if (at > 0) try w.writeAll(",");
			try w.writeAll("{\"name\":");
			try json.encodeText(w, map.name);
			try w.print(",\"pssKb\":{d}}}", .{map.pss_kb});
		}
		try w.writeAll("]}");
	}
	try w.writeAll("]\n");
}

fn entryValue(entries: []const Entry, key: []const u8) ?i64 {
	for (entries) |entry| if (std.mem.eql(u8, entry.key, key)) return entry.value;
	return null;
}

fn writeTable(w: *Io.Writer, samples: []const Sample, maps: usize) !void {
	try w.writeAll("process        pid      rss    anon     pss    swap |   heap     js    gpu driver    shm  files   code | thr  wake/s spawn  cpu%\n");
	var total_rss: i64 = 0;
	var total_pss: i64 = 0;
	for (samples) |s| {
		total_rss += s.rss_kb;
		total_pss += s.pss_kb;
		try w.print("{s:<12} {d:>6} {d:>7.1} {d:>7.1} {d:>7.1} {d:>7.1} |", .{ s.name, @as(u32, @intCast(s.pid)), mb(s.rss_kb), mb(s.anon_kb), mb(s.pss_kb), mb(s.swap_kb) });
		for (s.kinds) |kb| try w.print(" {d:>6.1}", .{mb(kb)});
		try w.print(" | {d:>3} {d:>7.1} {d:>5} {d:>6.1}{s}\n", .{ @as(u64, @intCast(s.threads)), s.wakeups, s.spawns, s.cpu, if (s.smaps) "" else "  (smaps denied: rss only)" });
	}
	try w.print("{s:<12} {s:>6} {d:>7.1} {s:>7} {d:>7.1}   MB\n", .{ "total", "", mb(total_rss), "", mb(total_pss) });

	for (samples) |s| {
		if (s.cgroup.len == 0) continue;
		try w.print("service {s}\n", .{s.cgroup});
		try w.print("  events", .{});
		for (s.events) |entry| try w.print(" {s}={d}", .{ entry.key, entry.value });
		try w.writeAll("\n  stat");
		for (s.stat) |entry| try w.print(" {s}={d}", .{ entry.key, entry.value });
		try w.writeAll("\n");
		if (s.stat.len > 0) {
			const file = entryValue(s.stat, "file") orelse 0;
			const slab = entryValue(s.stat, "slab") orelse 0;
			const anon = entryValue(s.stat, "anon") orelse 0;
			const max = entryValue(s.events, "max") orelse 0;
			try w.print("service memory: max={d} anon={d:.1}MB file={d:.1}MB slab={d:.1}MB\n", .{ max, mbBytes(anon), mbBytes(file), mbBytes(slab) });
		}
	}

	if (maps == 0) return;
	for (samples) |s| {
		if (!s.smaps) continue;
		try w.print("\n{s} ({d}) top mappings by pss\n", .{ s.name, @as(u32, @intCast(s.pid)) });
		for (s.maps[0..@min(maps, s.maps.len)]) |map| try w.print("  {d:>7.1}MB  {s:<6}  {s}\n", .{ mb(map.pss_kb), @tagName(kindOf(if (std.mem.eql(u8, map.name, "[anon]")) "" else map.name)), map.name });
	}
}

const Options = struct {
	verb: []const u8 = "",
	as_json: bool = false,
	seconds: u64 = 2,
	seconds_set: bool = false,
	maps: usize = 0,
	profile: []const u8 = "host",
	budget: []const u8 = "",
	names: std.ArrayList([]const u8) = .empty,
};

fn parseArgs(allocator: Allocator, args: []const []const u8) !Options {
	var options: Options = .{};
	var index: usize = 2;
	while (index < args.len) : (index += 1) {
		const arg = args[index];
		const next = if (index + 1 < args.len) args[index + 1] else "";
		if (std.mem.eql(u8, arg, "--json")) {
			options.as_json = true;
		} else if (std.mem.eql(u8, arg, "--seconds")) {
			options.seconds = std.fmt.parseInt(u64, next, 10) catch return error.Usage;
			options.seconds_set = true;
			index += 1;
		} else if (std.mem.eql(u8, arg, "--maps")) {
			options.maps = std.fmt.parseInt(usize, next, 10) catch return error.Usage;
			index += 1;
		} else if (std.mem.eql(u8, arg, "--profile")) {
			options.profile = next;
			index += 1;
		} else if (std.mem.eql(u8, arg, "--budget")) {
			options.budget = next;
			index += 1;
		} else if (options.verb.len == 0 and options.names.items.len == 0 and (std.mem.eql(u8, arg, "measure") or std.mem.eql(u8, arg, "check") or std.mem.eql(u8, arg, "leak") or std.mem.eql(u8, arg, "blame") or std.mem.eql(u8, arg, "cpu"))) {
			options.verb = arg;
		} else if (std.mem.startsWith(u8, arg, "-")) {
			return error.Usage;
		} else {
			try options.names.append(allocator, arg);
		}
	}
	return options;
}

pub fn run(io: Io, args: []const []const u8, json_out: bool) !void {
	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	var options = parseArgs(allocator, args) catch {
		std.debug.print("{s}", .{usage});
		std.process.exit(2);
	};
	if (json_out) options.as_json = true;
	if (std.mem.eql(u8, options.verb, "measure")) {
		if (!options.seconds_set) options.seconds = 45;
		options.verb = "";
	}

	var buffer: [16384]u8 = undefined;
	var writer = Io.File.stdout().writer(io, &buffer);
	const w = &writer.interface;
	defer w.flush() catch {};

	if (options.verb.len == 0) {
		const names = if (options.names.items.len > 0) options.names.items else &default_names;
		const samples = try collect(io, allocator, names, options.seconds);
		if (options.as_json) return writeJson(w, samples, options.maps);
		return writeTable(w, samples, options.maps);
	}

	const path = if (options.budget.len > 0) options.budget else try std.fmt.allocPrint(allocator, "{s}/daemon/mem.json", .{proc.repo(io, allocator)});
	const body = proc.readFile(io, allocator, path) catch {
		std.debug.print("mem: no budget at {s}\n", .{path});
		std.process.exit(2);
	};
	const budget = (try json.parse(allocator, body)).value;
	const spec = json.field(budget, "leak") orelse json.Value{ .null = {} };
	if (std.mem.eql(u8, options.verb, "blame") or std.mem.eql(u8, options.verb, "cpu")) return blame(io, allocator, w, spec, options);

	const profile = json.field(budget, options.profile) orelse {
		std.debug.print("mem: no profile {s} in {s}\n", .{ options.profile, path });
		std.process.exit(2);
	};

	var failed = false;
	if (std.mem.eql(u8, options.verb, "leak")) failed = !try leak(io, allocator, w, spec);

	const samples = try collect(io, allocator, &default_names, @intCast(@max(1, json.integer(json.field(profile, "cpuSeconds")))));
	try writeTable(w, samples, 0);
	if (!try check(w, samples, profile)) failed = true;

	try w.print("{s}\n", .{if (failed) "mem over budget" else "mem within budget"});
	w.flush() catch {};
	if (failed) std.process.exit(1);
}

fn check(w: *Io.Writer, samples: []const Sample, profile: json.Value) !bool {
	var ok = true;
	var total: i64 = 0;
	for (samples) |s| total += s.rss_kb;

	for (default_names) |name| {
		const limits = json.field(profile, name) orelse continue;
		var rss: i64 = 0;
		var cpu: f64 = 0;
		for (samples) |s| {
			if (!std.mem.eql(u8, s.name, name)) continue;
			rss += s.rss_kb;
			cpu += s.cpu;
		}
		if (rss == 0) {
			try w.print("FAIL {s:<12} not running\n", .{name});
			ok = false;
			continue;
		}
		ok = try gate(w, name, "rss MB", mb(rss), json.number(json.field(limits, "rssMb"))) and ok;
		ok = try gate(w, name, "cpu %", cpu, json.number(json.field(limits, "cpu"))) and ok;
	}
	return try gate(w, "total", "rss MB", mb(total), json.number(json.field(profile, "totalRssMb"))) and ok;
}

fn gate(w: *Io.Writer, name: []const u8, what: []const u8, value: f64, limit: f64) !bool {
	if (limit <= 0) return true;
	const ok = value <= limit;
	try w.print("{s} {s:<12} {s:<7} {d:>8.1}  budget {d:.1}\n", .{ if (ok) "ok  " else "FAIL", name, what, value, limit });
	return ok;
}

fn leak(io: Io, allocator: Allocator, w: *Io.Writer, spec: json.Value) !bool {
	const pid = shellPid(io, allocator) orelse return error.NoShell;
	const shell = try shellPath(allocator, pid);
	const warmup: usize = @intCast(@max(1, json.integer(json.field(spec, "warmup"))));
	const rounds: usize = @intCast(@max(2, json.integer(json.field(spec, "rounds"))));
	const settle: u64 = @intCast(@max(500, json.integer(json.field(spec, "settleMs"))));
	const surfaces = json.listAt(spec, "surfaces");
	const step: u64 = @intCast(@max(100, json.integer(json.field(spec, "stepMs"))));

	if (surfaces.len == 0) return error.NoSurfaces;
	for (0..warmup) |_| try cycle(io, allocator, shell, surfaces, step);
	sleep.ms(settle);

	const values = try allocator.alloc(i64, rounds);
	const shared = try allocator.alloc(i64, rounds);
	for (0..rounds) |round| {
		try cycle(io, allocator, shell, surfaces, step);
		sleep.ms(settle);
		const memory = try shellMemory(io, allocator, pid);
		values[round] = memory.anon_kb;
		shared[round] = memory.shared_kb;
		try w.print("leak round {d}: dome-shell anon {d:.1}MB shared {d:.1}MB\n", .{ round + 1, mb(values[round]), mb(shared[round]) });
	}
	const growth = floorGrowth(values);
	try w.print("leak floor: first half {d:.1}MB, second half {d:.1}MB\n", .{ mb(std.mem.min(i64, values[0 .. (rounds + 1) / 2])), mb(std.mem.min(i64, values[(rounds + 1) / 2 ..])) });
	sleep.ms(settle * 4);

	const limit = json.number(json.field(spec, "growthMb"));
	const anon_ok = try gate(w, "dome-shell", "growth", mb(growth), limit);
	const shared_ok = try gate(w, "dome-shell", "shared growth", mb(floorGrowth(shared)), limit);
	return anon_ok and shared_ok;
}

pub fn floorGrowth(values: []const i64) i64 {
	if (values.len < 2) return 0;
	const half = (values.len + 1) / 2;
	return std.mem.min(i64, values[half..]) - std.mem.min(i64, values[0..half]);
}

const Cpu = struct {
	shell: f64,
	hypr: ?f64,
	daemon: ?f64,

	fn total(self: Cpu) f64 {
		return self.shell + (self.hypr orelse 0) + (self.daemon orelse 0);
	}

	fn delta(self: Cpu, idle: Cpu) Cpu {
		return .{
			.shell = self.shell - idle.shell,
			.hypr = if (self.hypr != null and idle.hypr != null) self.hypr.? - idle.hypr.? else null,
			.daemon = if (self.daemon != null and idle.daemon != null) self.daemon.? - idle.daemon.? else null,
		};
	}
};

const Buckets = [std.enums.values(Kind).len]i64;
const Probe = struct {
	ms: i64 = 0,
	memory: Memory = undefined,
	kinds: ?Buckets = null,
	shell: ?i64 = null,
	hypr: ?i64 = null,
	daemon: ?i64 = null,

	fn rate(self: Probe, prev: Probe) !Cpu {
		if (self.ms <= prev.ms or self.shell == null or prev.shell == null) return error.InvalidCpuSample;
		const scale = 1000.0 / @as(f64, @floatFromInt(self.ms - prev.ms));
		var cpu: Cpu = .{ .shell = @as(f64, @floatFromInt(self.shell.? - prev.shell.?)) * scale, .hypr = null, .daemon = null };
		inline for (.{ "hypr", "daemon" }) |key| {
			const start = @field(prev, key);
			const end = @field(self, key);
			if (start != null and end != null and end.? >= start.?) @field(cpu, key) = @as(f64, @floatFromInt(end.? - start.?)) * scale;
		}
		return cpu;
	}
};

fn probe(io: Io, pid: i32, detailed: bool) !Probe {
	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const allocator = arena.allocator();
	var out: Probe = .{ .memory = try shellMemory(io, allocator, pid) };
	const list = try proc.listProcesses(io, allocator);
	out.ms = Io.Clock.awake.now(io).toMilliseconds();
	const self_pid = std.os.linux.getpid();
	for (list) |info| {
		if (info.pid == self_pid) continue;
		if (info.pid == pid) {
			out.shell = info.ticks;
			if (detailed) {
				const sample = measure(io, allocator, info);
				if (sample.smaps and sample.pss_kb > 0) out.kinds = sample.kinds;
			}
		}
		if (std.mem.eql(u8, info.name(), "Hyprland")) out.hypr = (out.hypr orelse 0) + info.ticks;
		if (std.mem.eql(u8, info.name(), "yudaemond")) out.daemon = (out.daemon orelse 0) + info.ticks;
	}
	return out;
}

const Growth = struct { kind: Kind, kb: i64 };

fn largest(before: ?Buckets, after: ?Buckets) ?Growth {
	if (before == null or after == null) return null;
	var best: Growth = .{ .kind = .heap, .kb = 0 };
	for (std.enums.values(Kind), 0..) |kind, i| {
		const change = after.?[i] - before.?[i];
		if (change > best.kb) best = .{ .kind = kind, .kb = change };
	}
	return best;
}

const Blame = struct {
	surface: []const u8,
	openKb: i64,
	keptKb: i64,
	rssKbWhileOpen: i64,
	rssKbAfterClose: i64,
	openRssKb: i64,
	keptRssKb: i64,
	keptSharedKb: i64,
	openPssGrowth: ?Growth,
	keptPssGrowth: ?Growth,
	shellCpu: f64,
	hyprCpu: f64,
	daemonCpu: f64,
	idleCpu: Cpu,
	extraCpu: Cpu,

	fn more(cpu: bool, a: Blame, b: Blame) bool {
		if (cpu) return a.extraCpu.total() > b.extraCpu.total();
		if (a.keptRssKb == b.keptRssKb) return a.openRssKb > b.openRssKb;
		return a.keptRssKb > b.keptRssKb;
	}
};

fn showGrowth(w: *Io.Writer, growth: ?Growth) !void {
	const g = growth orelse return w.writeAll(" unavailable ");
	if (g.kb == 0) return w.writeAll("        none ");
	try w.print(" {s:>6} {d:>5.1}", .{ @tagName(g.kind), mb(g.kb) });
}

fn showCpu(w: *Io.Writer, value: ?f64) !void {
	if (value) |v| try w.print(" {d:>8.1}", .{v}) else try w.writeAll("        -");
}

fn report(w: *Io.Writer, rows: []Blame, cpu: bool, as_json: bool) !void {
	if (rows.len == 0) return error.NoMatchingSurface;
	sortmod.stable(Blame, rows, cpu, Blame.more);
	if (as_json) {
		try json.write(w, rows);
		return w.writeAll("\n");
	}
	if (cpu) {
		const first = rows[0];
		try w.writeAll("CPU by surface. Idle and open are totals. The last four columns show changes in percentage points.\n100% = one core. A dash means the process was unavailable.\n");
		try w.writeAll("surface           idle%    open%    extra    shell     Hypr   daemon\n");
		for (rows) |r| {
			try w.print("{s:<14} {d:>8.1} {d:>8.1} {d:>8.1}", .{ r.surface, r.idleCpu.total(), r.shellCpu + r.hyprCpu + r.daemonCpu, r.extraCpu.total() });
			try showCpu(w, r.extraCpu.shell);
			try showCpu(w, r.extraCpu.hypr);
			try showCpu(w, r.extraCpu.daemon);
			try w.writeAll("\n");
		}
		if (first.extraCpu.total() > 0) try w.print("Largest increase while open  {s}  +{d:.1} points\n", .{ first.surface, first.extraCpu.total() });
		return;
	}
	try w.writeAll("dome-shell memory in MiB. PSS shows the largest growing category.\n");
	try w.writeAll("After close     total RSS   RSS kept  anon kept  shm kept    PSS growth\n");
	for (rows) |r| {
		try w.print("{s:<15} {d:>9.1} {d:>10.1} {d:>10.1} {d:>9.1}", .{ r.surface, mb(r.rssKbAfterClose), mb(r.keptRssKb), mb(r.keptKb), mb(r.keptSharedKb) });
		try showGrowth(w, r.keptPssGrowth);
		try w.writeAll("\n");
	}
	if (rows[0].keptRssKb > 0) try w.print("Repeat with 'nix run .#blame -- mem {s}' to check for cache warmup.\n", .{rows[0].surface});
	sortmod.stable(Blame, rows, {}, struct {
		fn more(_: void, a: Blame, b: Blame) bool {
			return a.openRssKb > b.openRssKb;
		}
	}.more);
	try w.writeAll("\nWhile open      total RSS  RSS delta  anon delta    PSS growth\n");
	for (rows) |r| {
		try w.print("{s:<15} {d:>9.1} {d:>10.1} {d:>10.1}", .{ r.surface, mb(r.rssKbWhileOpen), mb(r.openRssKb), mb(r.openKb) });
		try showGrowth(w, r.openPssGrowth);
		try w.writeAll("\n");
	}
}

fn blame(io: Io, allocator: Allocator, w: *Io.Writer, spec: json.Value, options: Options) !void {
	const cpu = std.mem.eql(u8, options.verb, "cpu");
	if (options.names.items.len > 1) return error.Usage;
	const surfaces = json.listAt(spec, "surfaces");
	if (options.names.items.len == 1) {
		for (surfaces) |entry| {
			if (std.mem.eql(u8, json.text(entry), options.names.items[0])) break;
		} else {
			std.debug.print("Unknown surface '{s}'. Choose from", .{options.names.items[0]});
			for (surfaces) |entry| std.debug.print(" {s}", .{json.text(entry)});
			std.debug.print("\n", .{});
			return error.NoMatchingSurface;
		}
	}
	const pid = shellPid(io, allocator) orelse return error.NoShell;
	const shell = try shellPath(allocator, pid);
	const settle: u64 = @intCast(@max(500, json.integer(json.field(spec, "settleMs"))));
	const hold: u64 = @intCast(@max(500, 3 * json.integer(json.field(spec, "stepMs"))));
	var rows: std.ArrayList(Blame) = .empty;
	for (surfaces) |entry| {
		const surface = json.text(entry);
		if (options.names.items.len == 1 and !std.mem.eql(u8, surface, options.names.items[0])) continue;
		if (!options.as_json) std.debug.print("Sampling {s} ...\n", .{surface});
		if (rows.items.len == 0) {
			try call(io, allocator, shell, "killPopups");
			sleep.ms(settle);
		}
		const start = try probe(io, pid, false);
		sleep.ms(hold);
		const before = try probe(io, pid, !cpu);
		try call(io, allocator, shell, surface);
		sleep.ms(hold);
		const open = probe(io, pid, !cpu);
		try call(io, allocator, shell, "killPopups");
		const active = try open;
		sleep.ms(settle);
		const after = try probe(io, pid, !cpu);
		const idle = try before.rate(start);
		const busy = try active.rate(before);
		try rows.append(allocator, .{
			.surface = surface,
			.openKb = active.memory.anon_kb - before.memory.anon_kb,
			.keptKb = after.memory.anon_kb - before.memory.anon_kb,
			.rssKbWhileOpen = active.memory.rss_kb,
			.rssKbAfterClose = after.memory.rss_kb,
			.openRssKb = active.memory.rss_kb - before.memory.rss_kb,
			.keptRssKb = after.memory.rss_kb - before.memory.rss_kb,
			.keptSharedKb = after.memory.shared_kb - before.memory.shared_kb,
			.openPssGrowth = largest(before.kinds, active.kinds),
			.keptPssGrowth = largest(before.kinds, after.kinds),
			.shellCpu = busy.shell,
			.hyprCpu = busy.hypr orelse 0,
			.daemonCpu = busy.daemon orelse 0,
			.idleCpu = idle,
			.extraCpu = busy.delta(idle),
		});
	}
	try report(w, rows.items, cpu, options.as_json);
}

fn cycle(io: Io, allocator: Allocator, shell: []const u8, surfaces: []const json.Value, step: u64) !void {
	for (surfaces) |surface| {
		try call(io, allocator, shell, json.text(surface));
		sleep.ms(step);
		try call(io, allocator, shell, "killPopups");
		sleep.ms(step);
	}
}

fn call(io: Io, allocator: Allocator, shell: []const u8, function: []const u8) !void {
	const result = try exec.run(io, allocator, &.{ "timeout", "10", shell, "call", function });
	defer result.deinit(allocator);
	if (result.code != 0) {
		std.debug.print("mem: shell {s} failed ({d}): {s}\n", .{ function, result.code, result.err });
		return error.ShellCallFailed;
	}
}

fn shellPid(io: Io, allocator: Allocator) ?i32 {
	const list = proc.listProcesses(io, allocator) catch return null;
	for (list) |info| if (std.mem.eql(u8, info.name(), "dome-shell")) return info.pid;
	return null;
}

const Memory = struct { rss_kb: i64, anon_kb: i64, shared_kb: i64 };

fn parseMemory(status: []const u8) !Memory {
	const rss = field(status, "VmRSS");
	if (rss <= 0 or std.mem.indexOf(u8, status, "RssAnon:") == null or std.mem.indexOf(u8, status, "RssShmem:") == null) return error.MissingMemoryCounters;
	return .{ .rss_kb = rss, .anon_kb = field(status, "RssAnon"), .shared_kb = field(status, "RssShmem") };
}

fn shellMemory(io: Io, allocator: Allocator, pid: i32) !Memory {
	var buf: [64]u8 = undefined;
	const status = try proc.readFile(io, allocator, try std.fmt.bufPrint(&buf, "/proc/{d}/status", .{pid}));
	defer allocator.free(status);
	return parseMemory(status);
}

fn shellPath(allocator: Allocator, pid: i32) ![]const u8 {
	return std.fmt.allocPrint(allocator, "/proc/{d}/exe", .{pid});
}

test "kindOf sorts mappings into buckets" {
	try std.testing.expectEqual(Kind.heap, kindOf(""));
	try std.testing.expectEqual(Kind.heap, kindOf("[heap]"));
	try std.testing.expectEqual(Kind.code, kindOf("[vdso]"));
	try std.testing.expectEqual(Kind.js, kindOf("/memfd:JSGCHeap:QtQml (deleted)"));
	try std.testing.expectEqual(Kind.gpu, kindOf("/dev/nvidiactl"));
	try std.testing.expectEqual(Kind.driver, kindOf("/usr/lib/libnvidia-eglcore.so.620.73.04"));
	try std.testing.expectEqual(Kind.driver, kindOf("/usr/lib/libLLVM.so.21.1"));
	try std.testing.expectEqual(Kind.shm, kindOf("/memfd:yudae-wallpaper (deleted)"));
	try std.testing.expectEqual(Kind.code, kindOf("/usr/lib/libQt6Quick.so.6.12.1"));
	try std.testing.expectEqual(Kind.files, kindOf("/usr/share/fonts/TTF/Font.ttf"));
}

test "foldSmaps sums pss per bucket and per mapping" {
	const body =
		\\55d0c0000000-55d0c0021000 r--p 00000000 00:1f 123   /usr/bin/dome-shell
		\\Size:                132 kB
		\\Rss:                 120 kB
		\\Pss:                 100 kB
		\\55d0c2000000-55d0c4000000 rw-p 00000000 00:00 0     [heap]
		\\Pss:                5000 kB
		\\7f0000000000-7f0000100000 rw-p 00000000 00:00 0 
		\\Pss:                 300 kB
		\\7f0000200000-7f0000300000 rw-s 00000000 00:01 9     /memfd:JSGCHeap:QtQml (deleted)
		\\Pss:                 700 kB
		\\SwapPss:             400 kB
	;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	var sample: Sample = .{ .name = "dome-shell", .pid = 1 };
	try foldSmaps(arena.allocator(), body, &sample);

	try std.testing.expectEqual(@as(i64, 6500), sample.pss_kb);
	try std.testing.expectEqual(@as(i64, 5300), sample.kinds[@intFromEnum(Kind.heap)]);
	try std.testing.expectEqual(@as(i64, 1100), sample.kinds[@intFromEnum(Kind.js)]);
	try std.testing.expectEqual(@as(i64, 100), sample.kinds[@intFromEnum(Kind.code)]);
	try std.testing.expectEqualStrings("[heap]", sample.maps[0].name);
}

test "floorGrowth ignores a spike and catches a rising floor" {
	try std.testing.expectEqual(@as(i64, 0), floorGrowth(&.{ 140, 160, 145, 140 }));
	try std.testing.expectEqual(@as(i64, 30), floorGrowth(&.{ 100, 110, 130, 140 }));
	try std.testing.expectEqual(@as(i64, 0), floorGrowth(&.{100}));
}

test "shell memory separates shared buffers from anonymous allocations" {
	const memory = try parseMemory("VmRSS: 12000 kB\nRssAnon: 5000 kB\nRssShmem: 3000 kB\n");
	try std.testing.expectEqual(@as(i64, 12000), memory.rss_kb);
	try std.testing.expectEqual(@as(i64, 5000), memory.anon_kb);
	try std.testing.expectEqual(@as(i64, 3000), memory.shared_kb);
	try std.testing.expectError(error.MissingMemoryCounters, parseMemory("VmRSS: 1000 kB\n"));
}

test "only the service daemon is reported as yudaemond" {
	const io = std.testing.io;
	var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena_state.deinit();
	const pid: i32 = std.os.linux.getpid();
	try std.testing.expect(!mainDaemon(io, arena_state.allocator(), pid));
}

test "cgroup memory entries keep key value pairs" {
	const io = std.testing.io;
	var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena_state.deinit();
	const a = arena_state.allocator();
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	try tmp.dir.writeFile(io, .{ .sub_path = "events", .data = "low 0\nmax 12\noom_kill 3\n" });
	const path = try std.fmt.allocPrint(a, ".zig-cache/tmp/{s}/events", .{tmp.sub_path});
	const entries = try readEntries(io, a, path);
	try std.testing.expectEqual(@as(usize, 3), entries.len);
	try std.testing.expectEqualStrings("max", entries[1].key);
	try std.testing.expectEqual(@as(i64, 12), entryValue(entries, "max").?);
	try std.testing.expect(entryValue(entries, "missing") == null);
}

test "memory growth reports only increases and distinguishes missing smaps" {
	var start: Buckets = @splat(0);
	start[@intFromEnum(Kind.heap)] = 3000;
	var end: Buckets = @splat(0);
	end[@intFromEnum(Kind.heap)] = 2000;
	end[@intFromEnum(Kind.js)] = 400;
	try std.testing.expectEqual(Kind.js, largest(start, end).?.kind);
	try std.testing.expectEqual(@as(i64, 0), largest(start, start).?.kb);
	try std.testing.expect(largest(null, end) == null);
}

test "cpu uses measured intervals and subtracts the idle rate" {
	const start: Probe = .{ .ms = 100, .shell = 2, .daemon = 1 };
	const idle: Probe = .{ .ms = 1100, .shell = 6, .daemon = 4 };
	const open: Probe = .{ .ms = 3100, .shell = 30, .daemon = 6 };
	const delta = (try open.rate(idle)).delta(try idle.rate(start));
	try std.testing.expectEqual(@as(f64, 8), delta.shell);
	try std.testing.expectEqual(@as(f64, 6), delta.total());
	try std.testing.expect(delta.hypr == null);
	try std.testing.expectError(error.InvalidCpuSample, idle.rate(idle));
}
