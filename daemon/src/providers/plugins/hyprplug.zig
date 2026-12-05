const std = @import("std");
const hypr = @import("../../lib/desktop/hypr.zig");
const proc = @import("../../lib/sys/proc.zig");

pub const Entry = struct {
	id: []const u8,
	out: []const u8,
	provides: []const []const u8,
};

pub fn live(io: std.Io, allocator: std.mem.Allocator, entries: []const Entry, hyprland: []const u8, require_env: bool) usize {
	if (entries.len == 0) return 0;

	const signature = hypr.findSignature(io, allocator) catch return 0;
	defer allocator.free(signature);

	if (require_env) {
		const current = proc.env(io, allocator, "HYPRLAND_INSTANCE_SIGNATURE") orelse return 0;
		if (!std.mem.eql(u8, current, signature)) return 0;
	}

	const list = hypr.ctl(io, allocator, &.{ "plugin", "list" }) catch return 0;
	defer list.deinit(allocator);
	if (list.code != 0) return 0;

	const running = hypr.ctl(io, allocator, &.{"version"}) catch return 0;
	defer running.deinit(allocator);
	if (running.code != 0) return 0;

	const version = runningVersion(running.out) orelse return 0;
	if (!std.mem.eql(u8, version, hyprland)) return 0;

	var count: usize = 0;

	for (entries) |entry| {
		if (std.mem.indexOf(u8, list.out, entry.id) != null) continue;

		for (entry.provides) |item| {
			if (!std.mem.endsWith(u8, item, ".so") and !std.mem.endsWith(u8, item, ".bin")) continue;

			const binary = std.fmt.allocPrint(allocator, "{s}/{s}", .{ entry.out, item }) catch continue;
			const result = hypr.ctl(io, allocator, &.{ "plugin", "load", binary }) catch {
				allocator.free(binary);
				continue;
			};
			if (result.code == 0) count += 1;
			result.deinit(allocator);
			allocator.free(binary);
		}
	}

	return count;
}

fn runningVersion(out: []const u8) ?[]const u8 {
	const text = std.mem.trim(u8, out, " \t\r\n");
	if (!std.mem.startsWith(u8, text, "Hyprland ")) return null;

	const rest = text["Hyprland ".len..];
	const end = std.mem.indexOfAny(u8, rest, " \t\r\n") orelse rest.len;
	if (end == 0) return null;

	return rest[0..end];
}

test "a hyprctl version line yields the running version" {
	const line = "Hyprland 0.57.2 built from branch v0.57.2 at commit abc clean\nDate: Mon Nov 9\n";
	try std.testing.expectEqualStrings("0.57.2", runningVersion(line).?);
	try std.testing.expect(runningVersion("no version here") == null);
	try std.testing.expect(runningVersion("Hyprland ") == null);
}
