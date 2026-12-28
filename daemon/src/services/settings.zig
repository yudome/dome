const std = @import("std");
const configmod = @import("../lib/config/config.zig");
const color = @import("../lib/text/color.zig");
const hookmod = @import("../lib/sys/hook.zig");
const json = @import("../lib/text/json.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Loader = *const fn (Io, Allocator) anyerror!configmod.Config;

pub const Hook = hookmod.Hook;

pub const Save = struct {
	ctx: *anyopaque,
	run: *const fn (ctx: *anyopaque, allocator: Allocator, key: []const u8, value: json.Value) anyerror!void,
};

var loader: Loader = configmod.Config.load;
var hooks: [8]Hook = undefined;
var hook_count: usize = 0;

pub fn use(next: Loader) void {
	loader = next;
}

pub fn onChange(hook: Hook) void {
	if (hook_count == hooks.len) return;
	hooks[hook_count] = hook;
	hook_count += 1;
}

pub fn notify() void {
	for (hooks[0..hook_count]) |hook| hook.run(hook.ctx);
}

pub const Settings = struct {
	cfg: configmod.Config,

	pub fn load(io: Io, allocator: Allocator) ?Settings {
		return .{ .cfg = loader(io, allocator) catch return null };
	}

	pub fn deinit(self: Settings) void {
		self.cfg.deinit();
	}

	pub fn int(self: Settings, key: []const u8, fallback: i64) i64 {
		return self.cfg.integer(key, fallback);
	}

	pub fn num(self: Settings, key: []const u8, fallback: f64) f64 {
		return self.cfg.number(key, fallback);
	}

	pub fn flag(self: Settings, key: []const u8, fallback: bool) bool {
		return self.cfg.boolean(key, fallback);
	}

	pub fn text(self: Settings, key: []const u8, allocator: Allocator) ?[]u8 {
		return self.cfg.string(key, allocator);
	}

	pub fn list(self: Settings, key: []const u8, allocator: Allocator) ![][]u8 {
		return self.cfg.strings(key, allocator);
	}

	pub fn cell(self: Settings, key: []const u8, index: usize, field: []const u8, allocator: Allocator) ?[]u8 {
		return self.cfg.tableString(key, index, field, allocator);
	}

	pub fn codes(self: Settings, key: []const u8, allocator: Allocator) ![]configmod.CodeRow {
		return self.cfg.codeTable(key, allocator);
	}

	pub fn ink(self: Settings, key: []const u8, fallback: color.Rgb) color.Rgb {
		return color.parse(self.cfg.color(key) orelse "") orelse fallback;
	}
};

fn stub(_: Io, allocator: Allocator) anyerror!configmod.Config {
	return configmod.Config.parse(allocator, "n = 3\nf = true\nname = \"x\"\nc = \"#102030\"\nl = [\"a\", \"b\"]\nrows = [{ command = \"go\" }]\n");
}

var fired: u32 = 0;

fn bump(ctx: *anyopaque) void {
	const count: *u32 = @ptrCast(@alignCast(ctx));
	count.* += 1;
}

test "typed reads through the injected loader and change hooks" {
	use(stub);
	defer use(configmod.Config.load);

	const s = Settings.load(std.testing.io, std.testing.allocator).?;
	defer s.deinit();

	try std.testing.expectEqual(@as(i64, 3), s.int("n", 0));
	try std.testing.expectEqual(@as(i64, 9), s.int("missing", 9));
	try std.testing.expect(s.flag("f", false));
	try std.testing.expectEqual(@as(f64, 3), s.num("n", 0));
	try std.testing.expectEqual(color.Rgb{ 0x10, 0x20, 0x30 }, s.ink("c", .{ 0, 0, 0 }));
	try std.testing.expectEqual(color.Rgb{ 1, 2, 3 }, s.ink("missing", .{ 1, 2, 3 }));

	const name = s.text("name", std.testing.allocator).?;
	defer std.testing.allocator.free(name);
	try std.testing.expectEqualStrings("x", name);

	const names = try s.list("l", std.testing.allocator);
	defer {
		for (names) |item| std.testing.allocator.free(item);
		std.testing.allocator.free(names);
	}
	try std.testing.expectEqual(@as(usize, 2), names.len);
	try std.testing.expectEqualStrings("b", names[1]);
	try std.testing.expectEqual(@as(usize, 0), (try s.list("missing", std.testing.allocator)).len);

	const command = s.cell("rows", 0, "command", std.testing.allocator).?;
	defer std.testing.allocator.free(command);
	try std.testing.expectEqualStrings("go", command);
	try std.testing.expect(s.cell("rows", 1, "command", std.testing.allocator) == null);
	try std.testing.expect(s.cell("rows", 0, "nope", std.testing.allocator) == null);

	const before = hook_count;
	defer hook_count = before;
	onChange(.{ .ctx = &fired, .run = bump });
	notify();
	try std.testing.expectEqual(@as(u32, 1), fired);
}
