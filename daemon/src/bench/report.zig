const std = @import("std");
const sortmod = @import("../lib/sort.zig");
const proc = @import("../lib/sys/proc.zig");
const json = @import("../lib/text/json.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

pub fn nowNs() i128 {
	var ts: std.os.linux.timespec = undefined;
	if (std.os.linux.errno(std.os.linux.clock_gettime(.MONOTONIC, &ts)) != .SUCCESS) return 0;
	return @as(i128, ts.sec) * std.time.ns_per_s + ts.nsec;
}

pub const Spread = struct { p50: f64, p99: f64 };

pub fn quantiles(samples: []f64) Spread {
	sortmod.stable(f64, samples, {}, std.sort.asc(f64));
	return .{
		.p50 = samples[samples.len / 2],
		.p99 = samples[@min(samples.len - 1, samples.len * 99 / 100)],
	};
}

/// Appends `row` as one line to `~/dotfiles/.bench/<name>.jsonl`.
pub fn appendRow(io: Io, allocator: Allocator, name: []const u8, row: anytype) !void {
	const dir = try std.fmt.allocPrint(allocator, "{s}/dotfiles/.bench", .{proc.home(io, allocator)});
	try std.Io.Dir.cwd().createDirPath(io, dir);
	const path = try std.fmt.allocPrint(allocator, "{s}/{s}.jsonl", .{ dir, name });
	const previous = proc.readFile(io, allocator, path) catch "";
	defer if (previous.len > 0) allocator.free(previous);

	var out: std.Io.Writer.Allocating = .init(allocator);
	try out.writer.writeAll(previous);
	try out.writer.print("{f}\n", .{std.json.fmt(row, .{})});
	try proc.writeFileAtomic(io, allocator, path, out.written());
}

pub const Baseline = union(enum) { missing, seeded, found: json.Value };

/// The `key` section of `daemon/bench/baseline.json`; a missing one is seeded from `row` when `accurate`.
pub fn baseline(io: Io, allocator: Allocator, key: []const u8, row: anytype, accurate: bool) !Baseline {
	const path = try std.fmt.allocPrint(allocator, "{s}/dotfiles/daemon/bench/baseline.json", .{proc.home(io, allocator)});
	const body = proc.readFile(io, allocator, path) catch return .missing;

	const parsed = json.parse(allocator, body) catch return .missing;
	if (json.field(parsed.value, key)) |section| return .{ .found = section };
	if (!accurate) return .missing;

	var out: std.Io.Writer.Allocating = .init(allocator);
	const cut = std.mem.findScalarLast(u8, body, '}') orelse return .missing;
	try out.writer.writeAll(body[0..cut]);
	if (cut > 0 and body[cut - 1] != '{' and body[cut - 1] != ',') try out.writer.writeAll(",");
	try out.writer.print("\"{s}\":{f}}}\n", .{ key, std.json.fmt(row, .{}) });
	try proc.writeFileAtomic(io, allocator, path, out.written());
	return .seeded;
}
