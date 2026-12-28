const std = @import("std");
const proc = @import("proc.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Load = struct {
	name: []const u8 = "",
	pct: f64 = 0,
	used: u64 = 0,
	total: u64 = 0,
	celsius: ?f64 = null,
	watts: ?f64 = null,
};

pub const Share = struct { pid: i32, bytes: u64 };

pub const Seen = struct { load: Load, shares: []const Share = &.{} };

const Device = *opaque {};
const Rates = extern struct { gpu: c_uint, memory: c_uint };
const Memory = extern struct { version: c_uint = @sizeOf(Memory) | 2 << 24, total: c_ulonglong = 0, reserved: c_ulonglong = 0, free: c_ulonglong = 0, used: c_ulonglong = 0 };
const Running = extern struct { pid: c_uint, used: c_ulonglong, instance: c_uint, compute: c_uint };
const RunningFn = *const fn (Device, *c_uint, [*]Running) callconv(.c) c_int;
const unknown = std.math.maxInt(c_ulonglong);

pub const Nvml = struct {
	lib: std.DynLib,
	device: Device,
	rates: *const fn (Device, *Rates) callconv(.c) c_int,
	memory: *const fn (Device, *Memory) callconv(.c) c_int,
	heat: *const fn (Device, c_int, *c_uint) callconv(.c) c_int,
	power: *const fn (Device, *c_uint) callconv(.c) c_int,
	naming: *const fn (Device, [*]u8, c_uint) callconv(.c) c_int,
	graphics: ?RunningFn,
	compute: ?RunningFn,

	pub fn open() ?Nvml {
		var lib = std.DynLib.open("libnvidia-ml.so.1") catch return null;
		return load(&lib) orelse {
			lib.close();
			return null;
		};
	}

	fn load(lib: *std.DynLib) ?Nvml {
		const init = lib.lookup(*const fn () callconv(.c) c_int, "nvmlInit_v2") orelse return null;
		const first = lib.lookup(*const fn (c_uint, *Device) callconv(.c) c_int, "nvmlDeviceGetHandleByIndex_v2") orelse return null;
		var self: Nvml = .{
			.lib = lib.*,
			.device = undefined,
			.rates = lib.lookup(@FieldType(Nvml, "rates"), "nvmlDeviceGetUtilizationRates") orelse return null,
			.memory = lib.lookup(@FieldType(Nvml, "memory"), "nvmlDeviceGetMemoryInfo_v2") orelse return null,
			.heat = lib.lookup(@FieldType(Nvml, "heat"), "nvmlDeviceGetTemperature") orelse return null,
			.power = lib.lookup(@FieldType(Nvml, "power"), "nvmlDeviceGetPowerUsage") orelse return null,
			.naming = lib.lookup(@FieldType(Nvml, "naming"), "nvmlDeviceGetName") orelse return null,
			.graphics = lib.lookup(RunningFn, "nvmlDeviceGetGraphicsRunningProcesses_v3"),
			.compute = lib.lookup(RunningFn, "nvmlDeviceGetComputeRunningProcesses_v3"),
		};
		if (init() != 0 or first(0, &self.device) != 0) return null;
		return self;
	}

	pub fn close(self: *Nvml) void {
		if (self.lib.lookup(*const fn () callconv(.c) c_int, "nvmlShutdown")) |stop| _ = stop();
		self.lib.close();
	}

	pub fn see(self: *const Nvml, arena: Allocator) !Seen {
		var rates: Rates = .{ .gpu = 0, .memory = 0 };
		var memory: Memory = .{};
		var heat: c_uint = 0;
		var milliwatts: c_uint = 0;
		var name: [96]u8 = @splat(0);
		_ = self.rates(self.device, &rates);
		_ = self.memory(self.device, &memory);
		_ = self.naming(self.device, &name, name.len);
		const hot = self.heat(self.device, 0, &heat) == 0;
		const drawn = self.power(self.device, &milliwatts) == 0;
		var shares: std.ArrayList(Share) = .empty;
		for ([_]?RunningFn{ self.graphics, self.compute }) |maybe| {
			const ask = maybe orelse continue;
			var list: [256]Running = undefined;
			var count: c_uint = list.len;
			if (ask(self.device, &count, &list) != 0) continue;
			for (list[0..@min(count, list.len)]) |one| {
				if (one.used == unknown) continue;
				const known = for (shares.items) |share| {
					if (share.pid == one.pid) break true;
				} else false;
				if (!known) try shares.append(arena, .{ .pid = @intCast(one.pid), .bytes = one.used });
			}
		}
		return .{ .shares = shares.items, .load = .{
			.name = try arena.dupe(u8, std.mem.sliceTo(&name, 0)),
			.pct = @floatFromInt(rates.gpu),
			.used = memory.used,
			.total = memory.total,
			.celsius = if (hot) @floatFromInt(heat) else null,
			.watts = if (drawn) @as(f64, @floatFromInt(milliwatts)) / 1000 else null,
		} };
	}
};

fn number(io: Io, arena: Allocator, dir: []const u8, name: []const u8) ?f64 {
	const path = std.fmt.allocPrint(arena, "{s}/{s}", .{ dir, name }) catch return null;
	const text = proc.readFile(io, arena, path) catch return null;
	return std.fmt.parseFloat(f64, std.mem.trim(u8, text, " \n")) catch null;
}

pub fn sensor(io: Io, arena: Allocator, base: []const u8, names: []const []const u8) ?[]const u8 {
	var dir = Io.Dir.cwd().openDir(io, base, .{ .iterate = true }) catch return null;
	defer dir.close(io);
	var it = dir.iterate();
	while (it.next(io) catch null) |entry| {
		const at = std.fmt.allocPrint(arena, "{s}/{s}", .{ base, entry.name }) catch return null;
		const path = std.fmt.allocPrint(arena, "{s}/name", .{at}) catch return null;
		const name = std.mem.trim(u8, proc.readFile(io, arena, path) catch continue, " \n");
		for (names) |wanted| if (std.mem.eql(u8, name, wanted)) return at;
	}
	return null;
}

pub fn heatOf(io: Io, arena: Allocator, base: []const u8, names: []const []const u8) ?f64 {
	const at = sensor(io, arena, base, names) orelse return null;
	return (number(io, arena, at, "temp1_input") orelse return null) / 1000;
}

pub fn fromKernel(io: Io, arena: Allocator, base: []const u8) ?Seen {
	for (0..4) |index| {
		const at = std.fmt.allocPrint(arena, "{s}/card{d}/device", .{ base, index }) catch return null;
		const pct = number(io, arena, at, "gpu_busy_percent") orelse continue;
		const sensors = std.fmt.allocPrint(arena, "{s}/hwmon", .{at}) catch return null;
		const watts = if (sensor(io, arena, sensors, &.{"amdgpu"})) |found| number(io, arena, found, "power1_average") else null;
		return .{ .load = .{
			.name = "AMD graphics",
			.pct = pct,
			.used = @trunc(number(io, arena, at, "mem_info_vram_used") orelse 0),
			.total = @trunc(number(io, arena, at, "mem_info_vram_total") orelse 0),
			.celsius = heatOf(io, arena, sensors, &.{"amdgpu"}),
			.watts = if (watts) |micro| micro / 1e6 else null,
		} };
	}
	return null;
}

test "an AMD card and a sensor are read from the kernel's files" {
	const io = std.testing.io;
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const base = try std.fmt.allocPrint(a, ".zig-cache/tmp/{s}", .{tmp.sub_path});
	try std.testing.expect(fromKernel(io, a, base) == null);
	for ([_][2][]const u8{
		.{ "gpu_busy_percent", "37\n" }, .{ "mem_info_vram_used", "1000\n" },   .{ "mem_info_vram_total", "8000\n" },
		.{ "hwmon/hwmon2/name", "amdgpu\n" }, .{ "hwmon/hwmon2/temp1_input", "51000\n" }, .{ "hwmon/hwmon2/power1_average", "42000000\n" },
	}) |file| try proc.writeFile(io, try std.fmt.allocPrint(a, "{s}/card1/device/{s}", .{ base, file[0] }), file[1]);
	const load = fromKernel(io, a, base).?.load;
	try std.testing.expectEqual(37, load.pct);
	try std.testing.expectEqual(1000, load.used);
	try std.testing.expectEqual(8000, load.total);
	try std.testing.expectEqual(51, load.celsius.?);
	try std.testing.expectEqual(42, load.watts.?);
}
