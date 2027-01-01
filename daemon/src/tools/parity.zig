const std = @import("std");
const json = @import("../lib/text/json.zig");
const sock = @import("../lib/sys/sock.zig");

const gpa = std.heap.smp_allocator;
const Io = std.Io;

var failures: usize = 0;

pub fn run(io: Io, args: []const []const u8) !void {
	_ = args;

	var buffer: [16384]u8 = undefined;
	var file_writer = std.Io.File.stdout().writer(io, &buffer);
	const w = &file_writer.interface;

	try w.writeAll("live\n");
	try live(io, w);

	try w.flush();

	if (failures > 0) {
		try w.print("{d} failures\n", .{failures});
		std.process.exit(1);
	}

	try w.writeAll("parity ok\n");
	try w.flush();
}

fn live(io: Io, w: *std.Io.Writer) !void {
	const state = fetch(io) orelse {
		try w.writeAll("  daemon down, skipped\n");
		return;
	};

	const open = json.field(state, "opencode") orelse {
		try check(w, false, "opencode section missing", "");
		return;
	};

	const face = json.textAt(open, "state");
	const allowed = std.mem.eql(u8, face, "idle") or std.mem.eql(u8, face, "working") or
		std.mem.eql(u8, face, "blocked") or std.mem.eql(u8, face, "error");

	try check(w, allowed, "face state is known", face);

	const blocked = json.textAt(open, "detail");
	if (std.mem.eql(u8, face, "blocked")) try check(w, blocked.len > 0, "blocked has a reason", "");

	var seen = std.StringHashMap(void).init(gpa);
	defer seen.deinit();

	var duplicate = false;
	for (json.listAt(open, "sessions")) |entry| {
		const id = json.textAt(entry, "id");
		if ((try seen.getOrPut(id)).found_existing) duplicate = true;
	}

	try check(w, !duplicate, "session ids are unique", "");

	var bad_percent = false;
	if (json.field(open, "plan")) |plan| {
		for (json.listAt(plan, "limits")) |limit| {
			const percent = json.numberAt(limit, "percent");
			if (percent < 0 or percent > 100) bad_percent = true;
		}
	}

	try check(w, !bad_percent, "limit percentages in range", "");

	var undescribed = false;
	if (json.field(state, "weather")) |weather| {
		for (json.listAt(weather, "slots")) |slot| {
			if (json.textAt(slot, "temp").len == 0) continue;
			if (json.textAt(slot, "text").len == 0 or json.textAt(slot, "glyph").len == 0) undescribed = true;

			for (json.listAt(slot, "days")) |day| {
				if (json.textAt(day, "text").len == 0 or json.textAt(day, "glyph").len == 0) undescribed = true;
			}
		}
	}

	try check(w, !undescribed, "weather rows carry text and glyph", "");
}

fn fetch(io: Io) ?json.Value {
	const body = sock.state(io, gpa) catch return null;

	const parsed = json.parse(gpa, body) catch return null;
	return parsed.value;
}

fn check(w: *std.Io.Writer, ok: bool, name: []const u8, got: []const u8) !void {
	if (ok) return w.print("  ok    {s}\n", .{name});
	failures += 1;
	try w.print("  FAIL  {s} (got {s})\n", .{ name, got });
}
