const std = @import("std");
const json = @import("../lib/text/json.zig");
const proc = @import("../lib/sys/proc.zig");
const exec = @import("../lib/sys/exec.zig");
const sleep = @import("../lib/sys/sleep.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

const usage =
	\\usage: yudae mem [--json] [--seconds N] [--maps N] [name...]
	\\       yudae mem check [--profile host|vm] [--budget file] [--seconds N]
	\\       yudae mem leak [--profile host|vm] [--budget file]
	\\       yudae mem blame [--json] [--budget file]
	\\
;

const default_names = [_][]const u8{ "quickshell", "Hyprland", "yudaemond" };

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

const Sample = struct {
	name: []const u8,
	pid: i32,
	rss_kb: i64 = 0,
	anon_kb: i64 = 0,
	file_kb: i64 = 0,
	shmem_kb: i64 = 0,
	pss_kb: i64 = 0,
	kinds: [std.enums.values(Kind).len]i64 = @splat(0),
	threads: i64 = 0,
	ticks: i64 = 0,
	cpu: f64 = 0,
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
		if (!std.mem.startsWith(u8, line, "Pss:")) continue;

		var words = std.mem.tokenizeAny(u8, line[4..], " \t");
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
	std.mem.sort(Mapping, maps, {}, struct {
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

fn collect(io: Io, allocator: Allocator, names: []const []const u8, seconds: u64) ![]Sample {
	const before = try proc.listProcesses(io, allocator);
	if (seconds > 0) sleep.ms(seconds * 1000);
	const after = try proc.listProcesses(io, allocator);

	const self_pid = std.os.linux.getpid();
	var out: std.ArrayList(Sample) = .empty;
	for (after) |info| {
		if (info.pid == self_pid or !wanted(info.name(), names)) continue;

		var sample = measure(io, allocator, info);
		for (before) |old| {
			if (old.pid != info.pid or seconds == 0) continue;
			sample.cpu = @as(f64, @floatFromInt(info.ticks - old.ticks)) / @as(f64, @floatFromInt(seconds));
		}
		try out.append(allocator, sample);
	}

	return out.toOwnedSlice(allocator);
}

fn mb(kb: i64) f64 {
	return @as(f64, @floatFromInt(kb)) / 1024.0;
}

fn writeJson(w: *Io.Writer, samples: []const Sample, maps: usize) !void {
	try w.writeAll("[");
	for (samples, 0..) |sample, index| {
		if (index > 0) try w.writeAll(",");
		try w.print("{{\"name\":\"{s}\",\"pid\":{d},\"rssKb\":{d},\"anonKb\":{d},\"fileKb\":{d},\"shmemKb\":{d},\"pssKb\":{d},\"threads\":{d},\"cpu\":{d:.2},\"smaps\":{s}", .{ sample.name, sample.pid, sample.rss_kb, sample.anon_kb, sample.file_kb, sample.shmem_kb, sample.pss_kb, sample.threads, sample.cpu, if (sample.smaps) "true" else "false" });
		try w.writeAll(",\"pssKbBy\":{");
		for (std.enums.values(Kind), 0..) |kind, at| {
			if (at > 0) try w.writeAll(",");
			try w.print("\"{s}\":{d}", .{ @tagName(kind), sample.kinds[@intFromEnum(kind)] });
		}
		try w.writeAll("},\"maps\":[");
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

fn writeTable(w: *Io.Writer, samples: []const Sample, maps: usize) !void {
	try w.writeAll("process        pid      rss    anon     pss |   heap     js    gpu driver    shm  files   code | thr   cpu%\n");
	var total_rss: i64 = 0;
	var total_pss: i64 = 0;
	for (samples) |s| {
		total_rss += s.rss_kb;
		total_pss += s.pss_kb;
		try w.print("{s:<12} {d:>6} {d:>7.1} {d:>7.1} {d:>7.1} |", .{ s.name, @as(u32, @intCast(s.pid)), mb(s.rss_kb), mb(s.anon_kb), mb(s.pss_kb) });
		for (s.kinds) |kb| try w.print(" {d:>6.1}", .{mb(kb)});
		try w.print(" | {d:>3} {d:>6.1}{s}\n", .{ @as(u64, @intCast(s.threads)), s.cpu, if (s.smaps) "" else "  (smaps denied: rss only)" });
	}
	try w.print("{s:<12} {s:>6} {d:>7.1} {s:>7} {d:>7.1}   MB\n", .{ "total", "", mb(total_rss), "", mb(total_pss) });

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
		} else if (options.verb.len == 0 and options.names.items.len == 0 and (std.mem.eql(u8, arg, "check") or std.mem.eql(u8, arg, "leak") or std.mem.eql(u8, arg, "blame"))) {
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

	const path = if (options.budget.len > 0) options.budget else try std.fmt.allocPrint(allocator, "{s}/bench/mem.json", .{proc.repo(io, allocator)});
	const body = proc.readFile(io, allocator, path) catch {
		std.debug.print("mem: no budget at {s}\n", .{path});
		std.process.exit(2);
	};
	const budget = (try json.parse(allocator, body)).value;
	const spec = json.field(budget, "leak") orelse json.Value{ .null = {} };
	if (std.mem.eql(u8, options.verb, "blame")) return blame(io, allocator, w, spec, options.as_json);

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
	const shell = shellPath(io, allocator) orelse {
		try w.writeAll("FAIL leak: no quickshell running\n");
		return false;
	};
	const warmup: usize = @intCast(@max(1, json.integer(json.field(spec, "warmup"))));
	const rounds: usize = @intCast(@max(2, json.integer(json.field(spec, "rounds"))));
	const settle: u64 = @intCast(@max(500, json.integer(json.field(spec, "settleMs"))));
	const surfaces = json.listAt(spec, "surfaces");
	const step: u64 = @intCast(@max(100, json.integer(json.field(spec, "stepMs"))));

	for (0..warmup) |_| cycle(io, allocator, shell, surfaces, step);
	sleep.ms(settle);

	const values = try allocator.alloc(i64, rounds);
	for (0..rounds) |round| {
		cycle(io, allocator, shell, surfaces, step);
		sleep.ms(settle);
		values[round] = shellAnon(io, allocator);
		try w.print("leak round {d}: quickshell anon {d:.1}MB\n", .{ round + 1, mb(values[round]) });
	}
	const growth = floorGrowth(values);
	try w.print("leak floor: first half {d:.1}MB, second half {d:.1}MB\n", .{ mb(std.mem.min(i64, values[0 .. (rounds + 1) / 2])), mb(std.mem.min(i64, values[(rounds + 1) / 2 ..])) });
	sleep.ms(settle * 4);

	return gate(w, "quickshell", "growth", mb(growth), json.number(json.field(spec, "growthMb")));
}

pub fn floorGrowth(values: []const i64) i64 {
	if (values.len < 2) return 0;
	const half = (values.len + 1) / 2;
	return std.mem.min(i64, values[half..]) - std.mem.min(i64, values[0..half]);
}

const Blame = struct {
	surface: []const u8,
	open_kb: i64,
	kept_kb: i64,
	shell_cpu: f64,
	hypr_cpu: f64,
	daemon_cpu: f64,
};

const Probe = struct { anon_kb: i64 = 0, shell: i64 = 0, hypr: i64 = 0, daemon: i64 = 0 };

fn probe(io: Io, allocator: Allocator) Probe {
	var out: Probe = .{};
	const list = proc.listProcesses(io, allocator) catch return out;
	const self_pid = std.os.linux.getpid();
	for (list) |info| {
		if (info.pid == self_pid) continue;
		if (std.mem.eql(u8, info.name(), "quickshell")) out.shell += info.ticks;
		if (std.mem.eql(u8, info.name(), "Hyprland")) out.hypr += info.ticks;
		if (std.mem.eql(u8, info.name(), "yudaemond")) out.daemon += info.ticks;
	}
	out.anon_kb = shellAnon(io, allocator);
	return out;
}

fn blame(io: Io, allocator: Allocator, w: *Io.Writer, spec: json.Value, as_json: bool) !void {
	const shell = shellPath(io, allocator) orelse {
		std.debug.print("mem blame: no quickshell running\n", .{});
		std.process.exit(2);
	};
	const settle: u64 = @intCast(@max(500, json.integer(json.field(spec, "settleMs"))));
	const hold: u64 = @intCast(@max(500, 3 * json.integer(json.field(spec, "stepMs"))));
	const seconds = @as(f64, @floatFromInt(hold)) / 1000.0;

	var rows: std.ArrayList(Blame) = .empty;
	for (json.listAt(spec, "surfaces")) |entry| {
		const surface = json.text(entry);
		sleep.ms(settle);
		const before = probe(io, allocator);
		call(io, allocator, shell, surface);
		sleep.ms(hold);
		const open = probe(io, allocator);
		call(io, allocator, shell, "killPopups");
		sleep.ms(settle);
		const after = probe(io, allocator);

		try rows.append(allocator, .{
			.surface = surface,
			.open_kb = open.anon_kb - before.anon_kb,
			.kept_kb = after.anon_kb - before.anon_kb,
			.shell_cpu = @as(f64, @floatFromInt(open.shell - before.shell)) / seconds,
			.hypr_cpu = @as(f64, @floatFromInt(open.hypr - before.hypr)) / seconds,
			.daemon_cpu = @as(f64, @floatFromInt(open.daemon - before.daemon)) / seconds,
		});
	}

	std.mem.sort(Blame, rows.items, {}, struct {
		fn more(_: void, a: Blame, b: Blame) bool {
			return a.open_kb > b.open_kb;
		}
	}.more);

	if (as_json) {
		try w.writeAll("[");
		for (rows.items, 0..) |row, index| {
			if (index > 0) try w.writeAll(",");
			try w.print("{{\"surface\":\"{s}\",\"openKb\":{d},\"keptKb\":{d},\"shellCpu\":{d:.1},\"hyprCpu\":{d:.1},\"daemonCpu\":{d:.1}}}", .{ row.surface, row.open_kb, row.kept_kb, row.shell_cpu, row.hypr_cpu, row.daemon_cpu });
		}
		try w.writeAll("]\n");
		return;
	}

	try w.print("surface         open MB  kept MB | cpu% while open over {d:.1}s: quickshell Hyprland yudaemond\n", .{seconds});
	for (rows.items) |row| {
		try w.print("{s:<14} {d:>8.1} {d:>8.1} | {d:>39.1} {d:>8.1} {d:>9.1}\n", .{ row.surface, mb(row.open_kb), mb(row.kept_kb), row.shell_cpu, row.hypr_cpu, row.daemon_cpu });
	}
}

fn cycle(io: Io, allocator: Allocator, shell: []const u8, surfaces: []const json.Value, step: u64) void {
	for (surfaces) |surface| {
		call(io, allocator, shell, json.text(surface));
		sleep.ms(step);
		call(io, allocator, shell, "killPopups");
		sleep.ms(step);
	}
}

fn call(io: Io, allocator: Allocator, shell: []const u8, function: []const u8) void {
	const result = exec.run(io, allocator, &.{ "timeout", "10", "qs", "ipc", "-p", shell, "call", "shell", function }) catch return;
	result.deinit(allocator);
}

fn shellPid(io: Io, allocator: Allocator) ?i32 {
	const list = proc.listProcesses(io, allocator) catch return null;
	for (list) |info| if (std.mem.eql(u8, info.name(), "quickshell")) return info.pid;
	return null;
}

fn shellAnon(io: Io, allocator: Allocator) i64 {
	const pid = shellPid(io, allocator) orelse return 0;
	const status = proc.readFile(io, allocator, std.fmt.allocPrint(allocator, "/proc/{d}/status", .{pid}) catch return 0) catch return 0;
	return field(status, "RssAnon");
}

fn shellPath(io: Io, allocator: Allocator) ?[]const u8 {
	const pid = shellPid(io, allocator) orelse return null;
	const cmdline = proc.readFile(io, allocator, std.fmt.allocPrint(allocator, "/proc/{d}/cmdline", .{pid}) catch return null) catch return null;
	var parts = std.mem.splitScalar(u8, cmdline, 0);
	while (parts.next()) |part| {
		if (std.mem.eql(u8, part, "-p")) return parts.next();
	}
	return null;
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
		\\55d0c0000000-55d0c0021000 r--p 00000000 00:1f 123   /usr/bin/quickshell
		\\Size:                132 kB
		\\Rss:                 120 kB
		\\Pss:                 100 kB
		\\55d0c2000000-55d0c4000000 rw-p 00000000 00:00 0     [heap]
		\\Pss:                5000 kB
		\\7f0000000000-7f0000100000 rw-p 00000000 00:00 0 
		\\Pss:                 300 kB
		\\7f0000200000-7f0000300000 rw-s 00000000 00:01 9     /memfd:JSGCHeap:QtQml (deleted)
		\\Pss:                 700 kB
		\\SwapPss:               0 kB
	;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	var sample: Sample = .{ .name = "quickshell", .pid = 1 };
	try foldSmaps(arena.allocator(), body, &sample);

	try std.testing.expectEqual(@as(i64, 6100), sample.pss_kb);
	try std.testing.expectEqual(@as(i64, 5300), sample.kinds[@intFromEnum(Kind.heap)]);
	try std.testing.expectEqual(@as(i64, 700), sample.kinds[@intFromEnum(Kind.js)]);
	try std.testing.expectEqual(@as(i64, 100), sample.kinds[@intFromEnum(Kind.code)]);
	try std.testing.expectEqualStrings("[heap]", sample.maps[0].name);
}

test "floorGrowth ignores a spike and catches a rising floor" {
	try std.testing.expectEqual(@as(i64, 0), floorGrowth(&.{ 140, 160, 145, 140 }));
	try std.testing.expectEqual(@as(i64, 30), floorGrowth(&.{ 100, 110, 130, 140 }));
	try std.testing.expectEqual(@as(i64, 0), floorGrowth(&.{100}));
}
