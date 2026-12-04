const std = @import("std");
const hubmod = @import("../hub.zig");
const appsmod = @import("apps.zig");
const sysmod = @import("system.zig");
const windowsmod = @import("windows.zig");
const vmsmod = @import("vms.zig");
const clipwatch = @import("clipwatch.zig");
const wallpapermod = @import("wallpaper.zig");
const pluginsmod = @import("plugins.zig");
const cachepaths = @import("../primitives/paths.zig");
const filesmod = @import("files/index.zig");
const findmod = @import("files/find.zig");
const recentmod = @import("files/recent.zig");
const buildmod = @import("files/build.zig");
const followmod = @import("files/follow.zig");
const sleep = @import("../primitives/sleep.zig");
const span = @import("../primitives/span.zig");
const calc = @import("../primitives/calc.zig");
const json = @import("../primitives/json.zig");
const strmod = @import("../primitives/str.zig");
const exec = @import("../primitives/exec.zig");
const http = @import("../primitives/http.zig");
const config = @import("../primitives/config.zig");
const environ = @import("../primitives/environ.zig");
const proc = @import("../primitives/proc.zig");
const hypr = @import("../primitives/hypr.zig");
const fmt = @import("../primitives/fmt.zig");
const mimemod = @import("../primitives/mime.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const max_results = 60;
const usage_max = 10;
const clip_limit = 5 * 1024 * 1024;
const page_bytes = 8000;
const file_page = 24;
const file_scan_ms = 10 * 1000;
const file_after = 4;
const first_pages = 2;
const more_pages = 2;

const glyph_command = "\u{f018c}";
const glyph_calc = "\u{f00ec}";
const glyph_clip = "\u{f07f}";
const glyph_image = "\u{f03e}";
const glyph_apps = "\u{f0c9}";
const glyph_wallpaper = "\u{f0e09}";
const glyph_process = "\u{f0874}";
const glyph_vm = "\u{f0379}";
const glyph_disk = "\u{f0a0}";
const glyph_power = "\u{f011}";
const glyph_appearance = "\u{f1fc}";
const glyph_theme = "\u{f042}";
const glyph_colors = "\u{f043}";
const glyph_fonts = "\u{f031}";
const glyph_live = "\u{f04b}";
const glyph_prompt = "\u{ea6d}";
const glyph_emoji = "\u{f118}";
const glyph_caffeine = "\u{f0f4}";

const Mode = struct {
	mode: []const u8,
	name: []const u8,
	mark: []const u8,
	glyph: []const u8,
};

const modes = [_]Mode{
	.{ .mode = "clipboard", .name = "Clipboard", .mark = "", .glyph = glyph_clip },
	.{ .mode = "procs", .name = "Processes", .mark = "%", .glyph = glyph_process },
	.{ .mode = "vms", .name = "Virtual machines", .mark = "", .glyph = glyph_vm },
	.{ .mode = "disk", .name = "Disk", .mark = "", .glyph = glyph_disk },
	.{ .mode = "emoji", .name = "Emoji & Kaomoji", .mark = ":", .glyph = glyph_emoji },
};

const Group = struct {
	id: []const u8,
	name: []const u8,
	glyph: []const u8,
	page: Page = .none,
};

const Page = enum { none, images, live, themes, colors, fonts };

const groups = [_]Group{
	.{ .id = "apps", .name = "Apps", .glyph = glyph_apps },
	.{ .id = "appearance", .name = "Appearance", .glyph = glyph_appearance },
	.{ .id = "appearance/wallpaper", .name = "Wallpaper", .glyph = glyph_wallpaper },
	.{ .id = "appearance/wallpaper/images", .name = "Images", .glyph = glyph_image, .page = .images },
	.{ .id = "appearance/wallpaper/live", .name = "Live", .glyph = glyph_live, .page = .live },
	.{ .id = "appearance/theme", .name = "Theme", .glyph = glyph_theme, .page = .themes },
	.{ .id = "appearance/colors", .name = "Colors", .glyph = glyph_colors, .page = .colors },
	.{ .id = "appearance/fonts", .name = "Fonts", .glyph = glyph_fonts, .page = .fonts },
	.{ .id = "power", .name = "Power", .glyph = glyph_power },
};

const aliases = [_]struct { keep: []const u8, drop: []const []const u8 }{
	.{ .keep = "foot", .drop = &.{ "footclient", "foot-server" } },
};

const web_searches = [_]struct { name: []const u8, url: []const u8, glyph: []const u8 }{
	.{ .name = "Google", .url = "https://www.google.com/search?q=", .glyph = "\u{f1a0}" },
	.{ .name = "YouTube", .url = "https://www.youtube.com/results?search_query=", .glyph = "\u{f16a}" },
	.{ .name = "GitHub", .url = "https://github.com/search?q=", .glyph = "\u{f09b}" },
};

const ignored = [_][]const u8{ "avahi-discover", "bssh", "bvnc" };

const Usage = struct {
	count: i64 = 0,
	last: i64 = 0,
};

const Saved = struct {
	name: []u8,
	command: []u8,
};

const Clip = struct {
	id: []u8,
	text: []u8,
	kind: []u8,
	format: []u8,
	app: []u8,
	time: i64 = 0,
};

const IndexRef = struct {
	off: u32,
	len: u32,
};

const IndexEntry = struct {
	kind: u8,
	text: []const u8,
	name: []const u8,
	name_lower: []const u8,
	id_start: u32,
	id_count: u16,
};

const Index = struct {
	data: []u8,
	pool: []const u8,
	refs: []IndexRef,
	ids: []u32,
	entries: []IndexEntry,
};

const Row = struct {
	id: []const u8,
	kind: []const u8,
	name: []const u8,
	glyph: []const u8,
	app_id: []const u8 = "",
	icons: []const []const u8 = &.{},
	command: []const u8 = "",
	mode: []const u8 = "",
	group: []const u8 = "",
	clip_id: []const u8 = "",
	image: bool = false,
	pid: i32 = 0,
	value: f64 = 0,
	memory: i64 = 0,
	keywords: []const []const u8 = &.{},
	score: f64 = 0,
	pre_scored: bool = false,
	count: i64 = 0,
	last: i64 = 0,
	power: i64 = 0,
	detail: []const u8 = "",
	active: bool = false,
	thumb: []const u8 = "",
	surface: []const u8 = "",
	foreground: []const u8 = "",
	accents: []const []const u8 = &.{},
};

const RowOut = struct {
	id: []const u8,
	kind: []const u8,
	name: []const u8,
	glyph: []const u8,
	appId: []const u8,
	icons: []const []const u8,
	command: []const u8,
	mode: []const u8,
	group: []const u8,
	clipId: []const u8,
	image: bool,
	pid: i32,
	detail: []const u8,
	opensApp: bool = false,
	active: ?bool = null,
	thumb: ?[]const u8 = null,
	surface: ?[]const u8 = null,
	foreground: ?[]const u8 = null,
	accents: ?[]const []const u8 = null,
};

const PageOut = struct {
	text: []const u8,
	tail: []const u8,
};

const PreviewOut = struct {
	id: []const u8,
	pages: []const PageOut,
	more: bool,
	path: []const u8,
	time: i64,
	words: i64,
};

const IntentOut = struct {
	query: []const u8,
	forced: []const u8,
	group: []const u8,
};

const Out = struct {
	mode: []const u8,
	page: []const u8,
	parentGroup: []const u8,
	prompt: []const u8,
	query: []const u8,
	empty: []const u8,
	terminal: []const u8,
	intent: IntentOut,
	results: []RowOut,
	lastFile: i64,
	clip: PreviewOut,
	history: []const []u8,
	place: ?Place,
};

/// Index of the last file row, where the shell asks for more files; -1 when there are none.
fn lastFileOf(rows: []const RowOut) i64 {
	var index = rows.len;
	while (index > 0) {
		index -= 1;
		if (std.mem.eql(u8, rows[index].kind, "file")) return @intCast(index);
	}
	return -1;
}

const Place = struct { x: i32, y: i32 };

const history_max = 100;

fn pushHistory(allocator: Allocator, list: *std.ArrayListUnmanaged([]u8), text: []const u8) void {
	const term = std.mem.trim(u8, text, " \t\r\n");
	if (term.len == 0 or std.mem.indexOfScalar(u8, term, '\n') != null) return;

	var index: usize = 0;
	while (index < list.items.len) {
		if (std.mem.eql(u8, list.items[index], term)) {
			allocator.free(list.orderedRemove(index));
			continue;
		}
		index += 1;
	}

	const owned = allocator.dupe(u8, term) catch return;
	list.append(allocator, owned) catch return allocator.free(owned);

	if (list.items.len > history_max) allocator.free(list.orderedRemove(0));
}

fn parsePlace(body: []const u8) ?Place {
	var it = std.mem.tokenizeAny(u8, body, " \t\r\n");
	const x = std.fmt.parseInt(i32, it.next() orelse return null, 10) catch return null;
	const y = std.fmt.parseInt(i32, it.next() orelse return null, 10) catch return null;
	return .{ .x = x, .y = y };
}

const View = struct {
	mode: []const u8,
	prompt: []const u8,
	search: []const u8,
	empty: []const u8,
};

pub const Launcher = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	save_mutex: std.Io.Mutex = .init,
	wake_mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	apps: ?*appsmod.Apps = null,
	system: ?*sysmod.System = null,
	windows: ?*windowsmod.Windows = null,
	vms: ?*vmsmod.Vms = null,
	watch: ?*clipwatch.Watch = null,
	query: []u8 = &.{},
	forced: []u8 = &.{},
	group: []u8 = &.{},
	all: bool = false,
	terminal: []u8 = &.{},
	clip_full: []u8 = &.{},
	clip_pages: usize = first_pages,
	clip_path: []u8 = &.{},
	clip_id: []u8 = &.{},
	clip_words: i64 = 0,
	wallpaper: ?*wallpapermod.Wallpaper = null,
	plugins: ?*pluginsmod.Plugins = null,
	fonts: []const []const u8 = &.{},
	fonts_read: bool = false,
	index: ?*Index = null,
	index_tried: bool = false,
	index_mutex: std.Io.Mutex = .init,
	files: ?filesmod.Index = null,
	files_mutex: std.Io.Mutex = .init,
	files_building: std.atomic.Value(bool) = .init(false),
	files_scanned: std.atomic.Value(i64) = .init(0),
	following: std.atomic.Value(bool) = .init(false),
	files_fresh: std.atomic.Value(bool) = .init(false),
	recent: ?*recentmod.Recent = null,
	file_dirs: ?findmod.Dirs = null,
	file_pool: ?*findmod.Pool = null,
	file_hits: ?findmod.Cache = null,
	file_gone: std.StringHashMapUnmanaged(void) = .empty,
	check_mutex: std.Io.Mutex = .init,
	check_paths: std.ArrayList([]u8) = .empty,
	check_epoch: std.atomic.Value(u32) = .init(0),
	warm_mutex: std.Io.Mutex = .init,
	warm_prefix: [2]u8 = undefined,
	warm_len: usize = 0,
	warm_epoch: std.atomic.Value(u32) = .init(0),
	files_wanted: std.atomic.Value(u32) = .init(0),
	files_gen: std.atomic.Value(u64) = .init(0),
	file_cache: std.heap.ArenaAllocator,
	file_query: []const u8 = "",
	file_rows: []const Row = &.{},
	file_limit: usize = 0,
	file_pages: usize = 1,
	file_generation: u64 = 0,
	file_valid: bool = false,
	mime: mimemod.Mime,
	saved: std.ArrayListUnmanaged(Saved) = .empty,
	history: std.ArrayListUnmanaged([]u8) = .empty,
	place: ?Place = null,
	clips: std.ArrayListUnmanaged(Clip) = .empty,
	usage: std.StringHashMapUnmanaged(Usage) = .empty,

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Launcher {
		const self = try allocator.create(Launcher);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.scratch = std.heap.ArenaAllocator.init(allocator),
			.file_cache = std.heap.ArenaAllocator.init(allocator),
			.mime = mimemod.Mime.init(allocator, io),
		};

		return self;
	}

	pub const Deps = struct {
		apps: *appsmod.Apps,
		system: *sysmod.System,
		windows: *windowsmod.Windows,
		vms: *vmsmod.Vms,
		wallpaper: *wallpapermod.Wallpaper,
		plugins: *pluginsmod.Plugins,
	};

	fn pageRows(self: *Launcher, arena: Allocator, id: []const u8, search: []const u8) ![]Row {
		const node = groupOf(id) orelse return &.{};
		var rows: std.ArrayListUnmanaged(Row) = .empty;

		switch (node.page) {
			.none => {},
			.images, .live => if (self.wallpaper) |source| {
				const list = try source.listing(arena);

				if (node.page == .images) {
					for (list.list) |entry| try rows.append(arena, .{
						.id = try std.fmt.allocPrint(arena, "wallpaper:{s}", .{entry.path}),
						.kind = "wallpaper",
						.name = entry.name,
						.glyph = glyph_image,
						.thumb = if (entry.thumb.len > 0) entry.thumb else entry.path,
						.active = std.mem.eql(u8, entry.path, list.active),
					});
				} else {
					for (list.plugins) |entry| try rows.append(arena, .{
						.id = try std.fmt.allocPrint(arena, "wallpaper:{s}", .{entry.value}),
						.kind = "wallpaper",
						.name = entry.title,
						.glyph = glyph_live,
						.thumb = entry.preview,
						.active = std.mem.eql(u8, entry.value, list.active),
					});
				}
			},
			.themes, .colors => if (self.plugins) |source| {
				const colors = node.page == .colors;

				for (try source.themeRows(arena)) |theme| try rows.append(arena, .{
					.id = try std.fmt.allocPrint(arena, "{s}:{s}", .{ if (colors) "color" else "theme", theme.id }),
					.kind = if (colors) "color" else "theme",
					.name = theme.id,
					.glyph = glyph_theme,
					.thumb = if (colors) "" else theme.cover,
					.surface = theme.surface,
					.foreground = theme.foreground,
					.accents = theme.accents,
					.active = theme.active,
				});
			},
			.fonts => {
				if (!self.fonts_read) {
					self.fonts_read = true;
					const result = exec.run(self.io, self.allocator, &.{ "fc-list", "--format", "%{family[0]}\\n", ":lang=en" }) catch null;

					if (result) |found| {
						defer found.deinit(self.allocator);
						self.fonts = fontFamilies(self.allocator, found.out) catch &.{};
					}
				}

				var current: []const u8 = "";
				if (config.Config.load(self.io, arena)) |cfg| {
					current = cfg.string("fontFamily", arena) orelse "";
				} else |_| {}

				for (self.fonts) |family| try rows.append(arena, .{
					.id = try std.fmt.allocPrint(arena, "font:{s}", .{family}),
					.kind = "font",
					.name = family,
					.glyph = glyph_fonts,
					.active = std.mem.eql(u8, family, current),
				});
			},
		}

		return pageFilter(arena, rows.items, search);
	}

	pub fn provider(self: *Launcher) hubmod.Provider {
		return hubmod.Provider.of(Launcher, "launcher", self);
	}

	pub fn onCommand(self: *Launcher, value: json.Value) void {
		if (json.field(value, "query") != null) {
			self.setQuery(
				json.textAt(value, "query"),
				json.textAt(value, "forced"),
				json.textAt(value, "group"),
				json.flag(value, "all"),
			);
		}

		const save = json.textAt(value, "save");
		if (save.len > 0) self.saveQuery(save);

		const history = json.textAt(value, "history");
		if (history.len > 0) self.addHistory(history);

		if (json.field(value, "place")) |at| self.setPlace(std.math.lossyCast(i32, @round(json.numberAt(at, "x"))), std.math.lossyCast(i32, @round(json.numberAt(at, "y"))));

		const remember_id = json.textAt(value, "remember");
		if (remember_id.len > 0) self.remember(remember_id);

		const clip = json.textAt(value, "clip");
		if (json.field(value, "clip") != null) self.previewClip(clip);

		const copy = json.textAt(value, "copyClip");
		if (copy.len > 0) self.copyClip(copy);

		const activate_id = json.textAt(value, "activate");
		if (activate_id.len > 0) self.activate(activate_id);

		const copy_text = json.textAt(value, "copyText");
		if (json.field(value, "copyText") != null) self.copyText(copy_text);

		const kill = json.integer(json.field(value, "kill"));
		if (kill > 0) self.killProcess(@intCast(kill));

		const kill_vm = json.textAt(value, "killVm");
		if (kill_vm.len > 0) self.killVm(kill_vm);

		if (json.flag(value, "clips")) self.refreshClips();

		if (json.flag(value, "opened")) self.opened();

		if (json.flag(value, "rebuildFiles")) self.rebuildFiles();

		if (json.flag(value, "clipMore")) self.moreClip();

		if (json.flag(value, "filesMore")) self.moreFiles();

		if (json.field(value, "drag") != null) self.drag(json.flag(value, "drag"));

		const power_index = json.integer(json.field(value, "power"));
		if (json.field(value, "power") != null and power_index >= 0) self.power(@intCast(power_index));

		if (json.field(value, "wake")) |target| {
			self.wake(
				json.textAt(target, "sock"),
				json.integer(json.field(target, "pid")),
				json.textAt(target, "path"),
			);
		}
	}


	pub fn start(self: *Launcher, deps: Deps) !void {
		self.apps = deps.apps;
		self.system = deps.system;
		self.windows = deps.windows;
		self.vms = deps.vms;
		self.wallpaper = deps.wallpaper;
		self.plugins = deps.plugins;
		self.load();

		self.watch = try clipwatch.Watch.create(self.allocator, self.io, self, clipsChanged);
		try self.watch.?.start();

		self.file_pool = findmod.Pool.create(self.allocator, self.io) catch null;
		if (std.Thread.spawn(.{}, checkFiles, .{self})) |checker| checker.detach() else |_| {}
		if (std.Thread.spawn(.{}, warmFiles, .{self})) |warmer| warmer.detach() else |_| {}
		const thread = std.Thread.spawn(.{}, preloadIndex, .{self}) catch return;
		thread.detach();
	}

	fn clipsChanged(ctx: *anyopaque) void {
		const self: *Launcher = @ptrCast(@alignCast(ctx));
		self.refreshClips();
	}

	fn cacheFile(self: *Launcher, allocator: Allocator, name: []const u8) ![]u8 {
		if (proc.env(self.io, allocator, "XDG_CACHE_HOME")) |cache| return std.fmt.allocPrint(allocator, "{s}/yudae/{s}", .{ cache, name });
		return std.fmt.allocPrint(allocator, "{s}/.cache/yudae/{s}", .{ proc.home(self.io, allocator), name });
	}

	fn statePath(self: *Launcher, allocator: Allocator, name: []const u8) ![]u8 {
		return std.fmt.allocPrint(allocator, "{s}/launcher/{s}", .{ cachepaths.cache(self.io, allocator), name });
	}

	fn load(self: *Launcher) void {
		self.loadUsage();
		self.loadSaved();
		self.loadHistory();
		self.loadPlace();
		self.loadTerminal();
		self.refreshClips();
	}

	fn setStr(self: *Launcher, slot: *[]u8, text: []const u8) void {
		strmod.setStr(self.allocator, slot, text) catch {};
	}

	fn loadUsage(self: *Launcher) void {
		const path = self.statePath(self.allocator, "usage.txt") catch return;
		defer self.allocator.free(path);

		const body = proc.readFile(self.io, self.allocator, path) catch "";
		defer if (body.len > 0) self.allocator.free(body);

		var next: std.StringHashMapUnmanaged(Usage) = .empty;

		var lines = std.mem.splitScalar(u8, body, '\n');
		while (lines.next()) |line| {
			var fields = std.mem.splitScalar(u8, line, '\t');
			const id = fields.next() orelse continue;
			if (id.len == 0) continue;

			const count = std.fmt.parseInt(i64, fields.next() orelse "0", 10) catch 0;
			const last = std.fmt.parseInt(i64, fields.next() orelse "0", 10) catch 0;

			next.put(self.allocator, self.allocator.dupe(u8, id) catch continue, .{ .count = count, .last = last }) catch continue;
		}

		// A file removed since it was last used should not come back from the
		// usage list, so drop its entry here and rewrite the file below.
		const pruned = dropGoneFiles(self.io, self.allocator, &next);

		self.mutex.lockUncancelable(self.io);
		self.clearUsage();
		self.usage = next;
		self.mutex.unlock(self.io);

		if (pruned) self.saveUsage();
	}

	fn dropGoneFiles(io: Io, allocator: Allocator, usage: *std.StringHashMapUnmanaged(Usage)) bool {
		var gone: std.ArrayListUnmanaged([]const u8) = .empty;
		defer gone.deinit(allocator);

		var it = usage.keyIterator();
		while (it.next()) |key| {
			if (!std.mem.startsWith(u8, key.*, "file:")) continue;
			if (proc.exists(io, key.*["file:".len..])) continue;
			gone.append(allocator, key.*) catch {};
		}

		for (gone.items) |key| {
			if (usage.fetchRemove(key)) |entry| allocator.free(entry.key);
		}

		return gone.items.len > 0;
	}

	fn clearUsage(self: *Launcher) void {
		var it = self.usage.iterator();

		while (it.next()) |entry| {
			self.allocator.free(entry.key_ptr.*);
		}

		self.usage.deinit(self.allocator);
	}

	fn loadSaved(self: *Launcher) void {
		const path = self.statePath(self.allocator, "entries.txt") catch return;
		defer self.allocator.free(path);

		const body = proc.readFile(self.io, self.allocator, path) catch "";
		defer if (body.len > 0) self.allocator.free(body);

		var next: std.ArrayListUnmanaged(Saved) = .empty;

		var lines = std.mem.splitScalar(u8, body, '\n');
		while (lines.next()) |line| {
			const at = std.mem.indexOfScalar(u8, line, '\t');
			const name = std.mem.trim(u8, if (at) |index| line[0..index] else line, " \t\r");
			if (name.len == 0) continue;

			const command = if (at) |index| line[index + 1 ..] else name;

			next.append(self.allocator, .{
				.name = self.allocator.dupe(u8, name) catch continue,
				.command = self.allocator.dupe(u8, std.mem.trim(u8, command, "\r")) catch continue,
			}) catch continue;
		}

		self.mutex.lockUncancelable(self.io);
		for (self.saved.items) |entry| {
			self.allocator.free(entry.name);
			self.allocator.free(entry.command);
		}
		self.saved.deinit(self.allocator);
		self.saved = next;
		self.mutex.unlock(self.io);
	}

	fn loadTerminal(self: *Launcher) void {
		const path = std.fmt.allocPrint(self.allocator, "{s}/.config/hypr/programs.lua", .{proc.home(self.io, self.allocator)}) catch return;
		defer self.allocator.free(path);

		const body = proc.readFile(self.io, self.allocator, path) catch "";
		defer if (body.len > 0) self.allocator.free(body);

		var name: []const u8 = "";

		var lines = std.mem.splitScalar(u8, body, '\n');
		while (lines.next()) |raw| {
			const line = std.mem.trim(u8, raw, " \t\r");

			if (!std.mem.startsWith(u8, line, "terminal")) continue;

			const at = std.mem.indexOfScalar(u8, line, '=') orelse continue;

			var value = std.mem.trim(u8, line[at + 1 ..], " \t");
			while (value.len > 0 and (value[0] == '"' or value[0] == '\'')) value = value[1..];

			const stop = std.mem.indexOfAny(u8, value, " \t\"'") orelse value.len;
			value = value[0..stop];

			if (value.len > 0) name = value;
		}

		self.mutex.lockUncancelable(self.io);
		self.setStr(&self.terminal, name);
		self.mutex.unlock(self.io);
	}

	pub fn refreshClips(self: *Launcher) void {
		const result = exec.run(self.io, self.allocator, &.{ "sh", "-c", "cliphist list 2>/dev/null | head -n 60" }) catch return;
		defer result.deinit(self.allocator);

		const sources_path = self.statePath(self.allocator, "clip-apps.txt") catch "";
		defer if (sources_path.len > 0) self.allocator.free(sources_path);

		const sources = if (sources_path.len > 0) blk: {
			const body = proc.readFile(self.io, self.allocator, sources_path) catch break :blk "";
			break :blk body;
		} else "";
		defer if (sources.len > 0) self.allocator.free(sources);

		const times_path = self.statePath(self.allocator, "clip-times.txt") catch "";
		defer if (times_path.len > 0) self.allocator.free(times_path);

		const times = if (times_path.len > 0) blk: {
			const body = proc.readFile(self.io, self.allocator, times_path) catch break :blk "";
			break :blk body;
		} else "";
		defer if (times.len > 0) self.allocator.free(times);

		var next: std.ArrayListUnmanaged(Clip) = .empty;
		var lines = std.mem.splitScalar(u8, result.out, '\n');

		while (lines.next()) |line| {
			const at = std.mem.indexOfScalar(u8, line, '\t') orelse continue;
			if (at == 0) continue;

			const id = std.mem.trim(u8, line[0..at], " \t\r");
			const preview = std.mem.trim(u8, line[at + 1 ..], " \t\r");

			if (id.len == 0 or preview.len == 0) continue;

			const format = imageFormat(preview);

			next.append(self.allocator, .{
				.id = self.allocator.dupe(u8, id) catch continue,
				.text = self.allocator.dupe(u8, preview) catch continue,
				.kind = self.allocator.dupe(u8, if (format.len > 0) "image" else "text") catch continue,
				.format = self.allocator.dupe(u8, format) catch continue,
				.app = self.allocator.dupe(u8, sourceOf(sources, id)) catch continue,
				.time = std.fmt.parseInt(i64, sourceOf(times, id), 10) catch 0,
			}) catch continue;
		}

		self.mutex.lockUncancelable(self.io);
		for (self.clips.items) |entry| {
			self.allocator.free(entry.id);
			self.allocator.free(entry.text);
			self.allocator.free(entry.kind);
			self.allocator.free(entry.format);
			self.allocator.free(entry.app);
		}
		self.clips.deinit(self.allocator);
		self.clips = next;
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	pub fn setQuery(self: *Launcher, query: []const u8, forced: []const u8, group: []const u8, all: bool) void {
		self.mutex.lockUncancelable(self.io);
		self.all = all;
		if (!std.mem.eql(u8, self.query, query)) self.file_pages = 1;
		self.setStr(&self.query, query);
		self.setStr(&self.forced, forced);
		self.setStr(&self.group, group);
		self.mutex.unlock(self.io);

		self.hub.publishOne("launcher");
	}

	pub fn remember(self: *Launcher, id: []const u8) void {
		if (!rememberable(id)) return;

		const now = std.Io.Clock.real.now(self.io).toMilliseconds();

		self.mutex.lockUncancelable(self.io);

		const entry = self.usage.getEntry(id);
		if (entry) |found| {
			found.value_ptr.count += 1;
			found.value_ptr.last = now;
		} else {
			const key = self.allocator.dupe(u8, id) catch {
				self.mutex.unlock(self.io);
				return;
			};

			self.usage.put(self.allocator, key, .{ .count = 1, .last = now }) catch {
				self.allocator.free(key);
			};
		}

		self.mutex.unlock(self.io);
		_ = self.files_gen.fetchAdd(1, .release);

		self.saveUsage();
	}

	fn saveUsage(self: *Launcher) void {
		self.save_mutex.lockUncancelable(self.io);
		defer self.save_mutex.unlock(self.io);

		const path = self.statePath(self.allocator, "usage.txt") catch return;
		defer self.allocator.free(path);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();

		var list: std.ArrayListUnmanaged(struct { id: []const u8, usage: Usage }) = .empty;

		self.mutex.lockUncancelable(self.io);
		var it = self.usage.iterator();
		while (it.next()) |entry| {
			list.append(allocator, .{ .id = entry.key_ptr.*, .usage = entry.value_ptr.* }) catch {};
		}
		self.mutex.unlock(self.io);

		if (list.items.len > usage_max) {
			std.mem.sort(@TypeOf(list.items[0]), list.items, {}, struct {
				fn newer(_: void, a: @TypeOf(list.items[0]), b: @TypeOf(list.items[0])) bool {
					if (a.usage.last != b.usage.last) return a.usage.last > b.usage.last;
					return a.usage.count > b.usage.count;
				}
			}.newer);

			list.shrinkRetainingCapacity(usage_max);
		}

		std.mem.sort(@TypeOf(list.items[0]), list.items, {}, struct {
			fn older(_: void, a: @TypeOf(list.items[0]), b: @TypeOf(list.items[0])) bool {
				return std.mem.lessThan(u8, a.id, b.id);
			}
		}.older);

		var out: std.ArrayList(u8) = .empty;
		defer out.deinit(self.allocator);

		for (list.items) |entry| {
			if (std.mem.startsWith(u8, entry.id, "file:") and !proc.exists(self.io, entry.id["file:".len..])) continue;
			if (out.items.len > 0) out.append(self.allocator, '\n') catch {};
			const line = std.fmt.allocPrint(self.allocator, "{s}\t{d}\t{d}", .{ entry.id, entry.usage.count, entry.usage.last }) catch continue;
			defer self.allocator.free(line);
			out.appendSlice(self.allocator, line) catch {};
		}

		proc.writeFileAtomic(self.io, self.allocator, path, out.items) catch {};
	}

	pub fn saveQuery(self: *Launcher, query: []const u8) void {
		const name = std.mem.trim(u8, query, " \t");
		if (name.len == 0) return;

		self.mutex.lockUncancelable(self.io);

		var found = false;
		var index: usize = 0;

		while (index < self.saved.items.len) {
			const entry = self.saved.items[index];

			if (std.mem.eql(u8, entry.name, name)) {
				found = true;
				self.allocator.free(entry.name);
				self.allocator.free(entry.command);
				_ = self.saved.orderedRemove(index);
				continue;
			}

			index += 1;
		}

		if (!found) {
			self.saved.append(self.allocator, .{
				.name = self.allocator.dupe(u8, name) catch &.{},
				.command = self.allocator.dupe(u8, name) catch &.{},
			}) catch {};
		}

		self.mutex.unlock(self.io);

		self.saveSaved();
		self.hub.publish();
	}

	fn saveSaved(self: *Launcher) void {
		const path = self.statePath(self.allocator, "entries.txt") catch return;
		defer self.allocator.free(path);

		var out: std.ArrayList(u8) = .empty;
		defer out.deinit(self.allocator);

		self.mutex.lockUncancelable(self.io);
		for (self.saved.items, 0..) |entry, index| {
			if (index > 0) out.append(self.allocator, '\n') catch {};
			const line = std.fmt.allocPrint(self.allocator, "{s}\t{s}", .{ entry.name, entry.command }) catch continue;
			defer self.allocator.free(line);
			out.appendSlice(self.allocator, line) catch {};
		}
		self.mutex.unlock(self.io);

		proc.writeFileAtomic(self.io, self.allocator, path, out.items) catch {};
	}

	fn loadHistory(self: *Launcher) void {
		const path = self.statePath(self.allocator, "history.txt") catch return;
		defer self.allocator.free(path);

		const body = proc.readFile(self.io, self.allocator, path) catch return;
		defer self.allocator.free(body);

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		var lines = std.mem.splitScalar(u8, body, '\n');
		while (lines.next()) |line| pushHistory(self.allocator, &self.history, line);
	}

	pub fn addHistory(self: *Launcher, text: []const u8) void {
		var out: std.ArrayList(u8) = .empty;
		defer out.deinit(self.allocator);

		self.mutex.lockUncancelable(self.io);
		pushHistory(self.allocator, &self.history, text);
		for (self.history.items) |term| {
			out.appendSlice(self.allocator, term) catch {};
			out.append(self.allocator, '\n') catch {};
		}
		self.mutex.unlock(self.io);

		const path = self.statePath(self.allocator, "history.txt") catch return;
		defer self.allocator.free(path);

		proc.writeFileAtomic(self.io, self.allocator, path, out.items) catch {};
		self.hub.publish();
	}

	fn loadPlace(self: *Launcher) void {
		const path = self.statePath(self.allocator, "position.txt") catch return;
		defer self.allocator.free(path);

		const body = proc.readFile(self.io, self.allocator, path) catch return;
		defer self.allocator.free(body);

		self.mutex.lockUncancelable(self.io);
		self.place = parsePlace(body);
		self.mutex.unlock(self.io);
	}

	pub fn setPlace(self: *Launcher, x: i32, y: i32) void {
		const at: Place = .{ .x = x, .y = y };

		self.mutex.lockUncancelable(self.io);
		const same = if (self.place) |old| old.x == at.x and old.y == at.y else false;
		self.place = at;
		self.mutex.unlock(self.io);

		if (same) return;

		const path = self.statePath(self.allocator, "position.txt") catch return;
		defer self.allocator.free(path);

		var buf: [32]u8 = undefined;
		const body = std.fmt.bufPrint(&buf, "{d} {d}\n", .{ at.x, at.y }) catch return;
		proc.writeFileAtomic(self.io, self.allocator, path, body) catch {};
		self.hub.publish();
	}

	pub fn previewClip(self: *Launcher, id: []const u8) void {
		self.mutex.lockUncancelable(self.io);

		if (std.mem.eql(u8, self.clip_id, id)) {
			self.mutex.unlock(self.io);
			return;
		}

		self.setStr(&self.clip_id, id);
		self.mutex.unlock(self.io);

		if (id.len == 0) {
			self.mutex.lockUncancelable(self.io);
			self.setStr(&self.clip_full, "");
			self.setStr(&self.clip_path, "");
			self.clip_words = 0;
			self.mutex.unlock(self.io);
			self.hub.publish();
			return;
		}

		const script = std.fmt.allocPrint(self.allocator, "cliphist decode {s} 2>/dev/null", .{id}) catch return;
		defer self.allocator.free(script);

		const result = exec.runWith(self.io, self.allocator, &.{ "sh", "-c", script }, .{ .limit = clip_limit }) catch return;
		defer result.deinit(self.allocator);

		if (imageMagic(result.out)) |extension| {
			const path = std.fmt.allocPrint(self.allocator, "{s}/qs-clip-{s}.{s}", .{ proc.runtimeDir(self.io, self.allocator), id, extension }) catch return;
			defer self.allocator.free(path);

			if (std.Io.Dir.cwd().createFile(self.io, path, .{ .truncate = true })) |file| {
				file.writeStreamingAll(self.io, result.out) catch {};
				file.close(self.io);
			} else |_| {}

			self.mutex.lockUncancelable(self.io);
			self.setStr(&self.clip_full, "");
			self.setStr(&self.clip_path, path);
			self.clip_words = 0;
			self.mutex.unlock(self.io);

			self.hub.publish();
			return;
		}

		self.mutex.lockUncancelable(self.io);
		self.setStr(&self.clip_full, result.out);
		self.clip_pages = first_pages;
		self.setStr(&self.clip_path, "");
		self.clip_words = wordCount(result.out);
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	pub fn moreClip(self: *Launcher) void {
		self.mutex.lockUncancelable(self.io);

		var at: usize = 0;
		var count: usize = 0;

		while (at < self.clip_full.len and count < self.clip_pages) : (count += 1) at = pageEnd(self.clip_full, at);

		const more = at < self.clip_full.len;
		if (more) self.clip_pages += more_pages;

		self.mutex.unlock(self.io);

		if (more) self.hub.publishOne("launcher");
	}

	pub fn copyClip(self: *Launcher, id: []const u8) void {
		if (id.len == 0) return;

		if (self.watch) |watch| watch.markSelf();

		exec.detach(self.io, &.{ "sh", "-c", "cliphist decode \"$1\" | wl-copy", "sh", id }) catch {};
	}

	pub fn killProcess(self: *Launcher, pid: i32) void {
		if (pid <= 0) return;

		var signal: u32 = @backingInt(std.posix.SIG.KILL);

		if (config.Config.load(self.io, self.allocator)) |cfg| {
			defer cfg.deinit();

			if (cfg.string("procKillSignal", self.allocator)) |text| {
				defer self.allocator.free(text);

				signal = std.fmt.parseInt(u32, std.mem.trimStart(u8, text, "-"), 10) catch signal;
			}
		} else |_| {}

		_ = std.posix.kill(pid, @fromBackingInt(@intCast(signal))) catch {};
	}

	pub fn power(self: *Launcher, index: usize) void {
		const cfg = config.Config.load(self.io, self.allocator) catch return;
		defer cfg.deinit();

		const command = cfg.tableString("powerActions", index, "command", self.allocator) orelse return;
		defer self.allocator.free(command);
		exec.detach(self.io, &.{ "sh", "-c", command }) catch {};
	}

	/// Window dragging is off while the launcher is open so a drag can move the launcher instead.
	pub fn drag(self: *Launcher, open: bool) void {
		const thread = std.Thread.spawn(.{}, dragThread, .{ self, open }) catch return;
		thread.detach();
	}

	fn dragThread(self: *Launcher, open: bool) void {
		const script = if (open) "require('actions').launcherDrag(true)" else "require('actions').launcherDrag(false)";
		const result = hypr.ctl(self.io, self.allocator, &.{ "eval", script }) catch return;
		result.deinit(self.allocator);
	}

	pub fn activate(self: *Launcher, id: []const u8) void {
		if (id.len == 0) return;

		if (std.mem.startsWith(u8, id, "app:")) {
			if (self.windows) |windows| windows.launch(id);
			return;
		}

		if (std.mem.startsWith(u8, id, "win:")) {
			if (self.windows) |windows| windows.focus(id["win:".len..]);
			return;
		}

		if (std.mem.startsWith(u8, id, "clip:")) {
			self.copyClip(id["clip:".len..]);
			return;
		}

		if (std.mem.startsWith(u8, id, "saved:")) {
			self.runSaved(id["saved:".len..]);
			return;
		}

		if (std.mem.startsWith(u8, id, "file:")) {
			self.openUrl(id["file:".len..]);
			return;
		}

		if (std.mem.startsWith(u8, id, "web:")) {
			self.openUrl(id["web:".len..]);
			return;
		}

		if (std.mem.startsWith(u8, id, "emoji:")) {
			self.copyText(id["emoji:".len..]);
			return;
		}

		if (std.mem.startsWith(u8, id, "vm:")) {
			self.yudaeVm("view", id["vm:".len..]);
			return;
		}

		if (std.mem.eql(u8, id, "disk:app") or std.mem.eql(u8, id, "mode:disk")) {
			self.yudaeApp("disk");
			return;
		}

		if (std.mem.eql(u8, id, "mode:vms")) {
			self.yudaeApp("vms");
			return;
		}

		if (std.mem.startsWith(u8, id, "caff:")) {
			self.caffeine(id["caff:".len..]);
			return;
		}

		if (std.mem.eql(u8, id, "calc")) self.copyCalc();
	}

	fn caffeine(self: *Launcher, arg: []const u8) void {
		const source = self.system orelse return;

		if (std.mem.eql(u8, arg, "on")) {
			source.setKeepAwake("on");
		} else if (std.mem.eql(u8, arg, "off")) {
			source.setKeepAwake("off");
		} else {
			source.keepAwakeFor(std.fmt.parseInt(i64, arg, 10) catch return);
		}
	}

	pub fn killVm(self: *Launcher, id: []const u8) void {
		if (!std.mem.startsWith(u8, id, "vm:")) return;
		const name = id["vm:".len..];
		const source = self.vms orelse return;

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		for (source.info(arena.allocator()) catch return) |vm| {
			if (!std.mem.eql(u8, vm.name, name)) continue;
			self.yudaeVm(if (vm.tier == .off) "destroy" else "stop", name);
			return;
		}
	}

	fn yudaeVm(self: *Launcher, verb: []const u8, name: []const u8) void {
		if (name.len == 0) return;

		var exe_buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
		exec.detach(self.io, &.{ "setsid", proc.selfExe(self.io, &exe_buffer), "vm", verb, name }) catch {};
	}

	fn yudaeApp(self: *Launcher, name: []const u8) void {
		if (name.len == 0) return;

		var exe_buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
		exec.detach(self.io, &.{ "setsid", proc.selfExe(self.io, &exe_buffer), "app", "open", name }) catch {};
	}

	fn openUrl(self: *Launcher, url: []const u8) void {
		if (url.len == 0) return;

		exec.detach(self.io, &.{ "xdg-open", url }) catch {};
	}

	fn copyCalc(self: *Launcher) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();

		self.mutex.lockUncancelable(self.io);
		const view = self.effective(allocator, self.forced, self.group, self.query);
		self.mutex.unlock(self.io);

		const entry = calc.evaluate(allocator, view.search) orelse return;

		self.copyText(entry.text);
	}

	fn runSaved(self: *Launcher, name: []const u8) void {
		if (name.len == 0) return;

		var command: ?[]u8 = null;

		self.mutex.lockUncancelable(self.io);
		for (self.saved.items) |entry| {
			if (!std.mem.eql(u8, entry.name, name)) continue;
			command = self.allocator.dupe(u8, entry.command) catch null;
		}
		self.mutex.unlock(self.io);

		const line = command orelse return;
		defer self.allocator.free(line);
		exec.detach(self.io, &.{ "sh", "-c", line }) catch {};
	}

	pub fn wake(self: *Launcher, sock: []const u8, pid: i64, path: []const u8) void {
		if (sock.len == 0 or path.len == 0) return;

		const sock_copy = self.allocator.dupe(u8, sock) catch return;
		const path_copy = self.allocator.dupe(u8, path) catch {
			self.allocator.free(sock_copy);
			return;
		};

		const args = Wake{ .sock = sock_copy, .pid = pid, .path = path_copy };

		const thread = std.Thread.spawn(.{}, wakeThread, .{ self, args }) catch {
			self.allocator.free(sock_copy);
			self.allocator.free(path_copy);
			return;
		};
		thread.detach();
	}

	fn wakeThread(self: *Launcher, args: Wake) void {
		defer self.allocator.free(args.sock);
		defer self.allocator.free(args.path);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();

		self.wake_mutex.lockUncancelable(self.io);
		defer self.wake_mutex.unlock(self.io);

		if (launcherUp(self.io, allocator, args.path)) return;

		const pid = std.fmt.allocPrint(allocator, "{d}", .{args.pid}) catch return;

		const source = environ.ofPid(self.io, allocator, @intCast(args.pid)) catch
			environ.ofPid(self.io, allocator, null) catch return;

		var map = std.process.Environ.Map.init(allocator);
		map.putPosixBlock(source.block.view()) catch return;
		map.put("QS_MAIN_SOCK", args.sock) catch return;
		map.put("QS_MAIN_PID", pid) catch return;

		const argv = wakeArgv(allocator, args.path) catch return;

		if (exec.runWith(self.io, allocator, argv, .{ .env = &map })) |result| {
			result.deinit(allocator);
		} else |_| {}
	}

	pub fn copyText(self: *Launcher, text: []const u8) void {
		const copy = self.allocator.dupe(u8, text) catch return;

		const thread = std.Thread.spawn(.{}, copyThread, .{ self, copy }) catch {
			self.allocator.free(copy);
			return;
		};
		thread.detach();
	}

	fn copyThread(self: *Launcher, text: []u8) void {
		defer self.allocator.free(text);

		if (self.watch) |watch| watch.markSelf();

		var child = exec.spawn(self.io, .{
			.argv = &.{"wl-copy"},
			.stdin = .pipe,
			.stdout = .ignore,
			.stderr = .ignore,
		}) catch return;

		if (child.stdin) |stdin| {
			stdin.writeStreamingAll(self.io, text) catch {};
			stdin.close(self.io);
		}

		_ = child.wait(self.io) catch {};
	}

	fn effective(self: *Launcher, arena: Allocator, forced: []const u8, group: []const u8, query: []const u8) View {
		_ = self;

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

	fn build(self: *Launcher, arena: Allocator, mode: []const u8, search: []const u8) ![]Row {
		var rows: std.ArrayListUnmanaged(Row) = .empty;

		if (std.mem.eql(u8, mode, "procs")) {
			try self.buildProcs(arena, search, &rows);
			return rows.items;
		}

		if (std.mem.eql(u8, mode, "clipboard")) {
			try self.buildClips(arena, search, &rows);
			return rows.items;
		}

		if (std.mem.eql(u8, mode, "vms")) {
			try self.vmRows(arena, search, &rows);
			return rows.items;
		}

		if (std.mem.eql(u8, mode, "disk")) {
			try rows.append(arena, .{
				.id = "disk:app",
				.kind = "mode",
				.name = "Disk map",
				.glyph = glyph_disk,
				.mode = "disk",
			});
			return rows.items;
		}

		if (std.mem.eql(u8, mode, "emoji")) return self.buildEmoji(arena, search);


		if (std.mem.startsWith(u8, mode, "group:")) {
			const id = mode["group:".len..];

			try childRows(arena, id, &rows);

			if (std.mem.eql(u8, id, "apps")) {
				self.appsView(arena, search, &rows) catch {};
			}

			return self.rankOrWeb(arena, rows.items, search, false);
		}

		if (std.mem.startsWith(u8, mode, "page:")) return self.pageRows(arena, mode["page:".len..], search) catch rows.items;

		if (mode.len > 0) return rows.items;

		if (self.caffeineRows(arena, search) catch null) |caff| return caff;

		modeRows(arena, search, &rows) catch {};
		if (search.len == 0 and !self.all) return rows.items;
		self.savedRows(arena, &rows) catch {};
		self.appsView(arena, search, &rows) catch {};

		return self.rankOrWeb(arena, rows.items, search, true);
	}

	fn caffeineRows(self: *Launcher, arena: Allocator, search: []const u8) !?[]Row {
		const action = caffeineQuery(search) orelse return null;
		const source = self.system orelse return null;
		const trimmed = std.mem.trim(u8, search, " \t");
		const head_len = std.mem.indexOfAny(u8, trimmed, " \t") orelse trimmed.len;

		var rows: std.ArrayListUnmanaged(Row) = .empty;

		switch (action) {
			.toggle => {
				if (source.awakeOn()) {
					try rows.append(arena, .{ .id = "caff:off", .kind = "action", .name = "Turn caffeine off", .glyph = glyph_caffeine });
				} else {
					try rows.append(arena, .{ .id = "caff:on", .kind = "action", .name = "Turn caffeine on", .glyph = glyph_caffeine });
				}
			},
			.on => try rows.append(arena, .{ .id = "caff:on", .kind = "action", .name = "Turn caffeine on", .glyph = glyph_caffeine }),
			.off => try rows.append(arena, .{ .id = "caff:off", .kind = "action", .name = "Turn caffeine off", .glyph = glyph_caffeine }),
			.span => |seconds| try rows.append(arena, .{
				.id = try std.fmt.allocPrint(arena, "caff:{d}", .{seconds}),
				.kind = "action",
				.name = try std.fmt.allocPrint(arena, "Caffeine for {s}", .{std.mem.trim(u8, trimmed[head_len..], " \t")}),
				.glyph = glyph_caffeine,
			}),
		}

		return rows.items;
	}

	fn rankOrWeb(self: *Launcher, arena: Allocator, rows: []Row, search: []const u8, home: bool) ![]Row {
		var ranked = self.rank(arena, rows, search, home, true);
		if (home and search.len > 0) ranked = self.fileRows(arena, ranked, search) catch ranked;

		if (search.len == 0) return ranked;

		var matched = false;
		for (ranked) |row| {
			if (row.score > 0 or std.mem.eql(u8, row.kind, "file") or std.mem.eql(u8, row.kind, "calc")) {
				matched = true;
				break;
			}
		}

		if (matched) return ranked;

		var out: std.ArrayListUnmanaged(Row) = .empty;
		try out.appendSlice(arena, ranked);
		const encoded = try http.encodeQuery(arena, search);

		for (web_searches) |engine| {
			const url = try std.fmt.allocPrint(arena, "{s}{s}", .{ engine.url, encoded });

			try out.append(arena, .{
				.id = try std.fmt.allocPrint(arena, "web:{s}", .{url}),
				.kind = "web",
				.name = try std.fmt.allocPrint(arena, "Search {s} for {s}", .{ engine.name, search }),
				.glyph = engine.glyph,
				.command = url,
			});
		}

		return out.items;
	}

	fn appendGroup(arena: Allocator, entry: Group, rows: *std.ArrayListUnmanaged(Row)) !void {
		try rows.append(arena, .{
			.id = try std.fmt.allocPrint(arena, "group:{s}", .{entry.id}),
			.kind = "group",
			.name = entry.name,
			.glyph = entry.glyph,
			.group = entry.id,
		});
	}

	fn childRows(arena: Allocator, parent: []const u8, rows: *std.ArrayListUnmanaged(Row)) !void {
		for (groups) |entry| {
			if (std.mem.eql(u8, parentOf(entry.id), parent) and !std.mem.eql(u8, entry.id, parent)) try appendGroup(arena, entry, rows);
		}
	}

	fn modeRows(arena: Allocator, search: []const u8, rows: *std.ArrayListUnmanaged(Row)) !void {
		for (groups) |entry| {
			if (!std.mem.eql(u8, entry.id, "apps")) continue;

			try appendGroup(arena, entry, rows);
		}

		for (modes) |entry| {
			if (entry.mode.len == 0) continue;

			try rows.append(arena, .{
				.id = try std.fmt.allocPrint(arena, "mode:{s}", .{entry.mode}),
				.kind = "mode",
				.name = entry.name,
				.glyph = entry.glyph,
				.mode = entry.mode,
			});
		}

		for (groups) |entry| {
			if (std.mem.eql(u8, entry.id, "apps")) continue;
			if (parentOf(entry.id).len > 0 and search.len == 0) continue;

			try appendGroup(arena, entry, rows);
		}
	}

	fn vmRows(self: *Launcher, arena: Allocator, search: []const u8, rows: *std.ArrayListUnmanaged(Row)) !void {
		const source = self.vms orelse return;
		const list = source.info(arena) catch return;

		for (list) |vm| {
			if (search.len > 0 and std.mem.indexOf(u8, vm.name, search) == null) continue;

			try rows.append(arena, .{
				.id = try std.fmt.allocPrint(arena, "vm:{s}", .{vm.name}),
				.kind = "vm",
				.name = vm.name,
				.glyph = glyph_vm,
				.detail = try std.fmt.allocPrint(arena, "{s}  {d} MB  {d} cores", .{ @tagName(vm.tier), vm.mem_mb, vm.cores }),
			});
		}
	}

	fn savedRows(self: *Launcher, arena: Allocator, rows: *std.ArrayListUnmanaged(Row)) !void {
		for (self.saved.items) |entry| {
			try rows.append(arena, .{
				.id = try std.fmt.allocPrint(arena, "saved:{s}", .{entry.name}),
				.kind = "saved",
				.name = try arena.dupe(u8, entry.name),
				.glyph = glyph_command,
				.command = try arena.dupe(u8, entry.command),
			});
		}
	}

	fn appsView(self: *Launcher, arena: Allocator, search: []const u8, rows: *std.ArrayListUnmanaged(Row)) !void {
		const apps = self.apps orelse return;

		const ctx = struct {
			arena: Allocator,
			rows: *std.ArrayListUnmanaged(Row),

			fn run(state: @This(), entries: []const appsmod.Entry) void {
				for (entries) |entry| {
					if (isIgnored(entry.id)) continue;
					if (isDropped(entry.id)) continue;

					const id = state.arena.dupe(u8, entry.id) catch continue;
					const keywords = state.arena.alloc([]const u8, 1) catch continue;
					keywords[0] = id;

					state.rows.append(state.arena, .{
						.id = std.fmt.allocPrint(state.arena, "app:{s}", .{id}) catch continue,
						.kind = "app",
						.name = state.arena.dupe(u8, nameAlias(entry.id, entry.name)) catch continue,
						.glyph = "",
						.app_id = id,
						.command = state.arena.dupe(u8, entry.command) catch continue,
						.keywords = keywords,
					}) catch continue;
				}
			}
		}{ .arena = arena, .rows = rows };

		_ = search;
		apps.view(ctx, @TypeOf(ctx).run);
	}

	fn buildProcs(self: *Launcher, arena: Allocator, search: []const u8, rows: *std.ArrayListUnmanaged(Row)) !void {
		const system = self.system orelse return;

		const all = try system.allRows(arena);

		for (all) |*entry| {
			const name = entry.getName();

			if (!containsIgnoreCase(name, search)) continue;

			const copy = try arena.dupe(u8, name);

			try rows.append(arena, .{
				.id = try std.fmt.allocPrint(arena, "proc:{d}", .{entry.pid}),
				.kind = "proc",
				.name = copy,
				.glyph = glyph_process,
				.app_id = copy,
				.pid = entry.pid,
				.value = entry.cpu,
				.memory = entry.rss_kb,
			});
		}

		std.mem.sort(Row, rows.items, {}, struct {
			fn less(_: void, a: Row, b: Row) bool {
				if (a.memory != b.memory) return a.memory > b.memory;

				return a.value > b.value;
			}
		}.less);
	}

	fn buildClips(self: *Launcher, arena: Allocator, search: []const u8, rows: *std.ArrayListUnmanaged(Row)) !void {
		for (self.clips.items) |entry| {
			const name = if (std.mem.eql(u8, entry.kind, "image")) "Image" else entry.text;

			if (!containsIgnoreCase(name, search)) continue;

			const id = try arena.dupe(u8, entry.id);
			const image = std.mem.eql(u8, entry.kind, "image");

			try rows.append(arena, .{
				.id = try std.fmt.allocPrint(arena, "clip:{s}", .{id}),
				.kind = "clip",
				.name = try arena.dupe(u8, name),
				.glyph = if (image) glyph_image else glyph_clip,
				.app_id = try arena.dupe(u8, entry.app),
				.clip_id = id,
				.image = std.mem.eql(u8, entry.kind, "image"),
			});
		}
	}

	fn fileRows(self: *Launcher, arena: Allocator, ranked: []Row, search: []const u8) ![]Row {
		const files = try self.cachedFiles(search);
		var out: std.ArrayListUnmanaged(Row) = .empty;
		const lead = @min(ranked.len, file_after);
		try out.appendSlice(arena, ranked[0..lead]);
		try out.appendSlice(arena, files);
		try out.appendSlice(arena, ranked[lead..]);
		return out.items;
	}

	fn fileGeneration(self: *Launcher) u64 {
		const recent: u64 = if (self.recent) |found| found.version.load(.acquire) else 0;
		return self.files_gen.load(.acquire) +% recent;
	}

	fn cachedFiles(self: *Launcher, search: []const u8) ![]const Row {
		const limit = file_page * self.file_pages;
		const generation = self.fileGeneration();
		if (self.file_valid and generation == self.file_generation and limit == self.file_limit and std.mem.eql(u8, search, self.file_query)) return self.file_rows;
		self.file_valid = false;
		_ = self.file_cache.reset(.retain_capacity);
		const cache = self.file_cache.allocator();
		self.file_query = try cache.dupe(u8, search);
		self.file_rows = try self.findFiles(cache, search, limit);
		self.file_generation = generation;
		self.file_limit = limit;
		self.file_valid = true;
		return self.file_rows;
	}

	fn pathHit(self: *Launcher, arena: Allocator, path: []const u8, needle: []const u8, home: []const u8, fresh: bool) !FileHit {
		const id = try std.fmt.allocPrint(arena, "file:{s}", .{path});
		return .{
			.path = path,
			.id = id,
			.quality = findmod.quality(std.fs.path.basename(path), needle),
			.home = std.mem.startsWith(u8, path, home) and path.len > home.len and path[home.len] == '/',
			.used = (self.usage.get(id) orelse Usage{}).last,
			.depth = std.mem.count(u8, path, "/"),
			.fresh = fresh,
		};
	}

	fn findFiles(self: *Launcher, arena: Allocator, search: []const u8, limit: usize) ![]Row {
		var needle_buf: [256]u8 = undefined;
		const needle = filesmod.fold(&needle_buf, search);
		const ascii = filesmod.isAscii(needle);
		const home = proc.home(self.io, arena);

		var extras: std.ArrayList(FileHit) = .empty;
		var fresh: std.ArrayList([]const u8) = .empty;
		if (self.recent) |recent| try recent.search(arena, search, &fresh);
		for (fresh.items) |path| try extras.append(arena, try self.pathHit(arena, path, needle, home, true));
		var used = self.usage.keyIterator();
		while (used.next()) |key| {
			if (!std.mem.startsWith(u8, key.*, "file:")) continue;
			const path = key.*["file:".len..];
			var folded: [256]u8 = undefined;
			if (!filesmod.matches(std.fs.path.basename(path), needle, ascii, &folded)) continue;
			try extras.append(arena, try self.pathHit(arena, try arena.dupe(u8, path), needle, home, false));
		}

		var first: std.ArrayList(FileHit) = .empty;
		var second: std.ArrayList(FileHit) = .empty;
		try first.appendSlice(arena, extras.items);
		try second.appendSlice(arena, extras.items);

		_ = self.files_wanted.fetchAdd(1, .acq_rel);
		self.files_mutex.lockUncancelable(self.io);
		_ = self.files_wanted.fetchSub(1, .acq_rel);
		defer self.files_mutex.unlock(self.io);
		if (self.files) |*index| if (self.file_dirs) |*dirs| if (self.file_pool != null) {
			const pool = self.file_pool.?;
			const cached = if (limit == file_page and self.file_hits != null) self.file_hits.?.get(search) else null;
			const found = cached orelse try findmod.top(arena, pool, index, dirs, search, limit);
			if (cached == null and limit == file_page) if (self.file_hits) |*hits| hits.put(search, found) catch {};
			var buffer: [std.fs.max_path_bytes]u8 = undefined;
			for ([_][]const findmod.Hit{ found.distinct, found.all }, [_]*std.ArrayList(FileHit){ &first, &second }) |hits, list| {
				for (hits) |hit| {
					const path = try arena.dupe(u8, index.path(&buffer, hit.id()));
					const id = try std.fmt.allocPrint(arena, "file:{s}", .{path});
					try list.append(arena, .{ .path = path, .id = id, .quality = hit.quality(), .home = hit.home(), .used = (self.usage.get(id) orelse Usage{}).last, .depth = hit.depth(), .fresh = false, .dir = hit.dir });
				}
			}
		};
		std.mem.sort(FileHit, first.items, {}, FileHit.less);
		std.mem.sort(FileHit, second.items, {}, FileHit.less);

		var rows: std.ArrayList(Row) = .empty;
		var names: std.StringHashMapUnmanaged(void) = .empty;
		var paths: std.StringHashMapUnmanaged(void) = .empty;
		for ([_][]const FileHit{ first.items, second.items }, [_]bool{ true, false }) |list, distinct| {
			for (list) |hit| {
				if (rows.items.len == limit) break;
				const name = std.fs.path.basename(hit.path);
				if (distinct and names.contains(name)) continue;
				if (self.file_gone.contains(hit.path)) continue;
				if ((try paths.getOrPut(arena, hit.path)).found_existing) continue;
				const dir = hit.dir orelse (statDir(arena, hit.path) orelse continue);
				try names.put(arena, name, {});
				try rows.append(arena, .{
					.id = hit.id,
					.kind = "file",
					.name = name,
					.glyph = "",
					.icons = self.mime.icons(arena, hit.path, dir),
					.detail = std.fs.path.dirname(hit.path) orelse "/",
				});
			}
		}
		self.queueCheck(rows.items);
		if (limit == file_page and search.len <= self.warm_prefix.len) self.queueWarm(search);
		return rows.items;
	}

	fn queueWarm(self: *Launcher, prefix: []const u8) void {
		self.warm_mutex.lockUncancelable(self.io);
		@memcpy(self.warm_prefix[0..prefix.len], prefix);
		self.warm_len = prefix.len;
		self.warm_mutex.unlock(self.io);
		_ = self.warm_epoch.fetchAdd(1, .release);
		self.io.futexWake(u32, &self.warm_epoch.raw, 1);
	}

	fn warmFiles(self: *Launcher) void {
		var seen: u32 = 0;
		var query: [3]u8 = undefined;
		outer: while (true) {
			while (self.warm_epoch.load(.acquire) == seen) self.io.futexWaitUncancelable(u32, &self.warm_epoch.raw, seen);
			seen = self.warm_epoch.load(.acquire);
			self.warm_mutex.lockUncancelable(self.io);
			const len = self.warm_len;
			@memcpy(query[0..len], self.warm_prefix[0..len]);
			self.warm_mutex.unlock(self.io);

			for (findmod.Cache.warm) |char| {
				if (self.warm_epoch.load(.acquire) != seen) continue :outer;
				query[len] = char;
				self.warmOne(query[0 .. len + 1]);
			}
		}
	}

	fn warmOne(self: *Launcher, query: []const u8) void {
		while (self.files_wanted.load(.acquire) > 0) sleep.ms(1);
		self.files_mutex.lockUncancelable(self.io);
		defer self.files_mutex.unlock(self.io);
		const index = if (self.files) |*found| found else return;
		const dirs = if (self.file_dirs) |*found| found else return;
		const pool = self.file_pool orelse return;
		const hits = if (self.file_hits) |*found| found else return;
		if (hits.get(query) != null) return;
		var scratch = std.heap.ArenaAllocator.init(self.allocator);
		defer scratch.deinit();
		const result = findmod.topUnless(scratch.allocator(), pool, index, dirs, query, file_page, &self.files_wanted) catch return;
		hits.put(query, result) catch {};
	}

	fn queueCheck(self: *Launcher, rows: []const Row) void {
		self.check_mutex.lockUncancelable(self.io);
		for (self.check_paths.items) |path| self.allocator.free(path);
		self.check_paths.clearRetainingCapacity();
		for (rows) |row| {
			const path = self.allocator.dupe(u8, row.id["file:".len..]) catch continue;
			self.check_paths.append(self.allocator, path) catch self.allocator.free(path);
		}
		self.check_mutex.unlock(self.io);
		_ = self.check_epoch.fetchAdd(1, .release);
		self.io.futexWake(u32, &self.check_epoch.raw, 1);
	}

	fn checkFiles(self: *Launcher) void {
		var seen: u32 = 0;
		while (true) {
			while (self.check_epoch.load(.acquire) == seen) self.io.futexWaitUncancelable(u32, &self.check_epoch.raw, seen);
			seen = self.check_epoch.load(.acquire);

			self.check_mutex.lockUncancelable(self.io);
			var paths = self.check_paths;
			self.check_paths = .empty;
			self.check_mutex.unlock(self.io);
			defer {
				for (paths.items) |path| self.allocator.free(path);
				paths.deinit(self.allocator);
			}

			var changed = false;
			var usage_changed = false;
			var scratch: [std.fs.max_path_bytes]u8 = undefined;
			for (paths.items) |path| {
				var fixed = std.heap.FixedBufferAllocator.init(&scratch);
				const dir = statDir(fixed.allocator(), path) orelse {
					const key = self.allocator.dupe(u8, path) catch continue;
					const id = std.fmt.allocPrint(self.allocator, "file:{s}", .{path}) catch null;
					self.mutex.lockUncancelable(self.io);
					const entry = self.file_gone.getOrPut(self.allocator, key) catch null;
					if (entry == null or entry.?.found_existing) self.allocator.free(key);
					if (id) |name| {
						if (self.usage.fetchRemove(name)) |old| {
							self.allocator.free(old.key);
							usage_changed = true;
						}
					}
					self.mutex.unlock(self.io);
					if (id) |name| self.allocator.free(name);
					changed = true;
					continue;
				};
				if (!dir and self.mime.learn(path)) changed = true;
			}
			if (usage_changed) self.saveUsage();
			if (!changed) continue;
			_ = self.files_gen.fetchAdd(1, .release);
			self.hub.publishOne("launcher");
		}
	}

	pub fn moreFiles(self: *Launcher) void {
		self.mutex.lockUncancelable(self.io);
		const more = self.file_valid and self.file_rows.len == self.file_limit;
		if (more) self.file_pages += 1;
		self.mutex.unlock(self.io);
		if (more) self.hub.publishOne("launcher");
	}

	pub fn opened(self: *Launcher) void {
		self.mime.warm();
		self.refreshFiles();
	}

	fn refreshFiles(self: *Launcher) void {
		if (self.following.load(.acquire) and self.files != null) return;
		if (fmt.nowMs(self.io) - self.files_scanned.load(.acquire) < file_scan_ms) return;
		if (self.files_building.swap(true, .acq_rel)) return;

		const thread = std.Thread.spawn(.{}, syncFiles, .{self}) catch {
			self.files_building.store(false, .release);
			return;
		};
		thread.detach();
	}

	fn loadFiles(self: *Launcher) void {
		const path = self.cacheFile(self.allocator, "files.idx") catch return;
		defer self.allocator.free(path);
		var loaded = filesmod.load(self.io, path) catch return;
		var dirs = findmod.Dirs.init(self.allocator, &loaded, proc.home(self.io, self.allocator)) catch {
			loaded.deinit();
			return;
		};
		var hits = findmod.Cache.init(self.allocator);
		if (self.file_pool) |pool| hits.fill(pool, &loaded, &dirs, file_page);

		self.files_mutex.lockUncancelable(self.io);
		const old = self.files;
		const old_dirs = self.file_dirs;
		const old_hits = self.file_hits;
		self.files = loaded;
		self.file_dirs = dirs;
		self.file_hits = hits;
		self.files_mutex.unlock(self.io);
		self.mutex.lockUncancelable(self.io);
		var missing = self.file_gone.keyIterator();
		while (missing.next()) |key| self.allocator.free(key.*);
		self.file_gone.clearRetainingCapacity();
		self.mutex.unlock(self.io);
		_ = self.files_gen.fetchAdd(1, .release);
		if (old) |stale| {
			var gone = stale;
			gone.deinit();
		}
		if (old_dirs) |stale| {
			var gone = stale;
			gone.deinit(self.allocator);
		}
		if (old_hits) |stale| {
			var gone = stale;
			gone.deinit();
		}
	}

	fn syncFiles(self: *Launcher) void {
		defer self.files_building.store(false, .release);
		defer self.files_scanned.store(fmt.nowMs(self.io), .release);
		const index = if (self.files) |*loaded| loaded else return self.buildFiles();
		const recent = self.recent orelse return self.buildFiles();
		const changed = buildmod.changes(self.allocator, index, proc.home(self.io, self.allocator), recent) catch return self.buildFiles();
		if (changed > 0) self.hub.publish();
	}

	fn followFiles(self: *Launcher) void {
		var follower: Follower = .{ .launcher = self };
		while (true) {
			followmod.listen(&.{ "/", proc.home(self.io, self.allocator) }, &follower) catch {};
			self.following.store(false, .release);
			follower.drop();
			sleep.ms(60 * 1000);
		}
	}

	pub fn rebuildFiles(self: *Launcher) void {
		if (std.Thread.spawn(.{}, rebuildThread, .{self})) |thread| thread.detach() else |_| {}
	}

	fn rebuildThread(self: *Launcher) void {
		while (self.files_building.swap(true, .acq_rel)) sleep.ms(50);
		defer self.files_building.store(false, .release);
		self.files_fresh.store(true, .release);
		self.buildFiles();
	}

	fn buildFiles(self: *Launcher) void {
		const path = self.cacheFile(self.allocator, "files.idx") catch return;
		defer self.allocator.free(path);
		const started = fmt.nowMs(self.io);
		const mode = if (self.files_fresh.swap(false, .acq_rel)) "fresh" else "reuse";
		const result = exec.run(self.io, self.allocator, &.{ "/proc/self/exe", "files-index", "/", proc.home(self.io, self.allocator), path, mode }) catch return;
		result.deinit(self.allocator);

		self.loadFiles();
		if (self.recent) |recent| recent.prune(started);
		self.hub.publish();
	}

	fn ensureIndex(self: *Launcher) void {
		self.index_mutex.lockUncancelable(self.io);
		defer self.index_mutex.unlock(self.io);

		if (self.index_tried) return;

		self.index_tried = true;
		self.index = loadIndexFile(self.io, self.allocator) catch null;
	}

	fn buildEmoji(self: *Launcher, arena: Allocator, search: []const u8) ![]Row {
		self.ensureIndex();

		const index = self.index orelse return &.{};

		var rows: std.ArrayListUnmanaged(Row) = .empty;

		if (search.len == 0) {
			const half = max_results / 2;
			var emojis: usize = 0;
			var kaomojis: usize = 0;

			for (index.entries) |entry| {
				if (entry.kind != 0) continue;
				if (emojis >= half) break;
				emojis += 1;
				try rows.append(arena, try emojiRow(arena, entry));
			}

			for (index.entries) |entry| {
				if (entry.kind == 0) continue;
				if (kaomojis >= half) break;
				kaomojis += 1;
				try rows.append(arena, try emojiRow(arena, entry));
			}

			return rows.items;
		}

		const needle = try lowerAlloc(arena, search);
		const keyword_scores = try arena.alloc(f64, index.refs.len);
		@memset(keyword_scores, 0);

		for (index.refs, 0..) |ref, at| {
			const off: usize = ref.off;
			const score = fuzzyMatch(index.pool[off .. off + ref.len], needle) orelse continue;
			keyword_scores[at] = score * 0.5;
		}

		for (index.entries) |entry| {
			var best: ?f64 = fuzzyMatch(entry.name_lower, needle);

			const id_from: usize = entry.id_start;
			const id_to = id_from + entry.id_count;

			for (index.ids[id_from..id_to]) |id| {
				const score = keyword_scores[id];
				if (score == 0) continue;
				best = if (best) |value| @max(value, score) else score;
			}

			const score = best orelse continue;
			var row = try emojiRow(arena, entry);
			row.score = score;
			row.pre_scored = true;
			try rows.append(arena, row);
		}

		return self.rank(arena, rows.items, search, false, false);
	}

	fn rank(self: *Launcher, arena: Allocator, rows: []Row, search: []const u8, home: bool, allow_calc: bool) []Row {
		var kept: std.ArrayListUnmanaged(Row) = .empty;

		for (rows) |row| {
			if (search.len == 0 and home) {
				kept.append(arena, row) catch continue;
				continue;
			}

			var score: f64 = 0;

			if (row.pre_scored) {
				score = row.score;
			} else if (rowScore(arena, row, search)) |found| {
				score = found;
			} else {
				continue;
			}

			var next = row;
			next.score = score;

			kept.append(arena, next) catch continue;
		}

		for (kept.items) |*row| {
			if (self.usage.get(row.id)) |entry| {
				row.count = entry.count;
				row.last = entry.last;
			}

			row.power = if (std.mem.eql(u8, row.kind, "action")) 1 else 0;
		}

		if (search.len > 0) {
			std.mem.sort(Row, kept.items, {}, struct {
				fn less(_: void, a: Row, b: Row) bool {
					if (a.power != b.power) return a.power < b.power;

					const a_kaomoji = std.mem.eql(u8, a.kind, "kaomoji");
					const b_kaomoji = std.mem.eql(u8, b.kind, "kaomoji");
					if (a_kaomoji != b_kaomoji) return !a_kaomoji;

					if (a.score != b.score) return a.score > b.score;
					if (a.count != b.count) return a.count > b.count;
					if (a.last != b.last) return a.last > b.last;

					return std.mem.lessThan(u8, a.name, b.name);
				}
			}.less);
		}

		if (search.len == 0 and home and self.all) {
			std.mem.sort(Row, kept.items, {}, struct {
				fn less(_: void, a: Row, b: Row) bool {
					return std.ascii.lessThanIgnoreCase(a.name, b.name);
				}
			}.less);
		}

		var out = kept.items;
		const wants_calc = allow_calc and search.len > 0 and
			!std.mem.startsWith(u8, search, "%");

		if (wants_calc) {
			if (calc.evaluate(arena, search)) |entry| {
				if (arena.alloc(Row, kept.items.len + 1)) |with_calc| {
					with_calc[0] = .{
						.id = "calc",
						.kind = "calc",
						.name = entry.text,
						.glyph = glyph_calc,
						.command = entry.value,
					};

					@memcpy(with_calc[1..], kept.items);
					out = with_calc;
				} else |_| {}
			}
		}

		if (out.len > max_results and !(self.all and home and search.len == 0)) out = out[0..max_results];

		return out;
	}

	fn clipTime(self: *Launcher) i64 {
		for (self.clips.items) |entry| {
			if (std.mem.eql(u8, entry.id, self.clip_id)) return entry.time;
		}

		return 0;
	}

	pub fn render(self: *Launcher, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);
		const arena = self.scratch.allocator();

		const state = self.effective(arena, self.forced, self.group, self.query);
		const rows = self.build(arena, state.mode, state.search) catch &.{};

		var results: std.ArrayListUnmanaged(RowOut) = .empty;

		for (rows) |row| {
			try results.append(arena, .{
				.id = row.id,
				.kind = row.kind,
				.name = row.name,
				.glyph = row.glyph,
				.appId = row.app_id,
				.icons = row.icons,
				.command = row.command,
				.mode = row.mode,
				.group = row.group,
				.clipId = row.clip_id,
				.image = row.image,
				.pid = row.pid,
				.detail = if (row.detail.len > 0) row.detail else detailOf(arena, row) catch "",
				.opensApp = std.mem.eql(u8, row.kind, "mode") and (std.mem.eql(u8, row.mode, "vms") or std.mem.eql(u8, row.mode, "disk")),
				.active = if (row.active) true else null,
				.thumb = if (row.thumb.len > 0) row.thumb else null,
				.surface = if (row.surface.len > 0) row.surface else null,
				.foreground = if (row.foreground.len > 0) row.foreground else null,
				.accents = if (row.accents.len > 0) row.accents else null,
			});
		}

		var pages: std.ArrayListUnmanaged(PageOut) = .empty;
		var at: usize = 0;

		while (at < self.clip_full.len and pages.items.len < self.clip_pages) {
			const end = pageEnd(self.clip_full, at);
			const slice = self.clip_full[at..end];
			const body = pageText(slice);
			try pages.append(arena, .{ .text = body, .tail = slice[body.len..] });
			at = end;
		}

		try writer.print("{f}", .{std.json.fmt(Out{
			.mode = displayMode(state.mode),
			.page = if (std.mem.startsWith(u8, state.mode, "page:")) state.mode["page:".len..] else "",
			.parentGroup = parentOf(self.group),
			.prompt = state.prompt,
			.query = state.search,
			.empty = state.empty,
			.terminal = self.terminal,
			.intent = .{ .query = self.query, .forced = self.forced, .group = self.group },
			.results = results.items,
			.lastFile = lastFileOf(results.items),
			.clip = .{ .id = self.clip_id, .pages = pages.items, .more = at < self.clip_full.len, .path = self.clip_path, .time = self.clipTime(), .words = self.clip_words },
			.history = self.history.items,
			.place = self.place,
		}, .{ .emit_null_optional_fields = false })});
	}
};

fn statDir(arena: Allocator, path: []const u8) ?bool {
	const z = arena.dupeSentinel(u8, path, 0) catch return null;
	var st: std.os.linux.Statx = undefined;
	if (std.os.linux.errno(std.os.linux.statx(std.os.linux.AT.FDCWD, z, 0, .{ .TYPE = true }, &st)) != .SUCCESS) return null;
	return std.posix.S.ISDIR(st.mode);
}

const FileHit = struct {
	dir: ?bool = null,
	path: []const u8,
	id: []const u8,
	quality: u8,
	home: bool,
	used: i64,
	depth: usize,
	fresh: bool,

	fn less(_: void, a: FileHit, b: FileHit) bool {
		if ((a.quality == 0) != (b.quality == 0)) return a.quality == 0;
		if (a.used != b.used) return a.used > b.used;
		if (a.quality != b.quality) return a.quality < b.quality;
		if (a.home != b.home) return a.home;
		if (a.fresh != b.fresh) return a.fresh;
		if (a.depth != b.depth) return a.depth < b.depth;
		return std.mem.lessThan(u8, a.path, b.path);
	}
};

fn preloadIndex(self: *Launcher) void {
	self.ensureIndex();
	self.loadFiles();
	if (self.cacheFile(self.allocator, "files.log")) |log| {
		defer self.allocator.free(log);
		if (recentmod.Recent.create(self.allocator, self.io, proc.home(self.io, self.allocator), log)) |recent| {
			if (recent.start()) self.recent = recent else |_| {}
		} else |_| {}
	} else |_| {}
	self.refreshFiles();
	if (std.Thread.spawn(.{}, Launcher.followFiles, .{self})) |thread| thread.detach() else |_| {}
}

const Follower = struct {
	launcher: *Launcher,
	pending: std.ArrayList([]u8) = .empty,

	pub fn ready(self: *Follower) void {
		self.launcher.following.store(true, .release);
	}

	pub fn partial(self: *Follower) void {
		self.launcher.following.store(false, .release);
		self.launcher.files_scanned.store(0, .release);
	}

	pub fn dir(self: *Follower, path: []const u8) void {
		const copy = self.launcher.allocator.dupe(u8, path) catch return;
		self.pending.append(self.launcher.allocator, copy) catch self.launcher.allocator.free(copy);
	}

	pub fn overflow(self: *Follower) void {
		self.launcher.files_scanned.store(0, .release);
		self.launcher.following.store(false, .release);
		self.launcher.refreshFiles();
		self.launcher.following.store(true, .release);
	}

	pub fn flush(self: *Follower) void {
		const launcher = self.launcher;
		defer self.drop();
		while (launcher.files_building.swap(true, .acq_rel)) sleep.ms(20);
		defer launcher.files_building.store(false, .release);
		const index = if (launcher.files) |*loaded| loaded else return;
		const recent = launcher.recent orelse return;
		const home = proc.home(launcher.io, launcher.allocator);
		for (self.pending.items) |path| {
			buildmod.apply(launcher.allocator, index, path, home, recent) catch return launcher.buildFiles();
		}
		launcher.hub.publish();
	}

	fn drop(self: *Follower) void {
		for (self.pending.items) |path| self.launcher.allocator.free(path);
		self.pending.clearRetainingCapacity();
	}
};

const Wake = struct {
	sock: []u8,
	pid: i64,
	path: []u8,
};

const wake_script = "pgrep -f \"^quickshell -p $1\" >/dev/null || { ulimit -Sn 65536; export MALLOC_ARENA_MAX=2 MALLOC_TRIM_THRESHOLD_=65536 QSG_RENDER_LOOP=basic; setsid quickshell -p \"$1\" >/dev/null 2>&1 & echo $! > \"$XDG_RUNTIME_DIR/qs-launcher.pid\"; }";

fn launcherUp(io: Io, allocator: Allocator, path: []const u8) bool {
	const file = std.fmt.allocPrint(allocator, "{s}/qs-launcher.pid", .{proc.runtimeDir(io, allocator)}) catch return false;
	const body = proc.readFile(io, allocator, file) catch return false;
	const pid = std.fmt.parseInt(i32, std.mem.trim(u8, body, " \t\r\n"), 10) catch return false;

	const cmdline = std.fmt.allocPrint(allocator, "/proc/{d}/cmdline", .{pid}) catch return false;
	const raw = proc.readFile(io, allocator, cmdline) catch return false;

	return std.mem.indexOf(u8, raw, path) != null;
}

fn wakeArgv(allocator: Allocator, path: []const u8) ![]const []const u8 {
	const argv = try allocator.alloc([]const u8, 5);

	argv[0] = "sh";
	argv[1] = "-c";
	argv[2] = wake_script;
	argv[3] = "sh";
	argv[4] = path;

	return argv;
}

const index_magic = "YIDX";
const index_header = 28;
const index_entry = 33;

fn indexPath(io: Io, allocator: Allocator) ![]u8 {
	const home = proc.home(io, allocator);
	const path = try std.fmt.allocPrint(allocator, "{s}/dotfiles/build/assets/launcher-index.bin.gz", .{home});

	if (proc.exists(io, path)) return path;

	allocator.free(path);
	return allocator.dupe(u8, "build/assets/launcher-index.bin.gz");
}

fn readU32(bytes: []const u8, at: usize) u32 {
	return std.mem.readInt(u32, bytes[at..][0..4], .little);
}

fn inPool(pool: []const u8, off: u32, len: u32) bool {
	const start: usize = off;
	const size: usize = len;

	return start <= pool.len and size <= pool.len - start;
}

fn loadIndexFile(io: Io, allocator: Allocator) !*Index {
	const path = try indexPath(io, allocator);
	defer allocator.free(path);

	const compressed = try proc.readFile(io, allocator, path);
	defer allocator.free(compressed);

	if (compressed.len < 18) return error.BadIndex;

	const size = readU32(compressed, compressed.len - 4);
	const data = try allocator.alloc(u8, size);
	errdefer allocator.free(data);

	var input: Io.Reader = .fixed(compressed);
	var window: [std.compress.flate.max_window_len]u8 = undefined;
	var decompress: std.compress.flate.Decompress = .init(&input, .gzip, &window);
	var output: Io.Writer = .fixed(data);
	try decompress.reader.streamExact64(&output, size);
	if (output.end != data.len) return error.BadIndex;

	return parseIndex(allocator, data);
}

fn parseIndex(allocator: Allocator, data: []u8) !*Index {
	if (data.len < index_header or !std.mem.eql(u8, data[0..4], index_magic)) return error.BadIndex;

	const version = readU32(data, 4);
	const entry_count = readU32(data, 8);
	const keyword_count = readU32(data, 12);
	const id_count = readU32(data, 16);
	const id_size = readU32(data, 20);
	const pool_len = readU32(data, 24);

	if (version != 1 or (id_size != 2 and id_size != 4)) return error.BadIndex;

	const pool_end = index_header + @as(usize, pool_len);
	const keywords_end = pool_end + @as(usize, keyword_count) * 8;
	const ids_end = keywords_end + @as(usize, id_count) * id_size;
	const entries_end = ids_end + @as(usize, entry_count) * index_entry;

	if (entries_end > data.len) return error.BadIndex;

	const refs = try allocator.alloc(IndexRef, keyword_count);
	errdefer allocator.free(refs);

	const ids = try allocator.alloc(u32, id_count);
	errdefer allocator.free(ids);

	const entries = try allocator.alloc(IndexEntry, entry_count);
	errdefer allocator.free(entries);

	const index = try allocator.create(Index);
	errdefer allocator.destroy(index);

	index.* = .{
		.data = data,
		.pool = data[index_header..pool_end],
		.refs = refs,
		.ids = ids,
		.entries = entries,
	};

	for (refs, 0..) |*ref, at| {
		const pos = pool_end + at * 8;
		ref.* = .{ .off = readU32(data, pos), .len = readU32(data, pos + 4) };

		if (!inPool(index.pool, ref.off, ref.len)) return error.BadIndex;
	}

	for (ids, 0..) |*id, at| {
		const pos = keywords_end + at * @as(usize, id_size);

		id.* = if (id_size == 2)
			std.mem.readInt(u16, data[pos..][0..2], .little)
		else
			std.mem.readInt(u32, data[pos..][0..4], .little);

		if (id.* >= keyword_count) return error.BadIndex;
	}

	for (entries, 0..) |*entry, at| {
		const pos = ids_end + at * index_entry;
		const id_start = readU32(data, pos + 25);
		const id_len = std.mem.readInt(u16, data[pos + 29 ..][0..2], .little);
		const id_end = @as(usize, id_start) + id_len;

		entry.* = .{
			.kind = data[pos],
			.text = "",
			.name = "",
			.name_lower = "",
			.id_start = id_start,
			.id_count = id_len,
		};

		const text_off = readU32(data, pos + 1);
		const text_len = readU32(data, pos + 5);
		const name_off = readU32(data, pos + 9);
		const name_len = readU32(data, pos + 13);
		const lower_off = readU32(data, pos + 17);
		const lower_len = readU32(data, pos + 21);

		if (!inPool(index.pool, text_off, text_len) or
			!inPool(index.pool, name_off, name_len) or
			!inPool(index.pool, lower_off, lower_len) or
			id_end > ids.len) return error.BadIndex;

		entry.text = index.pool[text_off..][0..text_len];
		entry.name = index.pool[name_off..][0..name_len];
		entry.name_lower = index.pool[lower_off..][0..lower_len];
	}

	return index;
}

fn emojiRow(arena: Allocator, entry: IndexEntry) !Row {
	return .{
		.id = try std.fmt.allocPrint(arena, "emoji:{s}", .{entry.text}),
		.kind = if (entry.kind != 0) "kaomoji" else "emoji",
		.name = entry.name,
		.glyph = entry.text,
	};
}

fn promptOf(mode: ?Mode) []const u8 {
	const entry = mode orelse return glyph_prompt;
	return entry.glyph;
}

fn modeOf(mode: []const u8) ?Mode {
	for (modes) |entry| {
		if (std.mem.eql(u8, entry.mode, mode)) return entry;
	}

	return null;
}

fn groupOf(id: []const u8) ?Group {
	if (id.len == 0) return null;

	for (groups) |entry| {
		if (std.mem.eql(u8, entry.id, id)) return entry;
	}

	return null;
}

fn fontFamilies(allocator: Allocator, text: []const u8) ![]const []const u8 {
	var out: std.ArrayListUnmanaged([]const u8) = .empty;
	var lines = std.mem.tokenizeScalar(u8, text, '\n');

	outer: while (lines.next()) |raw| {
		const family = std.mem.trim(u8, raw, " \t\r");
		if (family.len == 0 or std.mem.indexOfAny(u8, family, ".[") != null) continue;

		for (out.items) |seen| if (std.mem.eql(u8, seen, family)) continue :outer;
		try out.append(allocator, try allocator.dupe(u8, family));
	}

	std.mem.sort([]const u8, out.items, {}, struct {
		fn less(_: void, a: []const u8, b: []const u8) bool {
			return std.ascii.lessThanIgnoreCase(a, b);
		}
	}.less);

	return out.toOwnedSlice(allocator);
}

fn pageFilter(arena: Allocator, rows: []Row, search: []const u8) []Row {
	if (search.len == 0) return rows;

	var kept: std.ArrayListUnmanaged(Row) = .empty;

	for (rows) |row| {
		var next = row;
		next.score = rowScore(arena, row, search) orelse continue;
		kept.append(arena, next) catch continue;
	}

	std.mem.sort(Row, kept.items, {}, struct {
		fn less(_: void, a: Row, b: Row) bool {
			return a.score > b.score;
		}
	}.less);

	return kept.items;
}

fn parentOf(id: []const u8) []const u8 {
	return id[0 .. std.mem.lastIndexOfScalar(u8, id, '/') orelse 0];
}

fn emptyOf(mode: []const u8) []const u8 {
	if (std.mem.eql(u8, mode, "clipboard")) return "Nothing copied yet";
	if (std.mem.eql(u8, mode, "vms")) return "No virtual machines";
	if (std.mem.eql(u8, mode, "procs")) return "";

	return "Nothing matches";
}

const Caffeine = union(enum) {
	toggle,
	on,
	off,
	span: i64,
};

fn caffeineQuery(search: []const u8) ?Caffeine {
	const text = std.mem.trim(u8, search, " \t");
	var words = std.mem.tokenizeAny(u8, text, " \t");
	const head = words.next() orelse return null;

	if (!std.ascii.eqlIgnoreCase(head, "caff") and !std.ascii.eqlIgnoreCase(head, "caffeine")) return null;

	const rest = std.mem.trim(u8, text[head.len..], " \t");

	if (rest.len == 0) return .toggle;
	if (std.ascii.eqlIgnoreCase(rest, "on")) return .on;
	if (std.ascii.eqlIgnoreCase(rest, "off")) return .off;

	return .{ .span = span.parse(rest) orelse return null };
}

fn rememberable(id: []const u8) bool {
	return std.mem.startsWith(u8, id, "app:") or
		std.mem.startsWith(u8, id, "saved:") or
		std.mem.startsWith(u8, id, "cmd:") or
		std.mem.startsWith(u8, id, "emoji:") or
		std.mem.startsWith(u8, id, "wall:") or
		std.mem.startsWith(u8, id, "file:");
}

fn detailOf(arena: Allocator, row: Row) ![]const u8 {
	if (!std.mem.eql(u8, row.kind, "proc")) return "";

	return std.fmt.allocPrint(arena, "{d:>6.1}%   {s:>9}", .{ row.value, try sysmod.kbText(arena, row.memory) });
}

fn displayMode(mode: []const u8) []const u8 {
	if (mode.len == 0) return "apps";
	return mode;
}

fn detectPrefix(query: []const u8) struct { mode: []const u8, text: []const u8 } {
	for (modes) |entry| {
		if (entry.mark.len == 0) continue;
		if (!std.mem.startsWith(u8, query, entry.mark)) continue;

		return .{ .mode = entry.mode, .text = query[entry.mark.len..] };
	}

	return .{ .mode = "", .text = query };
}

fn isIgnored(id: []const u8) bool {
	for (ignored) |name| {
		if (std.mem.eql(u8, id, name)) return true;
	}

	return false;
}

fn isDropped(id: []const u8) bool {
	for (aliases) |alias| {
		for (alias.drop) |name| {
			if (std.mem.eql(u8, id, name)) return true;
		}
	}

	return false;
}

fn nameAlias(id: []const u8, name: []const u8) []const u8 {
	for (aliases) |alias| {
		if (std.mem.eql(u8, id, alias.keep)) return alias.keep;
	}

	return name;
}

fn containsIgnoreCase(text: []const u8, needle: []const u8) bool {
	if (needle.len == 0) return true;
	if (needle.len > text.len) return false;

	var index: usize = 0;

	while (index + needle.len <= text.len) : (index += 1) {
		if (std.ascii.eqlIgnoreCase(text[index .. index + needle.len], needle)) return true;
	}

	return false;
}

fn rowScore(arena: Allocator, row: Row, search: []const u8) ?f64 {
	var best: ?f64 = fuzzyScore(arena, row.name, search);

	for (row.keywords) |keyword| {
		const score = (fuzzyScore(arena, keyword, search) orelse continue) * 0.5;

		best = if (best) |value| @max(value, score) else score;
	}

	return best;
}

fn fuzzyScore(arena: Allocator, text: []const u8, search: []const u8) ?f64 {
	const target = lowerAlloc(arena, text) catch return null;
	const needle = lowerAlloc(arena, search) catch return null;

	return fuzzyMatch(target, needle);
}

fn fuzzyMatch(target: []const u8, needle: []const u8) ?f64 {
	if (needle.len == 0) return 0;
	if (std.mem.eql(u8, target, needle)) return 1000;

	var found = std.mem.indexOf(u8, target, needle) orelse return null;
	var bonus: f64 = 0;

	while (true) {
		if (found == 0) {
			bonus = 200;
			break;
		}

		if (std.mem.indexOfScalar(u8, " -_/.", target[found - 1]) != null) bonus = 100;

		found = std.mem.indexOfPos(u8, target, found + 1, needle) orelse break;
	}

	const slack = @as(f64, @floatFromInt(target.len - needle.len));

	return 100 + bonus - slack * 0.2;
}

fn lowerAlloc(arena: Allocator, text: []const u8) ![]const u8 {
	const out = try arena.alloc(u8, text.len);

	for (text, 0..) |ch, index| {
		out[index] = std.ascii.toLower(ch);
	}

	return out;
}

fn imageMagic(body: []const u8) ?[]const u8 {
	if (body.len > 8 and std.mem.eql(u8, body[0..8], &[_]u8{ 0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a })) return "png";
	if (body.len > 3 and body[0] == 0xff and body[1] == 0xd8 and body[2] == 0xff) return "jpg";
	if (body.len > 6 and (std.mem.startsWith(u8, body, "GIF87a") or std.mem.startsWith(u8, body, "GIF89a"))) return "gif";
	if (body.len > 12 and std.mem.startsWith(u8, body, "RIFF") and std.mem.eql(u8, body[8..12], "WEBP")) return "webp";
	if (body.len > 2 and body[0] == 'B' and body[1] == 'M') return "bmp";

	return null;
}

fn imageFormat(preview: []const u8) []const u8 {
	if (!std.mem.startsWith(u8, preview, "[[")) return "";
	if (std.mem.indexOf(u8, preview, "binary data") == null) return "";

	const formats = [_][]const u8{ "png", "jpeg", "jpg", "gif", "webp", "bmp", "ico", "tiff", "tif" };

	for (formats) |format| {
		if (containsIgnoreCase(preview, format)) return format;
	}

	return "";
}

fn pageEnd(text: []const u8, start: usize) usize {
	const limit = @min(start + page_bytes, text.len);
	if (limit == text.len) return limit;

	const window = text[start..limit];
	if (std.mem.lastIndexOfScalar(u8, window, '\n')) |at| return start + at + 1;
	if (std.mem.lastIndexOfScalar(u8, window, ' ')) |at| return start + at + 1;

	var end = limit;
	while (end > start and (text[end] & 0xC0) == 0x80) end -= 1;

	return if (end > start) end else limit;
}

fn pageText(page: []const u8) []const u8 {
	var end = page.len;
	if (end > 0 and page[end - 1] == '\n') end -= 1;
	if (end > 0 and page[end - 1] == '\r') end -= 1;

	return page[0..end];
}

fn wordCount(text: []const u8) i64 {
	var count: i64 = 0;
	var words = std.mem.tokenizeAny(u8, text, " \t\r\n");

	while (words.next()) |_| count += 1;

	return count;
}

fn sourceOf(sources: []const u8, id: []const u8) []const u8 {
	var lines = std.mem.splitScalar(u8, sources, '\n');

	while (lines.next()) |line| {
		const at = std.mem.indexOfScalar(u8, line, ' ') orelse continue;
		if (!std.mem.eql(u8, std.mem.trim(u8, line[0..at], " \t"), id)) continue;

		return std.mem.trim(u8, line[at + 1 ..], " \t\r");
	}

	return "";
}

test "pages end on lines, then spaces, and never inside a character" {
	var lines: [page_bytes + 100]u8 = undefined;
	@memset(&lines, 'a');
	lines[100] = '\n';
	try std.testing.expectEqual(@as(usize, 101), pageEnd(&lines, 0));
	try std.testing.expectEqualStrings("aa", pageText("aa\r\n"));

	@memset(&lines, 'a');
	lines[page_bytes - 10] = ' ';
	try std.testing.expectEqual(@as(usize, page_bytes - 9), pageEnd(&lines, 0));

	var wide: [page_bytes + 10]u8 = undefined;
	var index: usize = 0;
	while (index + 3 <= wide.len) : (index += 3) @memcpy(wide[index .. index + 3], "日");
	const end = pageEnd(wide[0..index], 0);
	try std.testing.expect(end > 0 and end % 3 == 0);

	try std.testing.expectEqual(@as(usize, 5), pageEnd("short", 0));
}

test "words are counted across any whitespace" {
	try std.testing.expectEqual(@as(i64, 0), wordCount(" \n\t"));
	try std.testing.expectEqual(@as(i64, 4), wordCount("one  two\nthree\tfour\n"));
}

test "clip sources and times are read by id" {
	const body = "12 Alacritty\n13 1730000000\n";

	try std.testing.expectEqualStrings("Alacritty", sourceOf(body, "12"));
	try std.testing.expectEqualStrings("1730000000", sourceOf(body, "13"));
	try std.testing.expectEqualStrings("", sourceOf(body, "14"));
}

test "the caffeine query toggles and takes a span" {
	try std.testing.expectEqual(Caffeine.toggle, std.meta.activeTag(caffeineQuery("caff").?));
	try std.testing.expectEqual(Caffeine.toggle, std.meta.activeTag(caffeineQuery("Caffeine").?));
	try std.testing.expectEqual(Caffeine.on, std.meta.activeTag(caffeineQuery("caff on").?));
	try std.testing.expectEqual(Caffeine.off, std.meta.activeTag(caffeineQuery("caff OFF").?));
	try std.testing.expectEqual(@as(i64, 30), caffeineQuery("caff 30s").?.span);
	try std.testing.expectEqual(@as(i64, 600), caffeineQuery("caff 10m").?.span);
	try std.testing.expectEqual(@as(i64, 7200), caffeineQuery("caff 2 h").?.span);
	try std.testing.expect(caffeineQuery("caff 10") == null);
	try std.testing.expect(caffeineQuery("caff 10x") == null);
	try std.testing.expect(caffeineQuery("caffe") == null);
	try std.testing.expect(caffeineQuery("caff on now") == null);
}

test "fuzzy scores rank the closer match first" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	try std.testing.expect(fuzzyScore(arena.allocator(), "Firefox", "fire") != null);
	try std.testing.expect(fuzzyScore(arena.allocator(), "Firefox", "zzz") == null);
	try std.testing.expect(fuzzyScore(arena.allocator(), "Apps", "as") == null);
	try std.testing.expect(fuzzyScore(arena.allocator(), "Image Viewer", "vi").? > fuzzyScore(arena.allocator(), "Davinci", "vi").?);
	try std.testing.expect(fuzzyScore(arena.allocator(), "foot", "foot").? > fuzzyScore(arena.allocator(), "footclient", "foot").?);

	const sober = Row{ .id = "app:sober", .kind = "app", .name = "Sober", .glyph = "" };
	const power = Row{ .id = "power", .kind = "group", .name = "Power", .glyph = "", .keywords = &.{"sleep"} };
	try std.testing.expect(rowScore(arena.allocator(), sober, "s").? > rowScore(arena.allocator(), power, "s").?);
}

test "the query prefix picks the mode and strips its mark" {
	const prefix = detectPrefix("%firefox");
	try std.testing.expectEqualStrings("procs", prefix.mode);
	try std.testing.expectEqualStrings("firefox", prefix.text);

	const plain = detectPrefix("firefox");
	try std.testing.expectEqualStrings("", plain.mode);
	try std.testing.expectEqualStrings("firefox", plain.text);

	const emoji = detectPrefix(":smile");
	try std.testing.expectEqualStrings("emoji", emoji.mode);
	try std.testing.expectEqualStrings("smile", emoji.text);
}

test "the launcher index reads entries and keywords" {
	const raw = [_]u8{
		89, 73, 68, 88, 1, 0, 0, 0, 1, 0, 0, 0,
		1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0,
		23, 0, 0, 0, 115, 109, 105, 108, 101, 240, 159, 153,
		130, 83, 109, 105, 108, 105, 110, 103, 115, 109, 105, 108,
		105, 110, 103, 0, 0, 0, 0, 5, 0, 0, 0, 0,
		0, 0, 5, 0, 0, 0, 4, 0, 0, 0, 9, 0,
		0, 0, 7, 0, 0, 0, 16, 0, 0, 0, 7, 0,
		0, 0, 0, 0, 0, 0, 1, 0, 0, 0,
	};
	const allocator = std.testing.allocator;

	const index = try parseIndex(allocator, @constCast(&raw)[0..]);
	defer {
		allocator.free(index.refs);
		allocator.free(index.ids);
		allocator.free(index.entries);
		allocator.destroy(index);
	}

	try std.testing.expectEqual(@as(usize, 1), index.entries.len);
	try std.testing.expectEqualStrings("🙂", index.entries[0].text);
	try std.testing.expectEqualStrings("Smiling", index.entries[0].name);
	try std.testing.expectEqualStrings("smiling", index.entries[0].name_lower);
	try std.testing.expectEqualStrings("smile", index.pool[index.refs[0].off..][0..5]);
	try std.testing.expectEqual(@as(u32, 0), index.ids[0]);

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const row = try emojiRow(arena.allocator(), index.entries[0]);
	try std.testing.expectEqualStrings("emoji:🙂", row.id);
	try std.testing.expectEqualStrings("emoji", row.kind);
	try std.testing.expectEqualStrings("Smiling", row.name);
}

test "clipboard previews know images from text" {
	try std.testing.expectEqualStrings("png", imageFormat("[[ binary data 100x100 png 4.2 KiB ]]"));
	try std.testing.expectEqualStrings("", imageFormat("just some text"));
	try std.testing.expectEqualStrings("helium", sourceOf("1622 Alacritty\n1625 helium\n", "1625"));
	try std.testing.expectEqualStrings("Alacritty", sourceOf("1622 Alacritty\n1625 helium\n", "1622"));
	try std.testing.expectEqualStrings("", sourceOf("1622 Alacritty\n", "9"));
}

test "process rows keep every process, heaviest first" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	const system = try sysmod.System.create(allocator, io, &hub, null);
	const self = try Launcher.create(allocator, io, &hub);
	self.system = system;

	try system.all.append(allocator, .{ .pid = 7, .cpu = 0, .rss_kb = 100 });
	try system.all.append(allocator, .{ .pid = 8, .cpu = 9, .rss_kb = 400 });
	try system.all.append(allocator, .{ .pid = 9, .cpu = 3, .rss_kb = 200 });
	try system.all.append(allocator, .{ .pid = 10, .cpu = 6, .rss_kb = 200 });

	var rows: std.ArrayListUnmanaged(Row) = .empty;

	try self.buildProcs(allocator, "", &rows);

	try std.testing.expectEqual(4, rows.items.len);
	try std.testing.expectEqual(@as(i32, 8), rows.items[0].pid);
	try std.testing.expectEqual(@as(i32, 10), rows.items[1].pid);
	try std.testing.expectEqual(@as(i32, 9), rows.items[2].pid);
	try std.testing.expectEqual(@as(i32, 7), rows.items[3].pid);
}

test "process detail shows cpu and ram" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	try std.testing.expectEqualStrings("  12.5%      1.5 MB", try detailOf(arena.allocator(), .{ .id = "", .kind = "proc", .name = "", .glyph = "", .value = 12.5, .memory = 1536 }));
}

test "every mode id renders rows of its own kind" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	const system = try sysmod.System.create(allocator, io, &hub, null);
	const self = try Launcher.create(allocator, io, &hub);
	self.system = system;

	try system.all.append(allocator, .{ .pid = 7, .cpu = 4 });
	try self.clips.append(allocator, .{
		.id = try allocator.dupe(u8, "9"),
		.text = try allocator.dupe(u8, "hello"),
		.kind = try allocator.dupe(u8, "text"),
		.format = try allocator.dupe(u8, ""),
		.app = try allocator.dupe(u8, ""),
	});

	for (modes) |mode| {
		const view = self.effective(allocator, mode.mode, "", "");
		try std.testing.expectEqualStrings(mode.mode, view.mode);

		const rows = try self.build(allocator, view.mode, view.search);

		for (rows) |row| {
			const own = if (std.mem.eql(u8, mode.mode, "clipboard"))
				std.mem.eql(u8, row.kind, "clip")
			else if (std.mem.eql(u8, mode.mode, "procs"))
				std.mem.eql(u8, row.kind, "proc")
			else if (std.mem.eql(u8, mode.mode, "emoji"))
				std.mem.eql(u8, row.kind, "emoji") or std.mem.eql(u8, row.kind, "kaomoji")
			else if (std.mem.eql(u8, mode.mode, "disk"))
				std.mem.eql(u8, row.kind, "mode")
			else
				false;

			try std.testing.expect(own);
		}

		if (std.mem.eql(u8, mode.mode, "clipboard")) try std.testing.expectEqual(@as(usize, 1), rows.len);
		if (std.mem.eql(u8, mode.mode, "procs")) try std.testing.expectEqual(@as(usize, 1), rows.len);
		if (std.mem.eql(u8, mode.mode, "emoji")) try std.testing.expectEqual(@as(usize, max_results), rows.len);
	}
}

test "the forced mode wins and an unknown token is home" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	const self = try Launcher.create(allocator, io, &hub);

	const clip = self.effective(allocator, "clipboard", "apps", "");
	try std.testing.expectEqualStrings("clipboard", clip.mode);
	try std.testing.expectEqualStrings("Nothing copied yet", clip.empty);

	const junk = self.effective(allocator, "apps", "", "dol");
	try std.testing.expectEqualStrings("", junk.mode);
	try std.testing.expectEqualStrings("apps", displayMode(junk.mode));
	try std.testing.expectEqualStrings("dol", junk.search);

	const group = self.effective(allocator, "", "apps", "");
	try std.testing.expectEqualStrings("group:apps", group.mode);

	const page = self.effective(allocator, "", "appearance/fonts", "");
	try std.testing.expectEqualStrings("page:appearance/fonts", page.mode);

	var rows: std.ArrayListUnmanaged(Row) = .empty;
	try Launcher.childRows(allocator, "appearance", &rows);
	try std.testing.expectEqual(@as(usize, 4), rows.items.len);
	try std.testing.expectEqualStrings("appearance/wallpaper", rows.items[0].group);

	rows = .empty;
	try Launcher.childRows(allocator, "appearance/wallpaper", &rows);
	try std.testing.expectEqual(@as(usize, 2), rows.items.len);
	try std.testing.expectEqualStrings("page:appearance/wallpaper/images", self.effective(allocator, "", rows.items[0].group, "").mode);

	var home: std.ArrayListUnmanaged(Row) = .empty;
	try Launcher.modeRows(allocator, "", &home);
	for (home.items) |row| try std.testing.expect(parentOf(row.group).len == 0);

	const families = try fontFamilies(allocator, "Zed\nalpha\ncursor.pcf\nFixed [Misc]\nZed\n\n");
	try std.testing.expectEqual(@as(usize, 2), families.len);
	try std.testing.expectEqualStrings("alpha", families[0]);

	var named = [_]Row{
		.{ .id = "a", .kind = "font", .name = "Noto Sans", .glyph = "" },
		.{ .id = "b", .kind = "font", .name = "Hack", .glyph = "" },
	};
	try std.testing.expectEqual(@as(usize, 2), pageFilter(allocator, &named, "").len);
	try std.testing.expectEqualStrings("Hack", pageFilter(allocator, &named, "hac")[0].name);

	const unknown_group = self.effective(allocator, "", "nope", "");
	try std.testing.expectEqualStrings("", unknown_group.mode);

	const prefix = self.effective(allocator, "", "", "%x");
	try std.testing.expectEqualStrings("procs", prefix.mode);
	try std.testing.expectEqualStrings("x", prefix.search);
}

test "no match offers web searches in the default browser" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	const self = try Launcher.create(allocator, io, &hub);

	const rows = try self.build(allocator, "", "zz zz");

	try std.testing.expectEqual(web_searches.len, rows.len);

	for (rows, 0..) |row, index| {
		try std.testing.expectEqualStrings("web", row.kind);
		try std.testing.expect(std.mem.startsWith(u8, row.id, "web:"));
		try std.testing.expectEqualStrings(web_searches[index].glyph, row.glyph);
		try std.testing.expect(std.mem.startsWith(u8, row.command, web_searches[index].url));
		try std.testing.expect(std.mem.endsWith(u8, row.command, "zz%20zz"));
	}

	const matched = try self.build(allocator, "", "clip");

	for (matched) |row| try std.testing.expect(!std.mem.eql(u8, row.kind, "web"));
}

test "the snapshot echoes the intent the client asked for" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	const self = try Launcher.create(allocator, io, &hub);

	self.setQuery("dol", "", "", false);

	var out: Writer.Allocating = .init(allocator);
	defer out.deinit();

	try self.render(&out.writer);

	const body = try out.toOwnedSlice();
	defer allocator.free(body);

	try std.testing.expect(std.mem.indexOf(u8, body, "\"intent\":{\"query\":\"dol\",\"forced\":\"\",\"group\":\"\"}") != null);

	self.setQuery("", "clipboard", "", false);

	var next: Writer.Allocating = .init(allocator);
	defer next.deinit();

	try self.render(&next.writer);

	const shifted = try next.toOwnedSlice();
	defer allocator.free(shifted);

	try std.testing.expect(std.mem.indexOf(u8, shifted, "\"intent\":{\"query\":\"\",\"forced\":\"clipboard\",\"group\":\"\"}") != null);
}

test "usage breaks the rank tie" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	const self = try Launcher.create(allocator, io, &hub);

	try self.usage.put(allocator, try allocator.dupe(u8, "app:used"), .{ .count = 9, .last = 99 });

	var rows = [_]Row{
		.{ .id = "app:plain", .kind = "app", .name = "Plum", .glyph = "", .keywords = &.{"plum"} },
		.{ .id = "app:used", .kind = "app", .name = "Puma", .glyph = "", .keywords = &.{"puma"} },
	};

	const ranked = self.rank(allocator, &rows, "p", true, true);

	try std.testing.expectEqualStrings("app:used", ranked[0].id);
}

test "the grid home lists every app" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	var hub: hubmod.Hub = .{ .allocator = allocator, .io = std.testing.io };
	const self = try Launcher.create(allocator, std.testing.io, &hub);

	var rows: [max_results + 5]Row = undefined;
	for (&rows, 0..) |*row, i| row.* = .{ .id = try std.fmt.allocPrint(allocator, "app:{d}", .{i}), .kind = "app", .name = "App", .glyph = "" };

	try std.testing.expectEqual(@as(usize, max_results), self.rank(allocator, &rows, "", true, true).len);

	self.all = true;
	try std.testing.expectEqual(rows.len, self.rank(allocator, &rows, "", true, true).len);
}

test "usage drops file entries whose path is gone" {
	const allocator = std.testing.allocator;
	const io = std.testing.io;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	try tmp.dir.writeFile(io, .{ .sub_path = "keep.txt", .data = "x" });

	const base = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}", .{tmp.sub_path});
	defer allocator.free(base);

	const keep = try std.fmt.allocPrint(allocator, "file:{s}/keep.txt", .{base});
	defer allocator.free(keep);
	const gone = try std.fmt.allocPrint(allocator, "file:{s}/gone.txt", .{base});
	defer allocator.free(gone);

	var usage: std.StringHashMapUnmanaged(Usage) = .empty;
	defer {
		var it = usage.keyIterator();
		while (it.next()) |key| allocator.free(key.*);
		usage.deinit(allocator);
	}

	try usage.put(allocator, try allocator.dupe(u8, keep), .{ .count = 1, .last = 1 });
	try usage.put(allocator, try allocator.dupe(u8, gone), .{ .count = 1, .last = 2 });
	try usage.put(allocator, try allocator.dupe(u8, "app:keep"), .{ .count = 1, .last = 3 });

	try std.testing.expect(Launcher.dropGoneFiles(io, allocator, &usage));
	try std.testing.expect(usage.get(keep) != null);
	try std.testing.expect(usage.get(gone) == null);
	try std.testing.expect(usage.get("app:keep") != null);
}

test "only launcher entries are remembered" {
	try std.testing.expect(rememberable("app:firefox"));
	try std.testing.expect(rememberable("saved:term"));
	try std.testing.expect(rememberable("emoji:🙂"));
	try std.testing.expect(!rememberable("proc:12"));
	try std.testing.expect(!rememberable("clip:9"));
	try std.testing.expect(!rememberable("mode:clipboard"));
	try std.testing.expect(!rememberable("group:apps"));
	try std.testing.expect(!rememberable("win:0xaa"));
	try std.testing.expect(!rememberable("calc"));
	try std.testing.expect(!rememberable(""));
}

test "the launcher spawn passes the path as a shell parameter" {
	try std.testing.expect(std.mem.indexOf(u8, wake_script, "\"$1\"") != null);
	try std.testing.expect(std.mem.indexOf(u8, wake_script, "launcherShell") == null);

	const argv = try wakeArgv(std.testing.allocator, "/home/a b/launcherShell.qml");
	defer std.testing.allocator.free(argv);

	try std.testing.expectEqual(@as(usize, 5), argv.len);
	try std.testing.expectEqualStrings("sh", argv[0]);
	try std.testing.expectEqualStrings("/home/a b/launcherShell.qml", argv[4]);
}


test "launcher position parses two integers and rejects junk" {
	try std.testing.expectEqual(Place{ .x = 12, .y = -4 }, parsePlace("12 -4\n").?);
	try std.testing.expect(parsePlace("12") == null);
	try std.testing.expect(parsePlace("a b") == null);
}

test "launcher history moves a repeat to the end and keeps the newest hundred" {
	const allocator = std.testing.allocator;
	var list: std.ArrayListUnmanaged([]u8) = .empty;
	defer {
		for (list.items) |term| allocator.free(term);
		list.deinit(allocator);
	}

	pushHistory(allocator, &list, " a ");
	pushHistory(allocator, &list, "b");
	pushHistory(allocator, &list, "a");
	pushHistory(allocator, &list, "  ");
	try std.testing.expectEqual(@as(usize, 2), list.items.len);
	try std.testing.expectEqualStrings("b", list.items[0]);
	try std.testing.expectEqualStrings("a", list.items[1]);

	var buf: [8]u8 = undefined;
	for (0..history_max + 5) |i| pushHistory(allocator, &list, try std.fmt.bufPrint(&buf, "t{d}", .{i}));
	try std.testing.expectEqual(@as(usize, history_max), list.items.len);
	try std.testing.expectEqualStrings("t104", list.items[history_max - 1]);
}
