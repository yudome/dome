const std = @import("std");

const Allocator = std.mem.Allocator;

const Scheme = struct { name: []const u8, top: []const u8, low: []const u8, spot: []const u8, dark: []const u8, pill: []const u8 };
const Bubble = struct { name: []const u8, say: []const u8, ink: []const u8 };

const schemes = [_]Scheme{
	.{ .name = "violet", .top = "#f2b4ff", .low = "#9168ff", .spot = "#6242fa", .dark = "#1a0349", .pill = "#f3e6ff" },
	.{ .name = "sunset", .top = "#ffd978", .low = "#ff6a8a", .spot = "#c94be0", .dark = "#4a0630", .pill = "#fff0d9" },
	.{ .name = "rose", .top = "#ffc6e2", .low = "#f7529f", .spot = "#b03be8", .dark = "#48052f", .pill = "#ffe6f2" },
	.{ .name = "mint", .top = "#b4f9d4", .low = "#19bfa6", .spot = "#0b86c9", .dark = "#033033", .pill = "#dcfbee" },
	.{ .name = "blue", .top = "#70e6fc", .low = "#4087ff", .spot = "#475cfa", .dark = "#000057", .pill = "#cdf5ff" },
	.{ .name = "ember", .top = "#ffcf5c", .low = "#ff7426", .spot = "#f0375f", .dark = "#471000", .pill = "#ffeccf" },
	.{ .name = "peach", .top = "#ffe3c7", .low = "#ff9c7d", .spot = "#ff6fa3", .dark = "#4d1420", .pill = "#fff0e6" },
	.{ .name = "lemon", .top = "#fff6a3", .low = "#ffc928", .spot = "#ff9a3d", .dark = "#3d2400", .pill = "#fff9d6" },
	.{ .name = "lime", .top = "#efff9e", .low = "#9ade2c", .spot = "#25b873", .dark = "#143000", .pill = "#f3ffd4" },
	.{ .name = "aurora", .top = "#9dffcf", .low = "#4aa8ff", .spot = "#9a4dff", .dark = "#120a4d", .pill = "#dcfff1" },
	.{ .name = "candy", .top = "#ffb3e1", .low = "#74b7ff", .spot = "#4f8bff", .dark = "#1b1057", .pill = "#ffe5f5" },
	.{ .name = "lagoon", .top = "#a0fff0", .low = "#1fb5d6", .spot = "#2a63e6", .dark = "#00243f", .pill = "#d6fffa" },
	.{ .name = "berry", .top = "#ff9ec0", .low = "#b52d9c", .spot = "#6a22cf", .dark = "#2b0033", .pill = "#ffe1ec" },
	.{ .name = "pearl", .top = "#ffffff", .low = "#c3cbdc", .spot = "#a9a4dd", .dark = "#1a1c2b", .pill = "#f7f8fc" },
	.{ .name = "graphite", .top = "#c9cfda", .low = "#6d7688", .spot = "#4c5268", .dark = "#0c0e16", .pill = "#e6e9ef" },
	.{ .name = "midnight", .top = "#4a5ac9", .low = "#1a1c5e", .spot = "#4a22a0", .dark = "#e8ecff", .pill = "#1c1d45" },
};

const bubbles = [_]Bubble{
	.{ .name = "white", .say = "#ffffff", .ink = "#101010" },
	.{ .name = "green", .say = "#3fd467", .ink = "#04140a" },
	.{ .name = "pink", .say = "#ff9ccb", .ink = "#36061d" },
	.{ .name = "yellow", .say = "#ffd84a", .ink = "#2b2000" },
	.{ .name = "violet", .say = "#bda6ff", .ink = "#170a3d" },
};

fn names(comptime list: anytype) [list.len][]const u8 {
	var out: [list.len][]const u8 = undefined;
	for (list, 0..) |item, index| out[index] = item.name;
	return out;
}

pub const scheme_names = names(schemes);
pub const bubble_names = names(bubbles);

fn pick(comptime T: type, list: []const T, name: []const u8) ?*const T {
	for (list) |*item| if (std.ascii.eqlIgnoreCase(item.name, name)) return item;
	return null;
}

pub const Look = struct {
	scheme: *const Scheme = &schemes[0],
	bubble: *const Bubble = &bubbles[0],

	pub fn of(scheme: []const u8, bubble: []const u8) Look {
		return .{ .scheme = pick(Scheme, &schemes, scheme) orelse &schemes[0], .bubble = pick(Bubble, &bubbles, bubble) orelse &bubbles[0] };
	}

	pub fn render(self: Look, writer: *std.Io.Writer) !void {
		try writer.print("{f}", .{std.json.fmt(.{
			.scheme = self.scheme.name,
			.top = self.scheme.top,
			.low = self.scheme.low,
			.spot = self.scheme.spot,
			.dark = self.scheme.dark,
			.pill = self.scheme.pill,
			.bubble = self.bubble.name,
			.say = self.bubble.say,
			.ink = self.bubble.ink,
			.mark = if (self.bubble != &bubbles[0]) self.bubble.say else self.scheme.low,
			.tinted = self.bubble != &bubbles[0],
		}, .{})});
	}
};

pub fn known(name: []const u8, list: []const []const u8) ?[]const u8 {
	for (list) |item| if (std.ascii.eqlIgnoreCase(item, name)) return item;
	return null;
}

test "every colour reads as one and an unknown name falls back" {
	const color = @import("../../lib/text/color.zig");
	for (schemes) |scheme| inline for (.{ "top", "low", "spot", "dark", "pill" }) |key| try std.testing.expect(color.parse(@field(scheme, key)) != null);
	for (bubbles) |bubble| try std.testing.expect(color.parse(bubble.say) != null and color.parse(bubble.ink) != null);
	try std.testing.expectEqualStrings("mint", Look.of("Mint", "").scheme.name);
	try std.testing.expectEqualStrings("violet", Look.of("plaid", "").scheme.name);
	try std.testing.expectEqualStrings("white", Look.of("", "plaid").bubble.name);
}
