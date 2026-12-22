const std = @import("std");
const proc = @import("../sys/proc.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const names = [_][]const u8{ "DESKTOP", "DOCUMENTS", "DOWNLOAD", "MUSIC", "PICTURES", "PUBLICSHARE", "TEMPLATES", "VIDEOS" };
const defaults = [_][]const u8{ "Desktop", "Documents", "Downloads", "Music", "Pictures", "Public", "Templates", "Videos" };

pub fn load(io: Io, arena: Allocator) []u8 {
	const path = std.fmt.allocPrint(arena, "{s}/user-dirs.dirs", .{proc.configHome(io, arena)}) catch return &.{};
	return proc.readFileOr(io, arena, path);
}

pub fn value(arena: Allocator, body: []const u8, home: []const u8, name: []const u8) !?[]const u8 {
	var found: ?[]const u8 = null;
	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |raw| {
		const line = std.mem.trim(u8, raw, " \t\r");
		if (!std.mem.startsWith(u8, line, "XDG_") or !std.mem.startsWith(u8, line[4..], name)) continue;
		if (!std.mem.startsWith(u8, line[4 + name.len ..], "_DIR=")) continue;
		const text = std.mem.trim(u8, line[4 + name.len + 5 ..], " \t\"");
		const full = if (std.mem.startsWith(u8, text, "$HOME")) try std.fmt.allocPrint(arena, "{s}{s}", .{ home, text[5..] }) else text;
		if (std.mem.startsWith(u8, full, "/")) found = if (full.len == 1) full else std.mem.trimEnd(u8, full, "/");
	}
	return found;
}

pub fn resolve(arena: Allocator, body: []const u8, home: []const u8, text: []const u8) ![]const u8 {
	if (text.len == 0 or std.mem.indexOfScalar(u8, text, 0) != null) return error.BadPath;
	if (text[0] == '/') return text;
	if (text[0] == '~') {
		if (text.len > 1 and text[1] != '/') return error.BadPath;
		return std.fmt.allocPrint(arena, "{s}{s}", .{ home, text[1..] });
	}
	if (text[0] != '$') return error.BadPath;
	const slash = std.mem.indexOfScalar(u8, text, '/') orelse text.len;
	const rest = text[slash..];
	if (std.mem.eql(u8, text[1..slash], "HOME")) return std.fmt.allocPrint(arena, "{s}{s}", .{ home, rest });
	for (names, defaults) |name, fallback| {
		if (!std.ascii.eqlIgnoreCase(name, text[1..slash])) continue;
		const dir = try value(arena, body, home, name) orelse try std.fmt.allocPrint(arena, "{s}/{s}", .{ home, fallback });
		if (std.mem.eql(u8, dir, home)) return error.FolderDisabled;
		return std.fmt.allocPrint(arena, "{s}{s}", .{ dir, rest });
	}
	return error.UnknownFolder;
}

test "folder names follow the user's own folders and a disabled one is refused" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const body = "# x\nXDG_DOWNLOAD_DIR=\"$HOME/Descargas\"\nXDG_DESKTOP_DIR=\"$HOME/\"\nXDG_MUSIC_DIR=\"/mnt/music\"\n";
	const good = [_][2][]const u8{ .{ "$DOWNLOAD/a b.pdf", "/home/u/Descargas/a b.pdf" }, .{ "$music", "/mnt/music" }, .{ "$VIDEOS", "/home/u/Videos" }, .{ "~/x", "/home/u/x" }, .{ "$HOME", "/home/u" }, .{ "/etc", "/etc" } };
	for (good) |pair| try std.testing.expectEqualStrings(pair[1], try resolve(a, body, "/home/u", pair[0]));
	try std.testing.expectError(error.FolderDisabled, resolve(a, body, "/home/u", "$DESKTOP/x"));
	try std.testing.expectError(error.UnknownFolder, resolve(a, body, "/home/u", "$NOPE"));
	for ([_][]const u8{ "", "a/b", "~other/x" }) |bad| try std.testing.expectError(error.BadPath, resolve(a, body, "/home/u", bad));
}
