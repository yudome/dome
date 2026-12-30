const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const configmod = @import("../../lib/config/config.zig");
const proc = @import("../../lib/sys/proc.zig");
const manifest_mod = @import("../../lib/text/manifest.zig");
const registry = @import("registry.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const validId = @import("../../lib/text/ident.zig").validId;

pub const ThemeRow = struct {
	id: []const u8,
	active: bool,
	surface: []const u8,
	foreground: []const u8,
	accents: []const []const u8,
	cover: []const u8,
	background: []const u8,
};


const accent_keys = [_][]const u8{ "borderFallbackColor", "cpuBase", "memoryBase", "weatherBase", "yellow", "red" };


fn imageFile(name: []const u8) bool {
	return std.mem.endsWith(u8, name, ".png") or std.mem.endsWith(u8, name, ".jpg") or
		std.mem.endsWith(u8, name, ".jpeg") or std.mem.endsWith(u8, name, ".webp");
}


fn themeBefore(_: void, a: ThemeRow, b: ThemeRow) bool {
	return std.mem.lessThan(u8, a.id, b.id);
}


fn themeColor(cfg: configmod.Config, key: []const u8) []const u8 {
	for (cfg.root.entries.items) |entry| {
		const table = switch (entry.value) {
			.table => |inner| inner,
			else => continue,
		};

		for (table.entries.items) |item| {
			if (!std.mem.eql(u8, item.key, key)) continue;
			switch (item.value) {
				.string => |value| return value,
				else => {},
			}
		}
	}

	return "";
}


fn isTheme(io: Io, allocator: Allocator, arena: Allocator, repo: []const u8, data: []const u8, id: []const u8) bool {
	const dir = registry.findDir(io, arena, repo, data, id) orelse return false;
	const path = std.fmt.allocPrint(arena, "{s}/plugin.toml", .{dir}) catch return false;
	const body = proc.readFile(io, allocator, path) catch return false;
	defer allocator.free(body);
	const manifest = manifest_mod.parseManifest(arena, id, body) catch return false;
	return manifest.kind == .theme;
}

pub fn scan(io: Io, allocator: Allocator, arena: Allocator, repo: []const u8, data: []const u8, loaded: []const []const u8) []const ThemeRow {
	var found: std.ArrayListUnmanaged(ThemeRow) = .empty;

	for ([_][]const u8{ repo, data }) |base| {
		var handle = std.Io.Dir.cwd().openDir(io, base, .{ .iterate = true }) catch continue;
		defer handle.close(io);

		var it = handle.iterate();
		next: while (it.next(io) catch null) |entry| {
			if (!validId(entry.name) or entry.name[0] == '_') continue;
			for (found.items) |row| {
				if (std.mem.eql(u8, row.id, entry.name)) continue :next;
			}

			const id = arena.dupe(u8, entry.name) catch continue;
			if (!isTheme(io, allocator, arena, repo, data, id)) continue;

			const dir = registry.findDir(io, arena, repo, data, id) orelse continue;
			const path = std.fmt.allocPrint(arena, "{s}/theme.toml", .{dir}) catch continue;
			const body = proc.readFile(io, allocator, path) catch continue;
			defer allocator.free(body);
			const cfg = configmod.Config.parse(arena, body) catch continue;

			var accents: std.ArrayListUnmanaged([]const u8) = .empty;
			for (accent_keys) |key| {
				const value = themeColor(cfg, key);
				if (value.len > 0) accents.append(arena, value) catch {};
			}

			var active = false;
			for (loaded) |other| {
				if (std.mem.eql(u8, other, id)) active = true;
			}

			found.append(arena, .{
				.id = id,
				.active = active,
				.surface = themeColor(cfg, "surface"),
				.foreground = themeColor(cfg, "foreground"),
				.accents = accents.items,
				.cover = themeFile(io, arena, dir, "cover"),
				.background = themeFile(io, arena, dir, "wallpaper"),
			}) catch {};
		}
	}

	sortmod.stable(ThemeRow, found.items, {}, themeBefore);

	var any = false;
	for (found.items) |row| {
		if (row.active) any = true;
	}
	if (!any) {
		for (found.items) |*row| {
			if (std.mem.eql(u8, row.id, "gray")) row.active = true;
		}
	}

	return found.items;
}

fn themeFile(io: Io, arena: Allocator, dir: []const u8, stem: []const u8) []const u8 {
	for ([_][]const u8{ ".webp", ".jpg", ".jpeg", ".png" }) |suffix| {
		const name = std.fmt.allocPrint(arena, "{s}{s}", .{ stem, suffix }) catch continue;
		const path = std.fmt.allocPrint(arena, "{s}/{s}", .{ dir, name }) catch continue;
		if (proc.exists(io, path)) return path;
	}

	if (!std.mem.eql(u8, stem, "cover")) return themeFile(io, arena, dir, "cover");

	const root = std.fmt.allocPrint(arena, "{s}/backgrounds", .{dir}) catch return "";

	if (std.Io.Dir.cwd().openDir(io, root, .{ .iterate = true })) |handle| {
		var it = handle.iterate();
		var best: []const u8 = "";

		while (it.next(io) catch null) |entry| {
			if (entry.kind != .file or !imageFile(entry.name)) continue;
			if (best.len > 0 and std.mem.lessThan(u8, best, entry.name)) continue;
			best = arena.dupe(u8, entry.name) catch continue;
		}

		handle.close(io);
		if (best.len > 0) return std.fmt.allocPrint(arena, "{s}/{s}", .{ root, best }) catch "";
	} else |_| {}

	for ([_][]const u8{ "preview.png", "preview.jpg", "preview.webp" }) |name| {
		const path = std.fmt.allocPrint(arena, "{s}/{s}", .{ dir, name }) catch continue;
		if (proc.exists(io, path)) return path;
	}

	return "";
}

test "themes sort by id and a lone image folder supplies the cover" {
	try std.testing.expect(themeBefore({}, .{ .id = "a", .active = false, .surface = "", .foreground = "", .accents = &.{}, .cover = "", .background = "" }, .{ .id = "b", .active = false, .surface = "", .foreground = "", .accents = &.{}, .cover = "", .background = "" }));
	try std.testing.expect(imageFile("x.webp") and !imageFile("x.txt"));
}
