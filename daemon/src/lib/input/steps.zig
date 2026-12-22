const std = @import("std");
const json = @import("../text/json.zig");
const keys = @import("keys.zig");

const Allocator = std.mem.Allocator;

pub const max_steps = 2000;
const max_text = 10_000;
const max_ms = 60_000;

pub const Button = enum(i32) { left = 0x110, right = 0x111, middle = 0x112 };

pub const Step = union(enum) {
	move: [2]f64,
	by: [2]f64,
	down: Button,
	up: Button,
	scroll: [2]i32,
	press: []const u8,
	release: []const u8,
	text: []const u8,
	wait: u32,
};

pub fn parse(arena: Allocator, items: []const json.Value) ![]const Step {
	var out: std.ArrayList(Step) = .empty;
	for (items) |item| {
		const what = std.meta.stringToEnum(enum { move, by, click, down, up, drag, scroll, key, text, wait }, json.textAt(item, "do")) orelse return error.BadStep;
		const at = [2]f64{ json.numberAt(item, "x"), json.numberAt(item, "y") };
		const placed = json.field(item, "x") != null and json.field(item, "y") != null;
		switch (what) {
			.move => if (placed) try out.append(arena, .{ .move = at }) else return error.BadStep,
			.by => try out.append(arena, .{ .by = .{ json.numberAt(item, "dx"), json.numberAt(item, "dy") } }),
			.click => {
				if (placed) try move(arena, &out, at);
				try click(arena, &out, try buttonOf(item), std.math.clamp(json.integer(json.field(item, "count")), 1, 3));
			},
			.down => try out.append(arena, .{ .down = try buttonOf(item) }),
			.up => try out.append(arena, .{ .up = try buttonOf(item) }),
			.drag => if (placed) try drag(arena, &out, at, .{ json.numberAt(item, "toX"), json.numberAt(item, "toY") }, json.integer(json.field(item, "steps")), try buttonOf(item)) else return error.BadStep,
			.scroll => {
				if (placed) try move(arena, &out, at);
				try scroll(arena, &out, json.integer(json.field(item, "dx")), json.integer(json.field(item, "dy")));
			},
			.key => {
				var names: std.ArrayList([]const u8) = .empty;
				var parts = std.mem.splitScalar(u8, json.textAt(item, "keys"), '+');
				while (parts.next()) |part| if (part.len > 0) try names.append(arena, part);
				if (names.items.len == 0) return error.BadStep;
				try chord(arena, &out, names.items, json.integer(json.field(item, "hold")));
			},
			.text => try text(arena, &out, json.textAt(item, "text")),
			.wait => try out.append(arena, .{ .wait = @intCast(std.math.clamp(json.integer(json.field(item, "ms")), 0, max_ms)) }),
		}
		if (out.items.len > max_steps) return error.TooManySteps;
	}
	var total: u64 = 0;
	for (out.items) |step| total += if (step == .wait) step.wait else 0;
	if (total > max_ms) return error.TooLong;
	return out.items;
}

fn buttonOf(item: json.Value) !Button {
	const name = json.textAt(item, "button");
	return if (name.len == 0) .left else std.meta.stringToEnum(Button, name) orelse error.BadButton;
}

pub fn move(arena: Allocator, out: *std.ArrayList(Step), at: [2]f64) !void {
	try out.appendSlice(arena, &.{ .{ .move = at }, .{ .wait = 40 } });
}

pub fn click(arena: Allocator, out: *std.ArrayList(Step), button: Button, count: i64) !void {
	for (0..@intCast(count)) |index| {
		if (index > 0) try out.append(arena, .{ .wait = 60 });
		try out.appendSlice(arena, &.{ .{ .down = button }, .{ .wait = 40 }, .{ .up = button } });
	}
}

pub fn drag(arena: Allocator, out: *std.ArrayList(Step), from: [2]f64, to: [2]f64, steps: i64, button: Button) !void {
	const count: usize = if (steps > 0) @intCast(@min(steps, 200)) else 16;
	try move(arena, out, from);
	try out.appendSlice(arena, &.{ .{ .down = button }, .{ .wait = 60 } });
	for (1..count + 1) |index| {
		const t = @as(f64, @floatFromInt(index)) / @as(f64, @floatFromInt(count));
		try out.appendSlice(arena, &.{ .{ .move = .{ from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t } }, .{ .wait = 16 } });
	}
	try out.appendSlice(arena, &.{ .{ .wait = 60 }, .{ .up = button } });
}

pub fn scroll(arena: Allocator, out: *std.ArrayList(Step), dx: i64, dy: i64) !void {
	const x: i32 = @intCast(std.math.clamp(dx, -20, 20));
	const y: i32 = @intCast(std.math.clamp(dy, -20, 20));
	if (x == 0 and y == 0) return error.BadStep;
	for (0..@max(@abs(x), @abs(y))) |index| {
		try out.appendSlice(arena, &.{ .{ .scroll = .{ if (index < @abs(x)) std.math.sign(x) else 0, if (index < @abs(y)) std.math.sign(y) else 0 } }, .{ .wait = 30 } });
	}
}

pub fn chord(arena: Allocator, out: *std.ArrayList(Step), names: []const []const u8, hold: i64) !void {
	const syms = try arena.alloc([]const u8, names.len);
	for (names, syms) |name, *sym| {
		sym.* = try keys.keysym(arena, name);
		try out.append(arena, .{ .press = sym.* });
	}
	try out.append(arena, .{ .wait = @intCast(std.math.clamp(if (hold == 0) 30 else hold, 10, 10_000)) });
	var at = syms.len;
	while (at > 0) : (at -= 1) try out.append(arena, .{ .release = syms[at - 1] });
}

pub fn text(arena: Allocator, out: *std.ArrayList(Step), body: []const u8) !void {
	if (body.len == 0 or body.len > max_text) return error.BadText;
	const clean = try std.mem.replaceOwned(u8, arena, body, "\r\n", "\n");
	if (!std.unicode.utf8ValidateSlice(clean)) return error.BadText;
	for (clean) |byte| if (std.ascii.isControl(byte) and byte != '\n' and byte != '\t') return error.BadText;
	try out.append(arena, .{ .text = clean });
}

test "gestures become balanced steps and nonsense is refused" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const body =
		\\[{"do":"click","x":5,"y":6,"count":2},{"do":"key","keys":"ctrl+Shift+t"},{"do":"drag","x":0,"y":0,"toX":10,"toY":20,"steps":2,"button":"middle"},{"do":"scroll","dx":-2,"dy":1},{"do":"text","text":"a\r\nñ"}]
	;
	const got = try parse(a, (try json.parse(a, body)).value.array.items);
	var held: i32 = 0;
	for (got) |step| held += switch (step) {
		.down, .press => 1,
		.up, .release => -1,
		else => 0,
	};
	try std.testing.expectEqual(@as(i32, 0), held);
	try std.testing.expectEqual([2]f64{ 5, 6 }, got[0].move);
	try std.testing.expectEqualStrings("Control_L", got[9].press);
	try std.testing.expectEqualStrings("a\nñ", got[got.len - 1].text);
	for ([_][]const u8{ "[{\"do\":\"jump\"}]", "[{\"do\":\"move\",\"x\":1}]", "[{\"do\":\"click\",\"button\":\"side\"}]", "[{\"do\":\"wait\",\"ms\":60000},{\"do\":\"wait\",\"ms\":1}]" }) |bad| {
		if (parse(a, (try json.parse(a, bad)).value.array.items)) |_| return error.TestUnexpectedResult else |_| {}
	}
}
