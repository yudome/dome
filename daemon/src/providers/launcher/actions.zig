const std = @import("std");
const exec = @import("../../lib/sys/exec.zig");
const proc = @import("../../lib/sys/proc.zig");
const environ = @import("../../lib/sys/environ.zig");
const Settings = @import("../../services/settings.zig").Settings;

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Kind = enum { none, app, win, clip, saved, open, emoji, caff, calc };

pub const Route = struct { kind: Kind, arg: []const u8 = "" };

const prefixes = [_]struct { prefix: []const u8, kind: Kind }{
	.{ .prefix = "app:", .kind = .app },
	.{ .prefix = "win:", .kind = .win },
	.{ .prefix = "clip:", .kind = .clip },
	.{ .prefix = "saved:", .kind = .saved },
	.{ .prefix = "file:", .kind = .open },
	.{ .prefix = "web:", .kind = .open },
	.{ .prefix = "emoji:", .kind = .emoji },
	.{ .prefix = "caff:", .kind = .caff },
};

pub fn route(id: []const u8) Route {
	if (id.len == 0) return .{ .kind = .none };

	for (prefixes) |entry| {
		if (!std.mem.startsWith(u8, id, entry.prefix)) continue;

		const arg = id[entry.prefix.len..];
		return .{ .kind = entry.kind, .arg = if (entry.kind == .app) id else arg };
	}

	if (std.mem.eql(u8, id, "calc")) return .{ .kind = .calc };

	return .{ .kind = .none };
}

pub const Keep = union(enum) { on, off, span: i64 };

pub fn parseKeep(arg: []const u8) ?Keep {
	if (std.mem.eql(u8, arg, "on")) return .on;
	if (std.mem.eql(u8, arg, "off")) return .off;
	return .{ .span = std.fmt.parseInt(i64, arg, 10) catch return null };
}

pub fn signalFrom(text: []const u8, fallback: u32) u32 {
	return std.fmt.parseInt(u32, std.mem.trimStart(u8, text, "-"), 10) catch fallback;
}

pub fn killProcess(io: Io, allocator: Allocator, pid: i32) void {
	if (pid <= 0) return;

	var signal: u32 = @backingInt(std.posix.SIG.KILL);

	if (Settings.load(io, allocator)) |cfg| {
		defer cfg.deinit();

		if (cfg.text("procKillSignal", allocator)) |text| {
			defer allocator.free(text);

			signal = signalFrom(text, signal);
		}
	}

	_ = std.posix.kill(pid, @fromBackingInt(@intCast(signal))) catch {};
}

pub fn power(io: Io, allocator: Allocator, index: usize) void {
	const cfg = Settings.load(io, allocator) orelse return;
	defer cfg.deinit();

	const command = cfg.cell("powerActions", index, "command", allocator) orelse return;
	defer allocator.free(command);
	var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	const own = std.fs.path.dirname(proc.selfExe(io, &buffer)) orelse ".";
	exec.detach(io, &.{ "sh", "-c", "PATH=\"$0:$PATH\"; eval \"$1\"", own, command }) catch {};
}

pub fn openUrl(io: Io, url: []const u8) void {
	if (url.len == 0) return;

	exec.detach(io, &.{ "xdg-open", url }) catch {};
}

pub fn runShell(io: Io, line: []const u8) void {
	exec.detach(io, &.{ "sh", "-c", line }) catch {};
}

test "route maps an id to its action and argument" {
	try std.testing.expectEqual(Kind.none, route("").kind);
	try std.testing.expectEqual(Kind.none, route("zzz:1").kind);
	try std.testing.expectEqualStrings("app:foot", route("app:foot").arg);
	try std.testing.expectEqualStrings("0x1", route("win:0x1").arg);
	try std.testing.expectEqual(Kind.open, route("file:/a/b").kind);
	try std.testing.expectEqualStrings("https://x", route("web:https://x").arg);
	try std.testing.expectEqual(Kind.calc, route("calc").kind);
	try std.testing.expectEqualStrings("on", route("caff:on").arg);
}

test "keep awake arguments parse" {
	try std.testing.expectEqual(Keep.on, parseKeep("on").?);
	try std.testing.expectEqual(Keep.off, parseKeep("off").?);
	try std.testing.expectEqual(Keep{ .span = 30 }, parseKeep("30").?);
	try std.testing.expect(parseKeep("soon") == null);
}

test "kill signal strips dashes and falls back" {
	try std.testing.expectEqual(@as(u32, 15), signalFrom("-15", 9));
	try std.testing.expectEqual(@as(u32, 9), signalFrom("TERM", 9));
}

