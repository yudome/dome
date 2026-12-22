const std = @import("std");
const json = @import("../text/json.zig");

pub const Area = extern struct { x: f64 = 0, y: f64 = 0, w: f64 = 0, h: f64 = 0 };

pub fn layout(monitors: []const json.Value) !Area {
	var area: ?[4]f64 = null;
	for (monitors) |monitor| {
		if (json.flag(monitor, "disabled")) continue;
		const mirror = json.textAt(monitor, "mirrorOf");
		if (mirror.len > 0 and !std.mem.eql(u8, mirror, "none")) continue;
		const scale = json.numberAt(monitor, "scale");
		if (scale <= 0) continue;
		const turned = @mod(json.integer(json.field(monitor, "transform")), 2) == 1;
		const w = json.numberAt(monitor, if (turned) "height" else "width") / scale;
		const h = json.numberAt(monitor, if (turned) "width" else "height") / scale;
		const x = json.numberAt(monitor, "x");
		const y = json.numberAt(monitor, "y");
		const seen = area orelse [4]f64{ x, y, x + w, y + h };
		area = .{ @min(seen[0], x), @min(seen[1], y), @max(seen[2], x + w), @max(seen[3], y + h) };
	}
	const found = area orelse return error.NoMonitor;
	return .{ .x = found[0], .y = found[1], .w = found[2] - found[0], .h = found[3] - found[1] };
}

test "mixed scales, a turned screen and one to the left share one space" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const body =
		\\[{"x":0,"y":0,"width":3840,"height":2160,"scale":1.5,"transform":0,"mirrorOf":"none"},{"x":-1080,"y":0,"width":1920,"height":1080,"scale":1,"transform":1},{"x":9000,"y":0,"width":10,"height":10,"scale":1,"disabled":true}]
	;
	const area = try layout((try json.parse(arena.allocator(), body)).value.array.items);
	try std.testing.expectEqual(Area{ .x = -1080, .y = 0, .w = 3640, .h = 1920 }, area);
	try std.testing.expectError(error.NoMonitor, layout(&.{}));
}
