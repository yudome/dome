const std = @import("std");
const json = @import("../lib/text/json.zig");
const proc = @import("../lib/sys/proc.zig");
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
		try fail(w, "opencode section missing", "");
		return;
	};

	const face = json.textAt(open, "state");
	const allowed = std.mem.eql(u8, face, "idle") or std.mem.eql(u8, face, "working") or
		std.mem.eql(u8, face, "blocked") or std.mem.eql(u8, face, "error");

	if (allowed) {
		try pass(w, "face state is known");
	} else {
		try fail(w, "face state is known", face);
	}

	const blocked = json.textAt(open, "detail");
	if (std.mem.eql(u8, face, "blocked")) {
		if (blocked.len > 0) try pass(w, "blocked has a reason") else try fail(w, "blocked has a reason", "");
	}

	var seen = std.StringHashMap(void).init(gpa);
	defer seen.deinit();

	var duplicate = false;
	for (json.listAt(open, "sessions")) |entry| {
		const id = json.textAt(entry, "id");
		if (seen.contains(id)) duplicate = true;
		seen.put(id, {}) catch {};
	}

	if (duplicate) try fail(w, "session ids are unique", "") else try pass(w, "session ids are unique");

	var bad_percent = false;
	if (json.field(open, "plan")) |plan| {
		for (json.listAt(plan, "limits")) |limit| {
			const percent = json.numberAt(limit, "percent");
			if (percent < 0 or percent > 100) bad_percent = true;
		}
	}

	if (bad_percent) try fail(w, "limit percentages in range", "") else try pass(w, "limit percentages in range");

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

	if (undescribed) try fail(w, "weather rows carry text and glyph", "") else try pass(w, "weather rows carry text and glyph");
}

fn fetch(io: Io) ?json.Value {
	const body = sock.state(io, gpa) catch return null;

	const parsed = json.parse(gpa, body) catch return null;
	return parsed.value;
}

fn expect(w: *std.Io.Writer, name: []const u8, got: []const u8, want: []const u8) !void {
	if (std.mem.eql(u8, got, want)) return pass(w, name);
	return fail(w, name, got);
}

fn pass(w: *std.Io.Writer, name: []const u8) !void {
	try w.print("  ok    {s}\n", .{name});
}

fn fail(w: *std.Io.Writer, name: []const u8, got: []const u8) !void {
	failures += 1;
	try w.print("  FAIL  {s} (got {s})\n", .{ name, got });
}
