const std = @import("std");

const Allocator = std.mem.Allocator;

pub const glyph_command = "\u{f018c}";
pub const glyph_calc = "\u{f00ec}";
pub const glyph_clip = "\u{f07f}";
pub const glyph_image = "\u{f03e}";
pub const glyph_apps = "\u{f0c9}";
pub const glyph_wallpaper = "\u{f0e09}";
pub const glyph_process = "\u{f0874}";
pub const glyph_power = "\u{f011}";
pub const glyph_appearance = "\u{f1fc}";
pub const glyph_theme = "\u{f042}";
pub const glyph_colors = "\u{f043}";
pub const glyph_fonts = "\u{f031}";
pub const glyph_live = "\u{f04b}";
pub const glyph_prompt = "\u{ea6d}";
pub const glyph_emoji = "\u{f118}";
pub const glyph_caffeine = "\u{f0f4}";
pub const glyph_features = "\u{f013}";

pub const Mode = struct {
	mode: []const u8,
	name: []const u8,
	mark: []const u8,
	glyph: []const u8,
};

pub const modes = [_]Mode{
	.{ .mode = "clipboard", .name = "Clipboard", .mark = "", .glyph = glyph_clip },
	.{ .mode = "procs", .name = "Processes", .mark = "%", .glyph = glyph_process },
	.{ .mode = "emoji", .name = "Emoji & Kaomoji", .mark = ":", .glyph = glyph_emoji },
};

pub const Group = struct {
	id: []const u8,
	name: []const u8,
	glyph: []const u8,
	page: Page = .none,
};

pub const Page = enum { none, images, live, themes, colors, fonts, features };

pub const groups = [_]Group{
	.{ .id = "apps", .name = "Apps", .glyph = glyph_apps },
	.{ .id = "appearance", .name = "Appearance", .glyph = glyph_appearance },
	.{ .id = "appearance/wallpaper", .name = "Wallpaper", .glyph = glyph_wallpaper },
	.{ .id = "appearance/wallpaper/images", .name = "Images", .glyph = glyph_image, .page = .images },
	.{ .id = "appearance/wallpaper/live", .name = "Live", .glyph = glyph_live, .page = .live },
	.{ .id = "appearance/theme", .name = "Theme", .glyph = glyph_theme, .page = .themes },
	.{ .id = "appearance/colors", .name = "Colors", .glyph = glyph_colors, .page = .colors },
	.{ .id = "appearance/fonts", .name = "Fonts", .glyph = glyph_fonts, .page = .fonts },
	.{ .id = "features", .name = "Features", .glyph = glyph_features, .page = .features },
	.{ .id = "power", .name = "Power", .glyph = glyph_power },
};

pub const aliases = [_]struct { keep: []const u8, drop: []const []const u8 }{
	.{ .keep = "foot", .drop = &.{ "footclient", "foot-server" } },
};

pub const web_searches = [_]struct { name: []const u8, url: []const u8, glyph: []const u8 }{
	.{ .name = "Google", .url = "https://www.google.com/search?q=", .glyph = "\u{f1a0}" },
	.{ .name = "YouTube", .url = "https://www.youtube.com/results?search_query=", .glyph = "\u{f16a}" },
	.{ .name = "GitHub", .url = "https://github.com/search?q=", .glyph = "\u{f09b}" },
};

pub const ignored = [_][]const u8{ "avahi-discover", "bssh", "bvnc" };

pub const View = struct {
	mode: []const u8,
	prompt: []const u8,
	search: []const u8,
	empty: []const u8,
};

pub fn promptOf(mode: ?Mode) []const u8 {
	const entry = mode orelse return glyph_prompt;
	return entry.glyph;
}

pub fn modeOf(mode: []const u8) ?Mode {
	for (modes) |entry| {
		if (std.mem.eql(u8, entry.mode, mode)) return entry;
	}

	return null;
}

pub fn groupOf(id: []const u8) ?Group {
	if (id.len == 0) return null;

	for (groups) |entry| {
		if (std.mem.eql(u8, entry.id, id)) return entry;
	}

	return null;
}

pub fn parentOf(id: []const u8) []const u8 {
	return id[0 .. std.mem.lastIndexOfScalar(u8, id, '/') orelse 0];
}

pub fn emptyOf(mode: []const u8) []const u8 {
	if (std.mem.eql(u8, mode, "clipboard")) return "Nothing copied yet";
	if (std.mem.eql(u8, mode, "procs")) return "";

	return "Nothing matches";
}

pub fn rememberable(id: []const u8) bool {
	return std.mem.startsWith(u8, id, "app:") or
		std.mem.startsWith(u8, id, "saved:") or
		std.mem.startsWith(u8, id, "cmd:") or
		std.mem.startsWith(u8, id, "emoji:") or
		std.mem.startsWith(u8, id, "wall:") or
		std.mem.startsWith(u8, id, "file:");
}

/// Whether the launcher stays open after a row of this kind is chosen.
pub fn stays(kind: []const u8) bool {
	for ([_][]const u8{ "mode", "group", "wallpaper", "theme", "color", "font", "feature" }) |entry| {
		if (std.mem.eql(u8, entry, kind)) return true;
	}
	return false;
}

pub fn displayMode(mode: []const u8) []const u8 {
	if (mode.len == 0) return "apps";
	return mode;
}

pub fn detectPrefix(query: []const u8) struct { mode: []const u8, text: []const u8 } {
	for (modes) |entry| {
		if (entry.mark.len == 0) continue;
		if (!std.mem.startsWith(u8, query, entry.mark)) continue;

		return .{ .mode = entry.mode, .text = query[entry.mark.len..] };
	}

	return .{ .mode = "", .text = query };
}

pub fn isIgnored(id: []const u8) bool {
	for (ignored) |name| {
		if (std.mem.eql(u8, id, name)) return true;
	}

	return false;
}

pub fn isDropped(id: []const u8) bool {
	for (aliases) |alias| {
		for (alias.drop) |name| {
			if (std.mem.eql(u8, id, name)) return true;
		}
	}

	return false;
}

pub fn nameAlias(id: []const u8, name: []const u8) []const u8 {
	for (aliases) |alias| {
		if (std.mem.eql(u8, id, alias.keep)) return alias.keep;
	}

	return name;
}

pub fn effective(arena: Allocator, forced: []const u8, group: []const u8, query: []const u8) View {
	if (modeOf(forced)) |entry| {
		return .{
			.mode = entry.mode,
			.prompt = entry.glyph,
			.search = query,
			.empty = emptyOf(entry.mode),
		};
	}

	if (groupOf(group)) |node| {
		if (node.page != .none) {
			const page = std.fmt.allocPrint(arena, "page:{s}", .{group}) catch "page:";

			return .{ .mode = page, .prompt = node.glyph, .search = query, .empty = "Nothing here yet" };
		}

		const mode = std.fmt.allocPrint(arena, "group:{s}", .{group}) catch "group:";

		return .{ .mode = mode, .prompt = glyph_prompt, .search = query, .empty = "Nothing here" };
	}

	const prefix = detectPrefix(query);

	if (prefix.mode.len > 0) {
		return .{
			.mode = prefix.mode,
			.prompt = promptOf(modeOf(prefix.mode)),
			.search = prefix.text,
			.empty = emptyOf(prefix.mode),
		};
	}

	return .{ .mode = "", .prompt = glyph_prompt, .search = query, .empty = "Nothing matches" };
}

test "effective view picks forced mode, group page, prefix or home" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const forced = effective(arena.allocator(), "clipboard", "apps", "x");
	try std.testing.expectEqualStrings("clipboard", forced.mode);
	try std.testing.expectEqualStrings("Nothing copied yet", forced.empty);

	const page = effective(arena.allocator(), "", "appearance/fonts", "");
	try std.testing.expectEqualStrings("page:appearance/fonts", page.mode);

	const group = effective(arena.allocator(), "", "apps", "");
	try std.testing.expectEqualStrings("group:apps", group.mode);

	const prefix = effective(arena.allocator(), "", "", "%top");
	try std.testing.expectEqualStrings("procs", prefix.mode);
	try std.testing.expectEqualStrings("top", prefix.search);

	const home = effective(arena.allocator(), "", "nope", "q");
	try std.testing.expectEqualStrings("", home.mode);
	try std.testing.expectEqualStrings("q", home.search);
}

test "catalogue lookups and filters" {
	try std.testing.expect(stays("group") and stays("wallpaper") and !stays("app") and !stays("proc"));
	try std.testing.expectEqualStrings("apps", parentOf("apps/x"));
	try std.testing.expectEqualStrings("appearance", parentOf("appearance/theme"));
	try std.testing.expect(groupOf("") == null);
	try std.testing.expect(groupOf("power") != null);
	try std.testing.expect(modeOf("nope") == null);
	try std.testing.expectEqualStrings("apps", displayMode(""));
	try std.testing.expect(rememberable("file:/x") and !rememberable("proc:1"));
	try std.testing.expect(isDropped("footclient") and !isDropped("foot"));
	try std.testing.expect(isIgnored("bssh"));
	try std.testing.expectEqualStrings("foot", nameAlias("foot", "Foot Terminal"));
}
