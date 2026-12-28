const std = @import("std");
const iconsmod = @import("../../lib/desktop/icons.zig");
const setStr = @import("../../lib/text/str.zig").setStr;
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const color = @import("../../lib/text/color.zig");
const Settings = @import("../../services/settings.zig").Settings;
const proc = @import("../../lib/sys/proc.zig");
const inhibit = @import("../../lib/sys/inhibit.zig");
const looper = @import("../../services/loop.zig");
const resources = @import("resources.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const span = @import("../../lib/text/span.zig");
const kbText = @import("../../lib/text/fmt.zig").kbText;

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const max_cores = 64;
const graph_len = 60;
pub const max_top = 48;

fn sanitize(name: []const u8) []const u8 {
	for (name) |byte| {
		if (!std.ascii.isAlphanumeric(byte) and byte != '_' and byte != '-') return "";
	}

	return name;
}

const Core = struct { pct: f64 = 0 };

const Process = struct {
	pid: i32 = 0,
	comm: [16]u8 = @splat(0),
	comm_len: usize = 0,
	cpu: f64 = 0,
	rss_kb: i64 = 0,

	fn name(self: *const Process) []const u8 {
		return self.comm[0..self.comm_len];
	}
};

pub const TopOut = struct {
	pid: i32,
	name: [16]u8 = undefined,
	name_len: usize = 0,
	cpu: f64,
	rss_kb: i64 = 0,

	pub fn getName(self: *const TopOut) []const u8 {
		return self.name[0..self.name_len];
	}
};

const ProcessOut = struct {
	pid: i32,
	name: []const u8,
	cmd: []const u8,
	value: f64,
	valueText: []const u8,
	color: []const u8 = "",
	picture: []const u8 = "",
};

const LineOut = struct { label: []const u8, text: []const u8 };

const PartOut = struct { kind: []const u8, share: f64 };

const CpuOut = struct {
	pct: f64,
	user: f64,
	system: f64,
	idle: f64,
	color: []const u8,
	ink: []const u8,
	coreInk: [][]const u8,
	cores: []f64,
	graph: []f64,
	model: []const u8,
	spec: []const u8,
	threads: i64,
	coreCount: i64,
	mhz: f64,
	cache: f64,
	lines: []const LineOut,
};

const MemoryOut = struct {
	color: []const u8,
	ink: []const u8,
	total: i64,
	used: i64,
	available: i64,
	cached: i64,
	buffers: i64,
	swapTotal: i64,
	swapUsed: i64,
	pool: i64,
	committed: i64,
	ramFree: i64,
	swapFree: i64,
	free: i64,
	pct: f64,
	totalText: []const u8,
	usedText: []const u8,
	availableText: []const u8,
	cachedText: []const u8,
	buffersText: []const u8,
	swapTotalText: []const u8,
	swapUsedText: []const u8,
	poolText: []const u8,
	committedText: []const u8,
	ramFreeText: []const u8,
	swapFreeText: []const u8,
	freeText: []const u8,
	title: []const u8,
	lines: []const LineOut,
	parts: []const PartOut,
};

const BatteryOut = struct {
	color: []const u8,
	present: bool,
	pct: f64,
	charging: bool,
	state: []const u8,
	watts: f64,
};

const AwakeMode = enum { off, auto, on };

const AwakeOut = struct {
	mode: AwakeMode,
	held: bool,
	agents: bool,
	want: bool,
};

const Out = struct {
	governor: []const u8,
	governors: [][]const u8,
	cpu: CpuOut,
	memory: MemoryOut,
	battery: BatteryOut,
	awake: AwakeOut,
	processes: []ProcessOut,
	byCpu: []ProcessOut,
	byMem: []ProcessOut,
};


const Palette = struct {
	foreground: color.Rgb = .{ 0xff, 0xff, 0xff },
	cpu_idle: color.Rgb = .{ 0x2f, 0x2f, 0x2f },

	fn load(io: Io, allocator: Allocator) Palette {
		var palette: Palette = .{};

		const cfg = Settings.load(io, allocator) orelse return palette;
		defer cfg.deinit();

		palette.foreground = cfg.ink("foreground", palette.foreground);
		palette.cpu_idle = cfg.ink("cpuIdle", palette.cpu_idle);

		return palette;
	}
};

fn inkText(arena: Allocator, rgb: color.Rgb) ![]const u8 {
	var buffer: [7]u8 = undefined;

	return arena.dupe(u8, color.hex(&buffer, rgb));
}

pub const Probe = struct {
	ctx: *anyopaque,
	run: *const fn (ctx: *anyopaque) bool,
};

pub const Notify = hubmod.Notify;

pub const System = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	working: ?Probe = null,
	notifications: ?Notify = null,
	beats: usize = 0,
	mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	cpu_pct: f64 = 0,
	cpu_user: f64 = 0,
	cpu_system: f64 = 0,
	cpu_idle: f64 = 0,
	cpu_graph: [graph_len]f64 = @splat(0),
	cpu_graph_count: usize = 0,
	cpu_graph_at: usize = 0,
	cores: [max_cores]f64 = @splat(0),
	core_count: usize = 0,
	mem_total: i64 = 0,
	mem_used: i64 = 0,
	mem_free: i64 = 0,
	mem_pct: f64 = 0,
	battery_present: bool = false,
	battery_pct: f64 = 0,
	battery_charging: bool = false,
	battery_state: []u8 = &.{},
	battery_watts: f64 = 0,
	mem_available: i64 = 0,
	mem_cached: i64 = 0,
	mem_buffers: i64 = 0,
	swap_total: i64 = 0,
	swap_used: i64 = 0,
	mem_pool: i64 = 0,
	mem_committed: i64 = 0,
	governors: []u8 = &.{},
	governor: []u8 = &.{},
	top: [max_top]Process = @splat(.{}),
	top_count: usize = 0,
	all: std.ArrayListUnmanaged(Process) = .empty,
	mem_top: [max_top]Process = @splat(.{}),
	mem_count: usize = 0,
	previous: std.AutoHashMapUnmanaged(i32, i64) = .empty,
	last_cpu: [max_cores + 1][4]i64 = undefined,
	last_cpu_count: usize = 0,
	last_proc_at: i64 = 0,
	cpu_model: []u8 = &.{},
	resolver: ?*iconsmod.Icons = null,
	pictures: [64]struct { pid: i32, path: []const u8 } = @splat(.{ .pid = 0, .path = "" }),
	picture_at: usize = 0,
	cpu_spec: []u8 = &.{},
	cpu_cores: i64 = 0,
	cpu_threads: i64 = 0,
	cpu_mhz: f64 = 0,
	cpu_cache: f64 = 0,
	palette: Palette = .{},
	awake_mode: AwakeMode = .auto,
	awake_held: bool = false,
	awake_agents: bool = false,
	awake_want: bool = false,
	awake_fd: c_int = -1,
	awake_retry_at: i64 = 0,
	awake_until: i64 = 0,
	resources: resources.Resources = .{},

	/// The picture of the app a process belongs to, looked up once per process.
	fn pictureOf(self: *System, pid: i32) []const u8 {
		const resolver = self.resolver orelse return "";
		for (self.pictures) |known| if (known.pid == pid) return known.path;
		const path = resolver.lookupPid(pid).path;
		self.pictures[self.picture_at] = .{ .pid = pid, .path = path };
		self.picture_at = (self.picture_at + 1) % self.pictures.len;
		return path;
	}

	pub fn create(allocator: Allocator, io: Io, hub: *Hub, working: ?Probe) !*System {
		const self = try allocator.create(System);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.working = working,
			.scratch = std.heap.ArenaAllocator.init(allocator),
		};

		return self;
	}

	pub const calls = [_]catalog.Call(System){
		.{ .spec = .{ .name = "resources", .summary = "Why the computer is slow or hot: processor, memory, graphics card, disk and network now, and the apps that use the most. An app's cpu is a percentage of all cores together: on 4 cores, 25 is one core completely busy", .args = &.{ catalog.opt(catalog.e("sort", std.meta.fieldNames(resources.Sort))), catalog.opt(catalog.s("query")), catalog.opt(catalog.i("open")), catalog.opt(catalog.b("graphs")) }, .safety = .safe, .reads = true }, .run = callResources },
		.{ .spec = .{ .name = "end", .summary = "End one process, politely or by force", .args = &.{ catalog.i("pid"), catalog.i("started"), catalog.opt(catalog.b("force")) }, .safety = .confirm, .hidden = true }, .run = callEnd },
	};

	fn callResources(self: *System, args: json.Value, allocator: Allocator) anyerror![]u8 {
		return self.resources.look(self.io, allocator, .{
			.sort = std.meta.stringToEnum(resources.Sort, json.textAt(args, "sort")) orelse .cpu,
			.query = json.textAt(args, "query"),
			.graphs = json.flag(args, "graphs"),
			.open = @intCast(std.math.clamp(json.integer(json.field(args, "open")), 0, std.math.maxInt(i32))),
		});
	}

	fn callEnd(_: *System, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const pid = std.math.cast(i32, json.integer(json.field(args, "pid"))) orelse return error.NoSuchProcess;
		return resources.end(allocator, pid, json.integer(json.field(args, "started")), json.flag(args, "force"));
	}

	pub const commands = [_]catalog.Command(System){
		.{ .spec = .{ .name = "logout", .summary = "End the current session", .args = &.{catalog.b("logout")}, .safety = .confirm }, .run = cmdLogout },
		.{ .spec = .{ .name = "keepAwake", .summary = "Set the awake inhibition mode", .args = &.{catalog.e("keepAwake", &.{ "off", "auto", "on" })}, .safety = .safe }, .run = cmdKeepAwake },
		.{ .spec = .{ .name = "caffeine", .summary = "Toggle or extend caffeine", .args = &.{catalog.s("caffeine")}, .safety = .safe }, .run = cmdCaffeine },
		.{ .spec = .{ .name = "governor", .summary = "Set the CPU frequency governor", .args = &.{catalog.s("governor")}, .safety = .confirm }, .run = cmdGovernor },
	};

	pub fn provider(self: *System) hubmod.Provider {
		return hubmod.Provider.of(System, "system", self);
	}

	fn cmdLogout(self: *System, value: json.Value) void {
		if (json.flag(value, "logout")) self.logout();
	}

	fn cmdKeepAwake(self: *System, value: json.Value) void {
		const awake = json.textAt(value, "keepAwake");
		if (awake.len > 0) self.setKeepAwake(awake);
	}

	fn cmdCaffeine(self: *System, value: json.Value) void {
		if (json.field(value, "caffeine") != null) self.caffeine(json.textAt(value, "caffeine"));
	}

	fn cmdGovernor(self: *System, value: json.Value) void {
		const governor = json.textAt(value, "governor");
		if (governor.len > 0) self.setGovernor(governor);
	}


	pub fn allRows(self: *System, arena: Allocator) ![]TopOut {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const out = try arena.alloc(TopOut, self.all.items.len);

		for (self.all.items, 0..) |*entry, index| {
			out[index] = .{ .pid = entry.pid, .name = entry.comm, .name_len = entry.comm_len, .cpu = entry.cpu, .rss_kb = entry.rss_kb };
		}

		return out;
	}

	pub fn start(self: *System) !void {
		self.palette = Palette.load(self.io, self.allocator);
		self.loadCpuInfo();
		self.sampleProcesses();

		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();
	}

	const CpuInfo = struct { model: []const u8 = "", cores: i64 = 0, threads: i64 = 0, mhz: f64 = 0, cache: f64 = 0 };

	fn parseCpuInfo(text: []const u8) CpuInfo {
		var info: CpuInfo = .{};

		var lines = std.mem.splitScalar(u8, text, '\n');
		while (lines.next()) |line| {
			const colon = std.mem.indexOfScalar(u8, line, ':') orelse continue;

			const key = std.mem.trim(u8, line[0..colon], " \t");
			const value = std.mem.trim(u8, line[colon + 1 ..], " \t\r");

			if (std.mem.eql(u8, key, "processor")) {
				info.threads += 1;
			} else if (std.mem.eql(u8, key, "model name") and info.model.len == 0) {
				info.model = value;
			} else if (std.mem.eql(u8, key, "cpu cores") and info.cores == 0) {
				info.cores = std.fmt.parseInt(i64, value, 10) catch 0;
			} else if (std.mem.eql(u8, key, "cpu MHz")) {
				info.mhz = @max(info.mhz, std.fmt.parseFloat(f64, value) catch 0);
			} else if (std.mem.eql(u8, key, "cache size") and info.cache == 0) {
				info.cache = leadingFloat(value);
			}
		}

		if (info.cores == 0) info.cores = info.threads;

		return info;
	}

	fn leadingFloat(text: []const u8) f64 {
		var end: usize = 0;

		while (end < text.len and (std.ascii.isDigit(text[end]) or text[end] == '.')) end += 1;

		return std.fmt.parseFloat(f64, text[0..end]) catch 0;
	}

	fn specLine(allocator: Allocator, info: CpuInfo) ![]u8 {
		var out: std.ArrayList(u8) = .empty;
		errdefer out.deinit(allocator);

		var buf: [64]u8 = undefined;

		if (info.threads > 0) try out.appendSlice(allocator, try std.fmt.bufPrint(&buf, "{d} threads", .{info.threads}));
		if (info.cores > 0 and info.cores != info.threads) try out.appendSlice(allocator, try std.fmt.bufPrint(&buf, "{s}{d} cores", .{if (out.items.len > 0) "  " else "", info.cores}));
		if (info.mhz > 0) try out.appendSlice(allocator, try std.fmt.bufPrint(&buf, "{s}{d:.1} GHz", .{if (out.items.len > 0) "  " else "", info.mhz / 1000}));
		if (info.cache > 0) {
			const part = if (info.cache >= 1024)
				try std.fmt.bufPrint(&buf, "{s}{d} MB", .{if (out.items.len > 0) "  " else "", @as(i64, @intFromFloat(@round(info.cache / 1024)))})
			else
				try std.fmt.bufPrint(&buf, "{s}{d} KB", .{if (out.items.len > 0) "  " else "", @as(i64, @intFromFloat(info.cache))});

			try out.appendSlice(allocator, part);
		}

		return out.toOwnedSlice(allocator);
	}

	fn loadCpuInfo(self: *System) void {
		const body = proc.readFile(self.io, self.allocator, "/proc/cpuinfo") catch return;
		defer self.allocator.free(body);

		const info = parseCpuInfo(body);
		const spec = specLine(self.allocator, info) catch return;
		defer self.allocator.free(spec);

		self.mutex.lockUncancelable(self.io);
		setStr(self.allocator, &self.cpu_model, info.model) catch {};
		setStr(self.allocator, &self.cpu_spec, spec) catch {};
		self.cpu_cores = info.cores;
		self.cpu_threads = info.threads;
		self.cpu_mhz = info.mhz;
		self.cpu_cache = info.cache;
		self.mutex.unlock(self.io);
	}

	fn loop(self: *System) void {
		self.sampleCpu();
		sleep.ms(150);
		self.sampleCpu();

		var runner = looper.Loop{ .interval_ms = 1850, .first_ms = 1850 };
		runner.run(System, self, beat);
	}

	fn beat(self: *System) looper.Next {
		self.beats += 1;

		self.sampleCpu();
		self.sampleMemory();
		self.sampleBattery();
		self.sampleGovernors();
		self.syncAwake();

		if (self.beats % 3 == 0) self.sampleProcesses();

		self.hub.publish();
		return .ok;
	}

	fn sampleCpu(self: *System) void {
		var buffer: [16384]u8 = undefined;
		var file = std.Io.Dir.cwd().openFile(self.io, "/proc/stat", .{}) catch return;
		defer file.close(self.io);

		var reader = file.reader(self.io, &buffer);
		var list: std.ArrayList(u8) = .empty;
		defer list.deinit(self.allocator);

		var chunk: [4096]u8 = undefined;
		while (true) {
			const count = reader.interface.readSliceShort(&chunk) catch break;
			if (count == 0) break;
			list.appendSlice(self.allocator, chunk[0..count]) catch break;
		}

		var now: [max_cores + 1][4]i64 = undefined;
		var count_cores: usize = 0;

		var lines = std.mem.splitScalar(u8, list.items, '\n');
		while (lines.next()) |line| {
			if (!std.mem.startsWith(u8, line, "cpu")) continue;
			if (count_cores >= max_cores + 1) break;

			var fields = std.mem.tokenizeAny(u8, line, " \t");
			_ = fields.next() orelse continue;

			now[count_cores] = .{ 0, 0, 0, 0 };
			var field: usize = 0;
			while (fields.next()) |value| : (field += 1) {
				if (field >= 4) break;
				now[count_cores][field] = std.fmt.parseInt(i64, value, 10) catch 0;
			}

			count_cores += 1;
		}

		if (count_cores == 0) return;

		self.mutex.lockUncancelable(self.io);
		var total_pct: f64 = 0;

		if (count_cores == self.last_cpu_count) {
			total_pct = percentOf(self.last_cpu[0], now[0]) * 100;

			const split = splitOf(self.last_cpu[0], now[0]);
			self.cpu_user = split.user;
			self.cpu_system = split.system;
			self.cpu_idle = split.idle;

			self.cpu_graph[self.cpu_graph_at] = total_pct;
			self.cpu_graph_at = (self.cpu_graph_at + 1) % graph_len;
			if (self.cpu_graph_count < graph_len) self.cpu_graph_count += 1;

			var core: usize = 1;
			while (core < count_cores) : (core += 1) {
				self.cores[core - 1] = percentOf(self.last_cpu[core], now[core]) * 100;
			}

			self.core_count = count_cores - 1;
		}

		self.cpu_pct = total_pct;
		self.last_cpu = now;
		self.last_cpu_count = count_cores;
		self.mutex.unlock(self.io);
	}

	const Split = struct { user: f64 = 0, system: f64 = 0, idle: f64 = 0 };

	fn splitOf(before: [4]i64, after: [4]i64) Split {
		const total = (after[0] + after[1] + after[2] + after[3]) - (before[0] + before[1] + before[2] + before[3]);
		if (total <= 0) return .{};

		const scale = 100.0 / @as(f64, @floatFromInt(total));

		return .{
			.user = @as(f64, @floatFromInt((after[0] - before[0]) + (after[1] - before[1]))) * scale,
			.system = @as(f64, @floatFromInt(after[2] - before[2])) * scale,
			.idle = @as(f64, @floatFromInt(after[3] - before[3])) * scale,
		};
	}

	pub fn percentOf(before: [4]i64, after: [4]i64) f64 {
		const idle_before = before[3];
		const idle_after = after[3];
		const total_before = before[0] + before[1] + before[2] + before[3];
		const total_after = after[0] + after[1] + after[2] + after[3];

		const total = total_after - total_before;
		if (total <= 0) return 0;

		return 1.0 - @as(f64, @floatFromInt(idle_after - idle_before)) / @as(f64, @floatFromInt(total));
	}

	fn sampleMemory(self: *System) void {
		const body = proc.readFile(self.io, self.allocator, "/proc/meminfo") catch return;
		defer self.allocator.free(body);

		var total: i64 = 0;
		var available: i64 = 0;
		var free_mem: i64 = 0;
		var cached: i64 = 0;
		var buffers: i64 = 0;
		var swap_total: i64 = 0;
		var swap_free: i64 = 0;

		var lines = std.mem.splitScalar(u8, body, '\n');
		while (lines.next()) |line| {
			if (std.mem.startsWith(u8, line, "MemTotal:")) total = memValue(line);
			if (std.mem.startsWith(u8, line, "MemAvailable:")) available = memValue(line);
			if (std.mem.startsWith(u8, line, "MemFree:")) free_mem = memValue(line);
			if (std.mem.startsWith(u8, line, "Cached:")) cached = memValue(line);
			if (std.mem.startsWith(u8, line, "Buffers:")) buffers = memValue(line);
			if (std.mem.startsWith(u8, line, "SwapTotal:")) swap_total = memValue(line);
			if (std.mem.startsWith(u8, line, "SwapFree:")) swap_free = memValue(line);
		}

		if (total <= 0) return;

		self.mutex.lockUncancelable(self.io);
		self.mem_total = total;
		self.mem_free = free_mem;
		self.mem_available = available;
		self.mem_used = total - available;
		const swap_used = @max(0, swap_total - swap_free);
		const pool = total + swap_total;
		const committed = self.mem_used + swap_used;

		self.mem_cached = cached;
		self.mem_buffers = buffers;
		self.swap_total = swap_total;
		self.swap_used = swap_used;
		self.mem_pool = pool;
		self.mem_committed = committed;
		self.mem_pct = if (pool > 0) 100.0 * @as(f64, @floatFromInt(committed)) / @as(f64, @floatFromInt(pool)) else 0;
		self.mutex.unlock(self.io);
	}

	fn memValue(line: []const u8) i64 {
		const colon = std.mem.indexOfScalar(u8, line, ':') orelse return 0;
		var fields = std.mem.tokenizeAny(u8, line[colon + 1 ..], " \t");

		return std.fmt.parseInt(i64, fields.next() orelse "0", 10) catch 0;
	}

	fn sampleBattery(self: *System) void {
		const body = proc.readFile(self.io, self.allocator, "/sys/class/power_supply/BAT0/uevent") catch return;
		defer self.allocator.free(body);

		var present = false;
		var pct: f64 = 0;
		var state: []const u8 = "";

		var lines = std.mem.splitScalar(u8, body, '\n');
		while (lines.next()) |line| {
			if (std.mem.startsWith(u8, line, "POWER_SUPPLY_CAPACITY=")) {
				pct = std.fmt.parseFloat(f64, line["POWER_SUPPLY_CAPACITY=".len..]) catch 0;
				present = true;
			}

			if (std.mem.startsWith(u8, line, "POWER_SUPPLY_STATUS=")) {
				state = std.mem.trim(u8, line["POWER_SUPPLY_STATUS=".len..], " \r");
			}
		}

		self.mutex.lockUncancelable(self.io);
		self.battery_present = present;
		self.battery_pct = pct;
		self.battery_charging = std.mem.eql(u8, state, "Charging");
		setStr(self.allocator, &self.battery_state, state) catch {};
		self.battery_watts = batteryWatts(body);
		self.mutex.unlock(self.io);
	}

	pub fn sampleProcesses(self: *System) void {
		const list = proc.listProcesses(self.io, self.allocator) catch return;
		defer self.allocator.free(list);
		const now = std.Io.Clock.real.now(self.io).toMilliseconds();
		const first = self.last_proc_at == 0;
		const seconds = if (!first and now > self.last_proc_at)
			@as(f64, @floatFromInt(now - self.last_proc_at)) / 1000.0
		else
			0;
		self.last_proc_at = now;

		var next: std.AutoHashMapUnmanaged(i32, i64) = .empty;
		var top: [max_top]Process = @splat(.{});
		var top_count: usize = 0;
		var mem_top: [max_top]Process = @splat(.{});
		var mem_count: usize = 0;
		var all: std.ArrayListUnmanaged(Process) = .empty;

		for (list) |*entry| {
			const before = self.previous.get(entry.pid) orelse entry.ticks;
			const delta = entry.ticks - before;

			next.put(self.allocator, entry.pid, entry.ticks) catch continue;

			const candidate = Process{
				.pid = entry.pid,
				.comm = entry.comm,
				.comm_len = entry.comm_len,
				.cpu = if (delta > 0) cpuPercent(delta, seconds) else 0,
				.rss_kb = entry.rss_kb,
			};

			all.append(self.allocator, candidate) catch {};

			insertTopByMem(&mem_top, &mem_count, candidate);

			if (delta <= 0 and !first) continue;

			insertTop(&top, &top_count, candidate);
		}

		self.previous.deinit(self.allocator);
		self.previous = next;

		self.mutex.lockUncancelable(self.io);
		var previous_all = self.all;
		self.all = all;
		self.top = top;
		self.top_count = top_count;
		self.mem_top = mem_top;
		self.mem_count = mem_count;
		self.mutex.unlock(self.io);

		previous_all.deinit(self.allocator);
	}

	fn insertTopByMem(list: *[max_top]Process, count: *usize, candidate: Process) void {
		var at: usize = 0;

		while (at < count.* and list[at].rss_kb >= candidate.rss_kb) : (at += 1) {}

		if (at >= max_top) return;

		const limit = @min(count.*, max_top - 1);
		var index = limit;
		while (index > at) : (index -= 1) list[index] = list[index - 1];

		list[at] = candidate;
		if (count.* < max_top) count.* += 1;
	}

	fn insertTop(list: *[max_top]Process, count: *usize, candidate: Process) void {
		var at: usize = 0;

		while (at < count.* and list[at].cpu >= candidate.cpu) : (at += 1) {}

		if (at >= max_top) return;

		const limit = @min(count.*, max_top - 1);
		var index = limit;
		while (index > at) : (index -= 1) list[index] = list[index - 1];

		list[at] = candidate;
		if (count.* < max_top) count.* += 1;
	}

	pub fn logout(self: *System) void {
		const exec = @import("../../lib/sys/exec.zig");
		const hypr = @import("../../lib/desktop/hypr.zig");

		if (exec.run(self.io, self.allocator, &.{ "systemctl", "start", "greetd" })) |result| {
			result.deinit(self.allocator);
		} else |_| {}

		if (hypr.request(self.io, self.allocator, "dispatch hl.dsp.exit()")) |out| {
			self.allocator.free(out);
			return;
		} else |_| {}

		const session = proc.env(self.io, self.allocator, "XDG_SESSION_ID") orelse "";
		const user = proc.env(self.io, self.allocator, "USER") orelse "";

		if (session.len > 0) {
			if (exec.run(self.io, self.allocator, &.{ "loginctl", "terminate-session", session })) |result| result.deinit(self.allocator) else |_| {}
		} else if (user.len > 0) {
			if (exec.run(self.io, self.allocator, &.{ "loginctl", "terminate-user", user })) |result| result.deinit(self.allocator) else |_| {}
		}
	}

	pub fn setGovernor(self: *System, name: []const u8) void {
		const clean = sanitize(name);
		if (clean.len == 0) return;
		const copy = self.allocator.dupe(u8, clean) catch return;
		const thread = std.Thread.spawn(.{}, governorThread, .{ self, copy }) catch {
			self.allocator.free(copy);
			return;
		};
		thread.detach();
	}

	fn governorThread(self: *System, name: []u8) void {
		defer self.allocator.free(name);
		const exec = @import("../../lib/sys/exec.zig");
		const result = exec.run(self.io, self.allocator, &governorCommand(name)) catch return;
		defer result.deinit(self.allocator);
		const cancelled = 126;
		if (result.code != 0 and result.code != cancelled) if (self.notifications) |notes| notes.run(notes.ctx, "Power", "Power mode not changed", "Permission was not given.", 6000);
		self.sampleGovernors();
		self.hub.publish();
	}

	fn governorCommand(name: []const u8) [6][]const u8 {
		return .{ "pkexec", "sh", "-c", "for f in /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor; do echo \"$1\" > \"$f\" || exit 1; done", "sh", name };
	}

	pub fn attachNotifications(self: *System, notes: Notify) void {
		self.notifications = notes;
	}

	pub fn setKeepAwake(self: *System, mode: []const u8) void {
		const next = std.meta.stringToEnum(AwakeMode, mode) orelse return;

		self.mutex.lockUncancelable(self.io);
		const was_on = self.awake_mode == .on;
		self.awake_mode = next;
		self.awake_until = 0;
		self.mutex.unlock(self.io);

		if (!was_on and next == .on) self.notifyCaffeine("Caffeine on", "The screen will stay awake.");
		if (was_on and next != .on) self.notifyCaffeine("Caffeine off", "The screen may sleep again.");

		self.syncAwake();
		self.hub.publish();
	}

	pub fn awakeThunk(ctx: *anyopaque) bool {
		const self: *System = @ptrCast(@alignCast(ctx));
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		return self.awake_want;
	}

	pub fn awakeOn(self: *System) bool {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		return self.awake_mode == .on;
	}

	pub fn caffeine(self: *System, arg: []const u8) void {
		const text = std.mem.trim(u8, arg, " \t");

		if (text.len == 0 or std.ascii.eqlIgnoreCase(text, "toggle")) {
			self.setKeepAwake(if (self.awakeOn()) "off" else "on");
		} else if (std.ascii.eqlIgnoreCase(text, "on")) {
			self.setKeepAwake("on");
		} else if (std.ascii.eqlIgnoreCase(text, "off")) {
			self.setKeepAwake("off");
		} else if (span.parse(text)) |seconds| {
			self.keepAwakeFor(seconds);
		}
	}

	pub fn keepAwakeFor(self: *System, seconds: i64) void {
		if (seconds <= 0) return;

		const now = std.Io.Clock.real.now(self.io).toMilliseconds();

		self.mutex.lockUncancelable(self.io);
		self.awake_mode = .on;
		self.awake_until = now + seconds * 1000;
		self.mutex.unlock(self.io);

		var span_buffer: [64]u8 = undefined;
		var body_buffer: [96]u8 = undefined;
		const text = spanText(&span_buffer, seconds);
		const body = std.fmt.bufPrint(&body_buffer, "Staying awake for {s}.", .{text}) catch "Staying awake.";

		self.notifyCaffeine("Caffeine on", body);
		self.syncAwake();
		self.hub.publish();
	}

	fn notifyCaffeine(self: *System, summary: []const u8, body: []const u8) void {
		const notes = self.notifications orelse return;

		notes.run(notes.ctx, "Caffeine", summary, body, 4000);
		self.hub.publish();
	}

	fn syncAwake(self: *System) void {
		const now = std.Io.Clock.real.now(self.io).toMilliseconds();
		const working = if (self.working) |probe| probe.run(probe.ctx) else false;

		self.mutex.lockUncancelable(self.io);

		var ended = false;

		if (awakeExpired(now, self.awake_until)) {
			self.awake_until = 0;
			self.awake_mode = .off;
			ended = true;
		}

		const want = awakeWanted(self.awake_mode, working);
		const changed = want != self.awake_want or working != self.awake_agents;
		self.awake_want = want;
		self.awake_agents = working;

		if (want and !self.awake_held and now >= self.awake_retry_at) {
			self.awake_fd = inhibit.hold("an agent is working");
			if (self.awake_fd >= 0) self.awake_held = true else self.awake_retry_at = now + 30_000;
		} else if (!want and (self.awake_held or self.awake_fd >= 0)) {
			inhibit.release(self.awake_fd);
			self.awake_fd = -1;
			self.awake_held = false;
		}

		self.mutex.unlock(self.io);

		if (ended) self.notifyCaffeine("Caffeine off", "The timer ended.");
		if (changed) self.hub.publish();
	}

	fn sampleGovernors(self: *System) void {
		const available = proc.readFile(self.io, self.allocator, "/sys/devices/system/cpu/cpu0/cpufreq/scaling_available_governors") catch return;
		defer self.allocator.free(available);

		const current = proc.readFile(self.io, self.allocator, "/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor") catch return;
		defer self.allocator.free(current);

		self.mutex.lockUncancelable(self.io);
		setStr(self.allocator, &self.governors, std.mem.trim(u8, available, " \n\r\t")) catch {};
		setStr(self.allocator, &self.governor, std.mem.trim(u8, current, " \n\r\t")) catch {};
		self.mutex.unlock(self.io);
	}

	pub fn render(self: *System, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);
		const arena = self.scratch.allocator();

		var governor_list: std.ArrayListUnmanaged([]const u8) = .empty;
		var governor_it = std.mem.tokenizeAny(u8, self.governors, " \t\n");

		while (governor_it.next()) |name| try governor_list.append(arena, name);

		var cores: std.ArrayListUnmanaged(f64) = .empty;
		for (self.cores[0..self.core_count]) |core| try cores.append(arena, @round(core * 10) / 10);

		var core_ink: std.ArrayListUnmanaged([]const u8) = .empty;
		for (cores.items) |core| try core_ink.append(arena, try inkText(arena, color.mix(self.palette.cpu_idle, self.palette.foreground, core / 100)));

		var graph: std.ArrayListUnmanaged(f64) = .empty;
		const graph_start = if (self.cpu_graph_count < graph_len) 0 else self.cpu_graph_at;
		for (0..self.cpu_graph_count) |index| {
			const at = (graph_start + index) % graph_len;
			try graph.append(arena, @round(self.cpu_graph[at] * 10) / 10);
		}

		var processes: std.ArrayListUnmanaged(ProcessOut) = .empty;
		for (self.top[0..self.top_count]) |*entry| {
			const load = @round(entry.cpu * 10) / 10;

			try processes.append(arena, .{
				.pid = entry.pid,
				.name = entry.name(),
				.cmd = entry.name(),
				.value = load,
				.valueText = try std.fmt.allocPrint(arena, "{d:.1}%", .{entry.cpu}),
				.picture = self.pictureOf(entry.pid),
				.color = try inkText(arena, self.palette.foreground),
			});
		}

		var by_mem: std.ArrayListUnmanaged(ProcessOut) = .empty;
		for (self.mem_top[0..self.mem_count]) |*entry| {
			try by_mem.append(arena, .{
				.pid = entry.pid,
				.name = entry.name(),
				.cmd = entry.name(),
				.value = @floatFromInt(entry.rss_kb),
				.valueText = try kbText(arena, entry.rss_kb),
				.picture = self.pictureOf(entry.pid),
				.color = try inkText(arena, self.palette.foreground),
			});
		}

		const cpu_pct = @round(self.cpu_pct * 10) / 10;
		const memory_pct = @round(self.mem_pct * 10) / 10;

		const ram_free = @max(0, self.mem_total - self.mem_used - self.mem_cached - self.mem_buffers);
		const swap_free = @max(0, self.swap_total - self.swap_used);
		const pool_free = @max(0, self.mem_pool - self.mem_committed - self.mem_cached - self.mem_buffers);

		const cpu_lines = [_]LineOut{
			.{ .label = "system", .text = try std.fmt.allocPrint(arena, "{d:.2}%", .{self.cpu_system}) },
			.{ .label = "user", .text = try std.fmt.allocPrint(arena, "{d:.2}%", .{self.cpu_user}) },
			.{ .label = "idle", .text = try std.fmt.allocPrint(arena, "{d:.2}%", .{self.cpu_idle}) },
		};
		var memory_lines: std.ArrayListUnmanaged(LineOut) = .empty;
		try memory_lines.append(arena, .{ .label = "used", .text = try kbText(arena, self.mem_used) });
		try memory_lines.append(arena, .{ .label = "cached", .text = try kbText(arena, self.mem_cached) });
		if (self.swap_used > 0) try memory_lines.append(arena, .{ .label = "swap", .text = try std.fmt.allocPrint(arena, "{s} of {s}", .{ try kbText(arena, self.swap_used), try kbText(arena, self.swap_total) }) });
		try memory_lines.append(arena, .{ .label = "free", .text = try kbText(arena, pool_free) });

		const out = Out{
			.governor = self.governor,
			.governors = governor_list.items,
			.cpu = .{
				.pct = cpu_pct,
				.user = @round(self.cpu_user * 100) / 100,
				.system = @round(self.cpu_system * 100) / 100,
				.idle = @round(self.cpu_idle * 100) / 100,
				.color = try inkText(arena, self.palette.foreground),
				.ink = try inkText(arena, self.palette.foreground),
				.coreInk = core_ink.items,
				.cores = cores.items,
				.graph = graph.items,
				.model = self.cpu_model,
				.spec = self.cpu_spec,
				.threads = self.cpu_threads,
				.coreCount = self.cpu_cores,
				.mhz = self.cpu_mhz,
				.cache = self.cpu_cache,
				.lines = &cpu_lines,
			},
			.memory = .{
				.color = try inkText(arena, self.palette.foreground),
				.ink = try inkText(arena, self.palette.foreground),
				.total = self.mem_total,
				.used = self.mem_used,
				.available = self.mem_available,
				.cached = self.mem_cached,
				.buffers = self.mem_buffers,
				.swapTotal = self.swap_total,
				.swapUsed = self.swap_used,
				.pool = self.mem_pool,
				.committed = self.mem_committed,
				.ramFree = ram_free,
				.swapFree = swap_free,
				.free = pool_free,
				.pct = memory_pct,
				.totalText = try kbText(arena, self.mem_total),
				.usedText = try kbText(arena, self.mem_used),
				.availableText = try kbText(arena, self.mem_available),
				.cachedText = try kbText(arena, self.mem_cached),
				.buffersText = try kbText(arena, self.mem_buffers),
				.swapTotalText = try kbText(arena, self.swap_total),
				.swapUsedText = try kbText(arena, self.swap_used),
				.poolText = try kbText(arena, self.mem_pool),
				.committedText = try kbText(arena, self.mem_committed),
				.ramFreeText = try kbText(arena, ram_free),
				.swapFreeText = try kbText(arena, swap_free),
				.freeText = try kbText(arena, pool_free),
				.title = try std.fmt.allocPrint(arena, "{s} of {s}", .{ try kbText(arena, self.mem_committed), try kbText(arena, self.mem_pool) }),
				.lines = memory_lines.items,
				.parts = try memoryParts(arena, self.mem_pool, .{ self.mem_used, self.mem_cached, self.mem_buffers, ram_free }, self.swap_used, swap_free),
			},
			.battery = .{
				.color = try inkText(arena, self.palette.foreground),
				.present = self.battery_present,
				.pct = self.battery_pct,
				.charging = self.battery_charging,
				.state = self.battery_state,
				.watts = self.battery_watts,
			},
			.awake = .{
				.mode = self.awake_mode,
				.held = self.awake_held,
				.agents = self.awake_agents,
				.want = self.awake_want,
			},
			.processes = processes.items,
			.byCpu = processes.items,
			.byMem = by_mem.items,
		};

		try writer.print("{f}", .{std.json.fmt(out, .{})});
	}
};

/// The memory bar, each part as a share of all memory. "gap" stands between memory and swap.
fn memoryParts(arena: Allocator, pool: i64, ram: [4]i64, swap_used: i64, swap_free: i64) ![]const PartOut {
	if (pool <= 0) return &.{};
	var parts: std.ArrayListUnmanaged(PartOut) = .empty;
	const whole: f64 = @floatFromInt(pool);
	for ([_][]const u8{ "used", "cached", "buffers", "free" }, ram) |kind, kb| try parts.append(arena, .{ .kind = kind, .share = @as(f64, @floatFromInt(kb)) / whole });
	if (swap_used + swap_free > 0) {
		try parts.append(arena, .{ .kind = "gap", .share = 0 });
		try parts.append(arena, .{ .kind = "swap", .share = @as(f64, @floatFromInt(swap_used)) / whole });
		try parts.append(arena, .{ .kind = "free", .share = @as(f64, @floatFromInt(swap_free)) / whole });
	}
	return parts.items;
}

test "the memory bar has a gap only when there is swap" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const plain = try memoryParts(arena.allocator(), 100, .{ 50, 20, 5, 25 }, 0, 0);
	try std.testing.expectEqual(4, plain.len);
	try std.testing.expectEqual(0.5, plain[0].share);
	const both = try memoryParts(arena.allocator(), 200, .{ 50, 20, 5, 25 }, 40, 60);
	try std.testing.expectEqual(7, both.len);
	try std.testing.expectEqualStrings("gap", both[4].kind);
	try std.testing.expectEqual(0.2, both[5].share);
	try std.testing.expectEqual(0, (try memoryParts(arena.allocator(), 0, .{ 0, 0, 0, 0 }, 0, 0)).len);
}

fn awakeWanted(mode: AwakeMode, working: bool) bool {
	return mode == .on or (mode == .auto and working);
}

fn awakeExpired(now: i64, until: i64) bool {
	return until > 0 and now >= until;
}

fn spanText(buffer: []u8, seconds: i64) []const u8 {
	if (@rem(seconds, 3600) == 0) return std.fmt.bufPrint(buffer, "{d} hour{s}", .{ @divTrunc(seconds, 3600), plural(seconds, 3600) }) catch "";
	if (@rem(seconds, 60) == 0) return std.fmt.bufPrint(buffer, "{d} minute{s}", .{ @divTrunc(seconds, 60), plural(seconds, 60) }) catch "";

	return std.fmt.bufPrint(buffer, "{d} second{s}", .{ seconds, plural(seconds, 1) }) catch "";
}

fn plural(seconds: i64, unit: i64) []const u8 {
	return if (seconds == unit) "" else "s";
}

fn ueventNumber(body: []const u8, key: []const u8) ?f64 {
	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |line| {
		if (line.len > key.len and std.mem.startsWith(u8, line, key) and line[key.len] == '=')
			return std.fmt.parseFloat(f64, std.mem.trim(u8, line[key.len + 1 ..], " \r")) catch null;
	}

	return null;
}

fn batteryWatts(body: []const u8) f64 {
	if (ueventNumber(body, "POWER_SUPPLY_POWER_NOW")) |uw| return @abs(uw) / 1e6;
	const ua = ueventNumber(body, "POWER_SUPPLY_CURRENT_NOW") orelse return 0;
	const uv = ueventNumber(body, "POWER_SUPPLY_VOLTAGE_NOW") orelse return 0;

	return @abs(ua * uv) / 1e12;
}

test "battery watts read power or current times voltage" {
	try std.testing.expectEqual(@as(f64, 12.5), batteryWatts("POWER_SUPPLY_STATUS=Discharging\nPOWER_SUPPLY_POWER_NOW=12500000\n"));
	try std.testing.expectEqual(@as(f64, 15), batteryWatts("POWER_SUPPLY_CURRENT_NOW=1250000\nPOWER_SUPPLY_VOLTAGE_NOW=12000000\n"));
	try std.testing.expectEqual(@as(f64, 0), batteryWatts("POWER_SUPPLY_CAPACITY=50\n"));
}

fn cpuPercent(delta: i64, seconds: f64) f64 {
	if (seconds <= 0 or delta <= 0) return 0;
	return @as(f64, @floatFromInt(delta)) / seconds;
}

test "cpu percent uses the sample window" {
	try std.testing.expectApproxEqAbs(@as(f64, 100), cpuPercent(555, 5.55), 0.001);
	try std.testing.expectApproxEqAbs(@as(f64, 50), cpuPercent(100, 2.0), 0.001);
	try std.testing.expectEqual(@as(f64, 0), cpuPercent(10, 0));
}

test "the full list reports every sampled process" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	const system = try System.create(allocator, io, &hub, null);

	var idle = Process{ .pid = 42, .rss_kb = 8 };
	@memcpy(idle.comm[0..7], "kthread");
	idle.comm_len = 7;
	try system.all.append(allocator, idle);

	try system.all.append(allocator, .{ .pid = 43, .cpu = 12.5 });

	const rows = try system.allRows(allocator);

	try std.testing.expectEqual(2, rows.len);
	try std.testing.expectEqual(@as(i32, 42), rows[0].pid);
	try std.testing.expectEqualStrings("kthread", rows[0].getName());
	try std.testing.expectEqual(@as(f64, 12.5), rows[1].cpu);
}

test "one synchronous sample fills the list before the first snapshot" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	const system = try System.create(allocator, io, &hub, null);

	try std.testing.expectEqual(@as(usize, 0), system.all.items.len);

	system.sampleProcesses();

	try std.testing.expect(system.all.items.len > 0);

	const rows = try system.allRows(allocator);
	try std.testing.expectEqual(system.all.items.len, rows.len);
}

test "one synchronous sample seeds the cpu and the rss lists" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	const system = try System.create(allocator, io, &hub, null);

	system.sampleProcesses();

	try std.testing.expect(system.top_count > 0);
	try std.testing.expect(system.mem_count > 0);
	try std.testing.expect(system.mem_top[0].rss_kb > 0);

	var index: usize = 1;
	while (index < system.mem_count) : (index += 1) {
		try std.testing.expect(system.mem_top[index - 1].rss_kb >= system.mem_top[index].rss_kb);
	}

	system.sampleProcesses();

	try std.testing.expect(system.mem_count > 0);
	try std.testing.expect(system.mem_top[0].rss_kb > 0);
}

test "memory sizes read the way the tooltip prints them" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();

	try std.testing.expectEqualStrings("0 KB", try kbText(allocator, 0));
	try std.testing.expectEqualStrings("512 KB", try kbText(allocator, 512));
	try std.testing.expectEqualStrings("1.0 MB", try kbText(allocator, 1024));
	try std.testing.expectEqualStrings("1.5 MB", try kbText(allocator, 1536));
	try std.testing.expectEqualStrings("32.0 GB", try kbText(allocator, 32 * 1024 * 1024));
}

test "cpuinfo names the model and the spec line" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();

	const fixture =
		\\processor : 0
		\\model name : AMD Ryzen 7 5800X 8-Core Processor
		\\cpu MHz : 3800.000
		\\cache size : 32768 KB
		\\cpu cores : 8
		\\
		\\processor : 1
		\\model name : AMD Ryzen 7 5800X 8-Core Processor
		\\cpu MHz : 4200.000
		\\cache size : 32768 KB
		\\cpu cores : 8
	;

	const info = System.parseCpuInfo(fixture);

	try std.testing.expectEqualStrings("AMD Ryzen 7 5800X 8-Core Processor", info.model);
	try std.testing.expectEqual(@as(i64, 2), info.threads);
	try std.testing.expectEqual(@as(i64, 8), info.cores);
	try std.testing.expectEqual(@as(f64, 4200), info.mhz);
	try std.testing.expectEqual(@as(f64, 32768), info.cache);

	const spec = try System.specLine(allocator, info);
	try std.testing.expectEqualStrings("2 threads  8 cores  4.2 GHz  32 MB", spec);

	const tiny = try System.specLine(allocator, .{ .threads = 4, .cores = 4 });
	try std.testing.expectEqualStrings("4 threads", tiny);
}

test "keep awake wants a hold on when set, or an agent working in auto" {
	try std.testing.expect(awakeWanted(.on, false));
	try std.testing.expect(awakeWanted(.auto, true));
	try std.testing.expect(!awakeWanted(.auto, false));
	try std.testing.expect(!awakeWanted(.off, true));
	try std.testing.expect(!awakeExpired(1000, 0));
	try std.testing.expect(!awakeExpired(999, 1000));
	try std.testing.expect(awakeExpired(1000, 1000));
}

test "a span reads as one unit with the right plural" {
	var buffer: [64]u8 = undefined;

	try std.testing.expectEqualStrings("30 seconds", spanText(&buffer, 30));
	try std.testing.expectEqualStrings("1 minute", spanText(&buffer, 60));
	try std.testing.expectEqualStrings("10 minutes", spanText(&buffer, 600));
	try std.testing.expectEqualStrings("1 hour", spanText(&buffer, 3600));
	try std.testing.expectEqualStrings("2 hours", spanText(&buffer, 7200));
}
