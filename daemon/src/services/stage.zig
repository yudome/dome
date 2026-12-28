//! A virtual monitor for whoever uses this computer from afar.
const std = @import("std");
const hypr = @import("../lib/desktop/hypr.zig");
const json = @import("../lib/text/json.zig");
const exec = @import("../lib/sys/exec.zig");
const proc = @import("../lib/sys/proc.zig");
const sock = @import("../lib/sys/sock.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

/// The one raised while the real screens are hidden, and the one raised when no monitor is lit.
pub const name = "DOME";
pub const spare = "DOME-2";
/// Hyprland's own when there is no monitor at all. Nothing is drawn on it.
const nothing = "FALLBACK";
const patience_ms = 2_000;

pub const Size = struct {
	w: i64,
	h: i64,

	pub fn of(w: i64, h: i64) Size {
		return .{ .w = side(w, 1920, 640, 7680), .h = side(h, 1080, 480, 4320) };
	}

	fn side(asked: i64, usual: i64, least: i64, most: i64) i64 {
		return if (asked <= 0) usual else std.math.clamp(asked, least, most) & ~@as(i64, 1);
	}
};

pub fn there(io: Io, allocator: Allocator, which: []const u8) !bool {
	var arena: std.heap.ArenaAllocator = .init(allocator);
	defer arena.deinit();
	const all = try json.parse(arena.allocator(), try hypr.request(io, arena.allocator(), "j/monitors"));
	for (json.list(all.value)) |monitor| if (std.mem.eql(u8, json.textAt(monitor, "name"), which)) return true;
	return false;
}

/// Adds the monitor and brings every workspace over. The script that takes them back is the caller's.
pub fn raise(io: Io, allocator: Allocator, which: []const u8, size: Size) ![]u8 {
	var arena: std.heap.ArenaAllocator = .init(allocator);
	defer arena.deinit();
	const a = arena.allocator();
	if (!try there(io, a, which)) try run(io, a, &.{ "output", "create", "headless", which });
	errdefer strike(io, allocator, which, "") catch {};
	try run(io, a, &.{ "eval", try std.fmt.allocPrint(a, "hl.monitor({{ output = \"{s}\", mode = \"{d}x{d}@60\", position = \"auto\", scale = 1 }})", .{ which, size.w, size.h }) });
	var waited: u32 = 0;
	while (!try there(io, a, which)) : (waited += 20) {
		if (waited > patience_ms) return error.NoMonitor;
		try io.sleep(.fromMilliseconds(20), .awake);
	}
	const all = try json.parse(a, try hypr.request(io, a, "j/workspaces"));
	const back = try moves(allocator, json.list(all.value), which, null);
	errdefer allocator.free(back);
	const over = try moves(a, json.list(all.value), which, which);
	try run(io, a, &.{ "eval", try std.fmt.allocPrint(a, "{s}hl.dispatch(hl.dsp.focus({{ monitor = \"{s}\" }}))", .{ over, which }) });
	return back;
}

pub fn strike(io: Io, allocator: Allocator, which: []const u8, back: []const u8) !void {
	var arena: std.heap.ArenaAllocator = .init(allocator);
	defer arena.deinit();
	if (back.len > 0) run(io, arena.allocator(), &.{ "eval", back }) catch {};
	try run(io, arena.allocator(), &.{ "output", "remove", which });
}

/// The wanted monitor when it is lit, else the focused one, else any. Null when all are off or there is none.
pub fn lit(monitors: []const json.Value, wanted: []const u8, except: []const u8) ?[]const u8 {
	var found: ?[]const u8 = null;
	for (monitors) |monitor| {
		const own = json.textAt(monitor, "name");
		if (!json.flag(monitor, "dpmsStatus") or json.flag(monitor, "disabled") or std.mem.eql(u8, own, except) or std.mem.eql(u8, own, nothing)) continue;
		if (std.mem.eql(u8, own, wanted)) return own;
		if (found == null or json.flag(monitor, "focused")) found = own;
	}
	return found;
}

/// The spare monitor. A process of its own takes it down when its line closes, so also after its owner was killed.
pub const Spare = struct {
	child: std.process.Child,

	pub fn start(io: Io, allocator: Allocator, size: Size) !Spare {
		var buffer: [Io.Dir.max_path_bytes]u8 = undefined;
		var self: Spare = .{ .child = try exec.spawn(io, .{ .argv = &.{ proc.selfExe(io, &buffer), "spare" }, .stdin = .pipe, .stdout = .ignore, .stderr = .ignore }) };
		errdefer self.end(io);
		const back = try raise(io, allocator, spare, size);
		defer allocator.free(back);
		try sock.writeAll(self.child.stdin.?.handle, back);
		return self;
	}

	pub fn end(self: *Spare, io: Io) void {
		if (self.child.stdin) |line| line.close(io);
		self.child.stdin = null;
		_ = self.child.wait(io) catch {};
	}
};

pub fn command(io: Io, allocator: Allocator) !void {
	var back: std.ArrayList(u8) = .empty;
	defer back.deinit(allocator);
	var buffer: [4096]u8 = undefined;
	while (true) {
		const got = try std.posix.read(0, &buffer);
		if (got == 0) break;
		try back.appendSlice(allocator, buffer[0..got]);
	}
	if (try there(io, allocator, spare)) try strike(io, allocator, spare, back.items);
}

fn run(io: Io, a: Allocator, args: []const []const u8) !void {
	const done = try hypr.ctl(io, a, args);
	if (done.code != 0 or !std.mem.startsWith(u8, done.out, "ok")) return error.NotSwitched;
}

fn moves(a: Allocator, workspaces: []const json.Value, which: []const u8, to: ?[]const u8) ![]u8 {
	var out: Io.Writer.Allocating = .init(a);
	errdefer out.deinit();
	for (workspaces) |workspace| {
		const label = json.textAt(workspace, "name");
		const home = json.textAt(workspace, "monitor");
		if (std.mem.startsWith(u8, label, "special") or std.mem.eql(u8, home, which)) continue;
		const id = json.integer(json.field(workspace, "id"));
		try out.writer.writeAll("hl.dispatch(hl.dsp.workspace.move({ workspace = ");
		if (id > 0) try out.writer.print("{d}", .{id}) else try quote(&out.writer, label, "name:");
		try out.writer.writeAll(", monitor = ");
		try quote(&out.writer, to orelse home, "");
		try out.writer.writeAll(" })) ");
	}
	return out.toOwnedSlice();
}

fn quote(writer: *Io.Writer, text: []const u8, before: []const u8) !void {
	try writer.print("\"{s}", .{before});
	for (text) |byte| if (std.ascii.isAlphanumeric(byte) or byte >= 0x80) try writer.writeByte(byte) else try writer.print("\\{d:0>3}", .{byte});
	try writer.writeByte('"');
}

test "a size is even and within bounds" {
	try std.testing.expectEqual(Size{ .w = 1920, .h = 1080 }, Size.of(0, -4));
	try std.testing.expectEqual(Size{ .w = 1500, .h = 480 }, Size.of(1501, 9));
}

test "workspaces come over and know the way back, whatever they are called" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const all = (try json.parse(a, "[{\"id\":2,\"name\":\"2\",\"monitor\":\"DP1\"},{\"id\":-1337,\"name\":\"a\\\" x\",\"monitor\":\"DP1\"},{\"id\":-99,\"name\":\"special\",\"monitor\":\"DP1\"},{\"id\":3,\"name\":\"3\",\"monitor\":\"DOME\"}]")).value;
	try std.testing.expectEqualStrings("hl.dispatch(hl.dsp.workspace.move({ workspace = 2, monitor = \"DOME\" })) hl.dispatch(hl.dsp.workspace.move({ workspace = \"name:a\\034\\032x\", monitor = \"DOME\" })) ", try moves(a, json.list(all), name, name));
	try std.testing.expect(std.mem.find(u8, try moves(a, json.list(all), name, null), "workspace = 2, monitor = \"DP1\"") != null);
}

test "a dark monitor is not shown, and the wanted one comes first" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const all = json.list((try json.parse(arena.allocator(), "[{\"name\":\"A\",\"dpmsStatus\":true},{\"name\":\"B\",\"dpmsStatus\":true,\"focused\":true},{\"name\":\"C\",\"dpmsStatus\":false}]")).value);
	try std.testing.expectEqualStrings("A", lit(all, "A", spare).?);
	try std.testing.expectEqualStrings("B", lit(all, "", spare).?);
	try std.testing.expectEqualStrings("B", lit(all, "C", spare).?);
	try std.testing.expectEqualStrings("A", lit(all, "B", "B").?);
	try std.testing.expectEqual(@as(?[]const u8, null), lit(all[2..], "C", spare));
	try std.testing.expectEqual(@as(?[]const u8, null), lit(&.{}, "", spare));
	const none = json.list((try json.parse(arena.allocator(), "[{\"name\":\"FALLBACK\",\"dpmsStatus\":true}]")).value);
	try std.testing.expectEqual(@as(?[]const u8, null), lit(none, "", ""));
}
