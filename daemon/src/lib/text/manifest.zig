const std = @import("std");
const configmod = @import("../config/config.zig");
const proc = @import("../sys/proc.zig");
const colormod = @import("color.zig");
const validId = @import("ident.zig").validId;

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const manifest_keys = [_][]const u8{ "id", "kind", "version", "requires", "build", "provides" };
const transition_keys = [_][]const u8{ "duration", "easing", "ink_at" };
const shell_keys = [_][]const u8{ "at", "text" };
const wallpaper_keys = [_][]const u8{ "engine", "command", "atlas", "title", "ink", "settle", "ease", "curve" };

pub const Kind = enum { hypr, theme, shell, app, zsh, daemon, transition, wallpaper };
pub const atlases = [_][]const u8{ "ascii8", "mono" };

pub const Corner = enum { @"top-left", @"top-right", @"bottom-left", @"bottom-right" };

pub const Wallpaper = struct {
	id: []const u8,
	dir: []const u8,
	command: []const []const u8,
	atlas: []const u8,
	title: []const u8,
	ink: []const u8,
	preview: []const u8,
	settle_ms: ?i64 = null,
	ease_ms: ?i64 = null,
	curve: ?f64 = null,
};

pub const Manifest = struct {
	id: []const u8,
	kind: Kind,
	version: []const u8,
	build: []const u8,
	provides: []const []const u8,
	hyprland: []const u8,
	duration_ms: i64 = 0,
	easing: [4]f32 = default_easing,
	ink_at: f32 = 0.5,
	command: []const []const u8 = &.{},
	atlas: []const u8 = "",
	title: []const u8 = "",
	ink: []const u8 = "",
	settle_ms: ?i64 = null,
	ease_ms: ?i64 = null,
	curve: ?f64 = null,
	at: Corner = .@"bottom-left",
	text: []const u8 = "",
};

pub const default_easing: [4]f32 = .{ 0.25, 0.1, 0.25, 1.0 };

pub fn optionalInt(cfg: configmod.Config, key: []const u8, min: i64, max: i64) !?i64 {
	const value = cfg.direct(key) orelse return null;
	const number = switch (value) {
		.integer => |n| n,
		else => return error.BadManifest,
	};
	if (number < min or number > max) return error.BadManifest;
	return number;
}

/// `yudaemond plugin manifest <dir>`: the manifest as the loader reads it, `theme` holding a theme's
/// `theme.toml`, or `{ok:false,error}` with the reason the loader would give.
pub fn manifestJson(io: Io, arena: Allocator, dir: []const u8) ![]u8 {
	const body = proc.readFile(io, arena, try std.fs.path.join(arena, &.{ dir, "plugin.toml" })) catch
		return std.fmt.allocPrint(arena, "{f}", .{std.json.fmt(.{ .ok = false, .@"error" = "missing plugin.toml" }, .{})});
	manifest_reason = "";
	const manifest = parseManifest(arena, std.fs.path.basename(dir), body) catch |err|
		return std.fmt.allocPrint(arena, "{f}", .{std.json.fmt(.{ .ok = false, .@"error" = if (manifest_reason.len > 0) manifest_reason else @errorName(err) }, .{})});

	var out: std.Io.Writer.Allocating = .init(arena);
	const w = &out.writer;
	try w.print("{{\"ok\":true,\"id\":{f},\"kind\":\"{s}\",\"version\":{f},\"build\":{f},\"provides\":{f},\"hyprland\":{f},\"command\":{f},\"atlas\":{f}", .{
		std.json.fmt(manifest.id, .{}),             @tagName(manifest.kind),
		std.json.fmt(manifest.version, .{}),        std.json.fmt(manifest.build, .{}),
		std.json.fmt(manifest.provides, .{}),       std.json.fmt(manifest.hyprland, .{}),
		std.json.fmt(manifest.command, .{}),        std.json.fmt(manifest.atlas, .{}),
	});
	if (manifest.kind == .theme) {
		try w.writeAll(",\"theme\":");
		const theme = proc.readFile(io, arena, try std.fs.path.join(arena, &.{ dir, "theme.toml" })) catch "";
		if (configmod.Config.parse(arena, theme)) |cfg| try configmod.writeJson(w, .{ .table = cfg.root }) else |_| try w.writeAll("null");
	}
	try w.writeAll("}");
	return out.written();
}

/// Why the last `parseManifest` on this thread failed.
pub threadlocal var manifest_reason: []const u8 = "";

pub fn reject(err: anyerror, why: []const u8) anyerror {
	manifest_reason = why;
	return err;
}

pub fn parseManifest(arena: Allocator, folder: []const u8, body: []const u8) !Manifest {
	const cfg = configmod.Config.parse(arena, body) catch return reject(error.BadManifest, "plugin.toml is not valid TOML");

	const kind_text = cfg.string("kind", arena) orelse return reject(error.BadManifest, "kind is missing");
	const kind = std.meta.stringToEnum(Kind, kind_text) orelse return reject(error.UnknownKind, "unknown kind");

	for (cfg.root.entries.items) |entry| {
		var known = false;
		for (manifest_keys) |key| {
			if (std.mem.eql(u8, entry.key, key)) known = true;
		}
		const extra: []const []const u8 = switch (kind) {
			.transition => &transition_keys,
			.wallpaper => &wallpaper_keys,
			.shell => &shell_keys,
			else => &.{},
		};
		for (extra) |key| {
			if (std.mem.eql(u8, entry.key, key)) known = true;
		}
		if (!known) return reject(error.BadManifest, "unknown manifest key");
	}

	const id = cfg.string("id", arena) orelse return reject(error.BadManifest, "id is missing");
	if (!validId(id) or !std.mem.eql(u8, id, folder)) return reject(error.BadId, "id must match ^_?[a-z][a-z0-9-]*$ and the folder name");

	const version = cfg.string("version", arena) orelse return reject(error.BadManifest, "version is missing");
	if (version.len == 0) return reject(error.BadManifest, "version is empty");

	if (kind == .shell) {
		if (cfg.direct("build") != null or cfg.direct("provides") != null or cfg.direct("requires") != null) return reject(error.BadManifest, "shell plugins take no build, provides or requires");

		const text = cfg.string("text", arena) orelse "";
		if (text.len == 0 or text.len > 200) return reject(error.BadManifest, "text must be 1..200 bytes");

		const at = std.meta.stringToEnum(Corner, cfg.string("at", arena) orelse "bottom-left") orelse return reject(error.BadManifest, "at must be top-left, top-right, bottom-left or bottom-right");

		return .{ .id = id, .kind = kind, .version = version, .build = "", .provides = &.{}, .hyprland = "", .at = at, .text = text };
	}

	if (kind == .wallpaper) {
		if (cfg.direct("build") != null or cfg.direct("provides") != null or cfg.direct("requires") != null) return reject(error.BadManifest, "wallpaper plugins take no build, provides or requires");

		const engine = cfg.string("engine", arena) orelse return reject(error.BadManifest, "engine is missing");
		if (!std.mem.eql(u8, engine, "terminal")) return reject(error.BadManifest, "engine must be \"terminal\"");

		const raw = switch (cfg.direct("command") orelse return reject(error.BadManifest, "command is missing")) {
			.array => |items| items,
			else => return reject(error.BadManifest, "command must be an array"),
		};
		const command = cfg.strings("command", arena) catch return reject(error.BadManifest, "command must be an array of strings only");
		if (command.len == 0 or command.len != raw.len) return reject(error.BadManifest, "command must be a non-empty array of strings only");
		for (command) |arg| {
			if (arg.len == 0 or std.mem.indexOfScalar(u8, arg, 0) != null) return reject(error.BadManifest, "command arguments must be non-empty");
		}

		const atlas = cfg.string("atlas", arena) orelse "ascii8";
		for (atlases) |known| {
			if (std.mem.eql(u8, atlas, known)) break;
		} else return reject(error.BadManifest, "atlas is not a known glyph set");

		const ink = cfg.string("ink", arena) orelse "";
		if (ink.len > 0 and (ink[0] != '#' or colormod.parse(ink) == null)) return reject(error.BadManifest, "ink must be #rrggbb");

		const settle = try optionalInt(cfg, "settle", 0, 60_000);
		const ease = try optionalInt(cfg, "ease", 0, 10_000);
		var curve: ?f64 = null;
		if (cfg.direct("curve")) |value| {
			const number: f64 = switch (value) {
				.integer => |n| @floatFromInt(n),
				.float => |n| n,
				else => return reject(error.BadManifest, "curve must be a number"),
			};
			if (number < 1 or number > 8) return reject(error.BadManifest, "curve must be in 1..8");
			curve = number;
		}

		return .{
			.id = id,
			.kind = kind,
			.version = version,
			.build = "",
			.provides = &.{},
			.hyprland = "",
			.command = command,
			.atlas = atlas,
			.title = cfg.string("title", arena) orelse id,
			.ink = ink,
			.settle_ms = settle,
			.ease_ms = ease,
			.curve = curve,
		};
	}

	if (kind == .transition) {
		if (cfg.direct("build") != null or cfg.direct("provides") != null or cfg.direct("requires") != null) return reject(error.BadManifest, "transition plugins take no build, provides or requires");

		const duration = cfg.integer("duration", 0);
		if (duration <= 0 or duration > 10000) return reject(error.BadManifest, "duration must be 1..10000 ms");

		const ink_at = cfg.number("ink_at", 0.5);
		if (ink_at < 0 or ink_at > 1) return reject(error.BadManifest, "ink_at must be in 0..1");

		var easing = default_easing;
		if (cfg.direct("easing") != null) {
			const raw = cfg.floats("easing", arena) catch return reject(error.BadManifest, "easing must be four cubic-bezier numbers");
			if (raw.len != 4 or raw[0] < 0 or raw[0] > 1 or raw[2] < 0 or raw[2] > 1) return reject(error.BadManifest, "easing x1 and x2 must be in 0..1");
			for (raw, 0..) |value, index| easing[index] = @floatCast(value);
		}

		return .{
			.id = id,
			.kind = kind,
			.version = version,
			.build = "",
			.provides = &.{},
			.hyprland = "",
			.duration_ms = duration,
			.easing = easing,
			.ink_at = @floatCast(ink_at),
		};
	}

	const build = cfg.string("build", arena) orelse "";
	if (cfg.direct("build") != null and build.len == 0) return reject(error.BadManifest, "build must be a non-empty command string when set");

	const provides_raw = try cfg.strings("provides", arena);
	if (provides_raw.len == 0) return reject(error.BadManifest, "provides must be a non-empty array");

	const provides = try arena.alloc([]const u8, provides_raw.len);
	for (provides_raw, 0..) |item, index| {
		if (item.len == 0 or item[0] == '/' or std.mem.indexOf(u8, item, "..") != null) return reject(error.BadManifest, "provides entry escapes the build dir");
		provides[index] = item;
	}

	var hyprland: []const u8 = "";
	if (cfg.direct("requires")) |value| {
		const table = switch (value) {
			.table => |inner| inner,
			else => return reject(error.BadManifest, "requires must be a table"),
		};

		for (table.entries.items) |entry| {
			if (!std.mem.eql(u8, entry.key, "hyprland")) return reject(error.BadManifest, "unknown requirement");
			hyprland = switch (entry.value) {
				.string => |text| try arena.dupe(u8, text),
				else => return reject(error.BadManifest, "requires.hyprland must be a string"),
			};
		}
	}

	return .{
		.id = id,
		.kind = kind,
		.version = version,
		.build = build,
		.provides = provides,
		.hyprland = hyprland,
	};
}

test "a manifest names why it was rejected" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	try std.testing.expectError(error.BadManifest, parseManifest(arena.allocator(), "x", "kind = \"app\"\nid = \"x\"\nversion = \"1\"\nbogus = 1\n"));
	try std.testing.expectEqualStrings("unknown manifest key", manifest_reason);
}
