const std = @import("std");
const filesearch = @import("../files/search.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const clipwatch = @import("clipwatch.zig");
const cachepaths = @import("../../lib/sys/paths.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const span = @import("../../lib/text/span.zig");
const calc = @import("../../lib/text/calc.zig");
const json = @import("../../lib/text/json.zig");
const strmod = @import("../../lib/text/str.zig");
const exec = @import("../../lib/sys/exec.zig");
const clipboard = @import("../../lib/sys/clipboard.zig");
const http = @import("../../lib/net/http.zig");
const Settings = @import("../../services/settings.zig").Settings;
const environ = @import("../../lib/sys/environ.zig");
const proc = @import("../../lib/sys/proc.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const fmt = @import("../../lib/text/fmt.zig");
const iconsmod = @import("../../lib/desktop/icons.zig");

const index_mod = @import("index.zig");
const IndexRef = index_mod.IndexRef;
const IndexEntry = index_mod.IndexEntry;
const Index = index_mod.Index;
const loadIndexFile = index_mod.loadIndexFile;
const parseIndex = index_mod.parseIndex;
const catalogue = @import("catalogue.zig");
const Mode = catalogue.Mode;
const Group = catalogue.Group;
const Page = catalogue.Page;
const View = catalogue.View;
const modes = catalogue.modes;
const groups = catalogue.groups;
const aliases = catalogue.aliases;
const web_searches = catalogue.web_searches;
const ignored = catalogue.ignored;
const promptOf = catalogue.promptOf;
const modeOf = catalogue.modeOf;
const groupOf = catalogue.groupOf;
const parentOf = catalogue.parentOf;
const emptyOf = catalogue.emptyOf;
const rememberable = catalogue.rememberable;
const displayMode = catalogue.displayMode;
const detectPrefix = catalogue.detectPrefix;
const isIgnored = catalogue.isIgnored;
const isDropped = catalogue.isDropped;
const nameAlias = catalogue.nameAlias;
const glyph_command = catalogue.glyph_command;
const glyph_calc = catalogue.glyph_calc;
const glyph_clip = catalogue.glyph_clip;
const glyph_image = catalogue.glyph_image;
const glyph_apps = catalogue.glyph_apps;
const glyph_wallpaper = catalogue.glyph_wallpaper;
const glyph_process = catalogue.glyph_process;
const glyph_power = catalogue.glyph_power;
const glyph_appearance = catalogue.glyph_appearance;
const glyph_theme = catalogue.glyph_theme;
const glyph_colors = catalogue.glyph_colors;
const glyph_fonts = catalogue.glyph_fonts;
const glyph_live = catalogue.glyph_live;
const glyph_prompt = catalogue.glyph_prompt;
const glyph_emoji = catalogue.glyph_emoji;
const glyph_caffeine = catalogue.glyph_caffeine;
const state_mod = @import("state.zig");
const Usage = state_mod.Usage;
const usage_svc = @import("../../services/usage.zig");
const persist = @import("../../services/persist.zig");
const programs = @import("../../services/programs.zig");
const Saved = state_mod.Saved;
const Place = @import("../../lib/store/place.zig").Place;
const history_max = state_mod.history_max;
const usage_max = state_mod.usage_max;
const UsageEntry = state_mod.UsageEntry;
const pushHistory = state_mod.pushHistory;
const dropGoneFiles = state_mod.dropGoneFiles;
const actions = @import("actions.zig");
const Wake = actions.Wake;
const rank = @import("../../lib/text/rank.zig");
const clips = @import("clips.zig");
const containsIgnoreCase = rank.containsIgnoreCase;
const fuzzyScore = rank.fuzzyScore;
const fuzzyMatch = rank.fuzzyMatch;
const lowerAlloc = rank.lowerAlloc;
const imageMagic = clips.imageMagic;
const imageFormat = clips.imageFormat;
const pageEnd = clips.pageEnd;
const pageText = clips.pageText;
const wordCount = clips.wordCount;
const sourceOf = clips.sourceOf;
const page_bytes = clips.page_bytes;

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const max_results = 60;
const file_after = 4;
const first_pages = 2;
const more_pages = 2;
const drag_settle_ms = 50;




const Clip = struct {
	id: []u8,
	text: []u8,
	kind: []u8,
	format: []u8,
	app: []u8,
	time: i64 = 0,
};

const Row = struct {
	id: []const u8,
	kind: []const u8,
	name: []const u8,
	glyph: []const u8,
	app_id: []const u8 = "",
	icons: []const []const u8 = &.{},
	command: []const u8 = "",
	complete: []const u8 = "",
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
	picture: []const u8 = "",
};

const RowOut = struct {
	id: []const u8,
	kind: []const u8,
	name: []const u8,
	glyph: []const u8,
	appId: []const u8,
	icons: []const []const u8,
	command: []const u8,
	complete: []const u8 = "",
	mode: []const u8,
	group: []const u8,
	clipId: []const u8,
	image: bool,
	pid: i32,
	detail: []const u8,
	picture: []const u8,
	stays: bool,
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
	caption: []const []const u8,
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
	turn: i64,
	ghost: []const u8,
	revealed: bool,
	recalls: bool,
	grid: bool,
	intent: IntentOut,
	heard: []const u8,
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


pub const Launcher = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	save_mutex: std.Io.Mutex = .init,
	wake_mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	deps: Deps = .{},
	watch: ?*clipwatch.Watch = null,
	query: []u8 = &.{},
	heard: []u8 = &.{},
	forced: []u8 = &.{},
	group: []u8 = &.{},
	all: bool = false,
	terminal: []u8 = &.{},
	clip_full: []u8 = &.{},
	clip_pages: usize = first_pages,
	clip_path: []u8 = &.{},
	clip_id: []u8 = &.{},
	clip_words: i64 = 0,
	fonts: []const []const u8 = &.{},
	fonts_read: bool = false,
	index: ?*Index = null,
	index_tried: bool = false,
	index_mutex: std.Io.Mutex = .init,
	file_search: filesearch.Search = undefined,
	saved: std.ArrayListUnmanaged(Saved) = .empty,
	history: std.ArrayListUnmanaged([]u8) = .empty,
	place: ?Place = null,
	turn: i64 = 0,
	history_at: ?usize = null,
	look: Look = .{},
	dragging: std.atomic.Value(bool) = .init(false),
	process_pictures: std.AutoHashMapUnmanaged(i32, []const u8) = .empty,
	clips: std.ArrayListUnmanaged(Clip) = .empty,
	usage: usage_svc.Map = .empty,

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Launcher {
		const self = try allocator.create(Launcher);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.scratch = std.heap.ArenaAllocator.init(allocator),
		};
		self.file_search = .init(allocator, io, .{
			.ctx = self,
			.lastUsed = lastUsedThunk,
			.usedFiles = usedFilesThunk,
			.forget = forgetFileThunk,
			.changed = filesChangedThunk,
		}, cachepaths.cacheFile(self.io, allocator, "files.idx"), cachepaths.cacheFile(self.io, allocator, "files.log"));

		return self;
	}

	pub fn Hook(comptime Fn: type) type {
		return struct { ctx: *anyopaque, run: *const Fn };
	}

	pub const App = struct { id: []const u8, name: []const u8, command: []const u8 };
	pub const Proc = struct { pid: i32, name: []const u8, cpu: f64, rss_kb: i64 };
	pub const Picture = struct { id: []const u8, name: []const u8, thumb: []const u8 };
	pub const Pictures = struct { active: []const u8, images: []const Picture, live: []const Picture };
	pub const Theme = struct { id: []const u8, active: bool, surface: []const u8, foreground: []const u8, accents: []const []const u8, cover: []const u8 };
	pub const Keep = actions.Keep;

	const Look = struct { spotlight: bool = true, grid: bool = false };

	pub const Deps = struct {
		icons: ?*iconsmod.Icons = null,
		hush: ?Hook(fn (*anyopaque) void) = null,
		apps: ?Hook(fn (*anyopaque, Allocator) anyerror![]const App) = null,
		launch: ?Hook(fn (*anyopaque, []const u8) void) = null,
		focus: ?Hook(fn (*anyopaque, []const u8) void) = null,
		procs: ?Hook(fn (*anyopaque, Allocator) anyerror![]const Proc) = null,
		awake: ?Hook(fn (*anyopaque) bool) = null,
		keep: ?Hook(fn (*anyopaque, Keep) void) = null,
		pictures: ?Hook(fn (*anyopaque, Allocator) anyerror!Pictures) = null,
		themes: ?Hook(fn (*anyopaque, Allocator) anyerror![]const Theme) = null,
	};

	pub fn findFiles(self: *Launcher, arena: Allocator, query: []const u8, limit: usize) ![]const filesearch.Hit {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		return self.file_search.findFiles(arena, query, limit);
	}

	fn pageRows(self: *Launcher, arena: Allocator, id: []const u8, search: []const u8) ![]Row {
		const node = groupOf(id) orelse return &.{};
		var rows: std.ArrayListUnmanaged(Row) = .empty;

		switch (node.page) {
			.none => {},
			.images, .live => if (self.deps.pictures) |source| {
				const list = try source.run(source.ctx, arena);

				if (node.page == .images) {
					for (list.images) |entry| try rows.append(arena, .{
						.id = try std.fmt.allocPrint(arena, "wallpaper:{s}", .{entry.id}),
						.kind = "wallpaper",
						.name = entry.name,
						.glyph = glyph_image,
						.thumb = if (entry.thumb.len > 0) entry.thumb else entry.id,
						.active = std.mem.eql(u8, entry.id, list.active),
					});
				} else {
					for (list.live) |entry| try rows.append(arena, .{
						.id = try std.fmt.allocPrint(arena, "wallpaper:{s}", .{entry.id}),
						.kind = "wallpaper",
						.name = entry.name,
						.glyph = glyph_live,
						.thumb = entry.thumb,
						.active = std.mem.eql(u8, entry.id, list.active),
					});
				}
			},
			.themes, .colors => if (self.deps.themes) |source| {
				const colors = node.page == .colors;

				for (try source.run(source.ctx, arena)) |theme| try rows.append(arena, .{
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
				if (Settings.load(self.io, arena)) |cfg| {
					current = cfg.text("fontFamily", arena) orelse "";
				}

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

	pub const calls = [_]catalog.Call(Launcher){
		.{ .spec = .{ .name = "clipboard", .summary = "Read the text on the clipboard", .args = &.{}, .safety = .confirm }, .run = callClipboard },
		.{ .spec = .{ .name = "copied", .summary = "When something was last copied and how many characters it has, never what it is", .args = &.{}, .safety = .safe, .reads = true }, .run = callCopied },
	};

	pub const commands = [_]catalog.Command(Launcher){
		.{ .spec = .{ .name = "query", .summary = "Set the launcher query, mode and grid filter", .args = &.{ catalog.s("query"), catalog.s("forced"), catalog.s("group"), catalog.b("all") }, .safety = .safe }, .run = cmdQuery },
		.{ .spec = .{ .name = "open", .summary = "Start a launcher visit; open is empty, a mode or a group", .args = &.{ catalog.s("open"), catalog.i("turn") }, .safety = .safe }, .run = cmdOpen },
		.{ .spec = .{ .name = "shut", .summary = "End a launcher visit and keep its search in the history", .args = &.{catalog.b("shut")}, .safety = .safe }, .run = cmdShut },
		.{ .spec = .{ .name = "typed", .summary = "Search the launcher where it is", .args = &.{ catalog.s("typed"), catalog.i("turn") }, .safety = .safe }, .run = cmdTyped },
		.{ .spec = .{ .name = "pick", .summary = "Choose a launcher row: enter it when it is a mode or a group, run it otherwise", .args = &.{ catalog.s("pick"), catalog.i("turn") }, .safety = .safe }, .run = cmdPick },
		.{ .spec = .{ .name = "back", .summary = "Leave the launcher group", .args = &.{ catalog.b("back"), catalog.i("turn") }, .safety = .safe }, .run = cmdBack },
		.{ .spec = .{ .name = "recall", .summary = "Step through the launcher history; recall is -1 for older and 1 for newer", .args = &.{ catalog.i("recall"), catalog.i("turn") }, .safety = .safe }, .run = cmdRecall },
		.{ .spec = .{ .name = "save", .summary = "Save a launcher query", .args = &.{catalog.s("save")}, .safety = .safe }, .run = cmdSave },
		.{ .spec = .{ .name = "history", .summary = "Record a launcher search term", .args = &.{catalog.s("history")}, .safety = .safe }, .run = cmdHistory },
		.{ .spec = .{ .name = "place", .summary = "Store the launcher card position", .args = &.{ catalog.i("x"), catalog.i("y") }, .safety = .safe }, .run = cmdPlace },
		.{ .spec = .{ .name = "remember", .summary = "Bump usage for a launcher entry", .args = &.{catalog.s("remember")}, .safety = .safe }, .run = cmdRemember },
		.{ .spec = .{ .name = "clip", .summary = "Preview a clipboard entry", .args = &.{catalog.s("clip")}, .safety = .safe }, .run = cmdClip },
		.{ .spec = .{ .name = "copyClip", .summary = "Copy a clipboard entry", .args = &.{catalog.s("copyClip")}, .safety = .safe }, .run = cmdCopyClip },
		.{ .spec = .{ .name = "activate", .summary = "Activate a launcher row or appearance value", .args = &.{catalog.s("activate")}, .safety = .safe }, .run = cmdActivate },
		.{ .spec = .{ .name = "copyText", .summary = "Copy launcher text to the clipboard", .args = &.{catalog.s("copyText")}, .safety = .safe }, .run = cmdCopyText },
		.{ .spec = .{ .name = "kill", .summary = "Signal a process by pid", .args = &.{catalog.i("kill")}, .safety = .confirm }, .run = cmdKill },
		.{ .spec = .{ .name = "clips", .summary = "Refresh the clipboard list", .args = &.{catalog.b("clips")}, .safety = .safe }, .run = cmdClips },
		.{ .spec = .{ .name = "opened", .summary = "Mark the launcher as opened", .args = &.{catalog.b("opened")}, .safety = .safe }, .run = cmdOpened },
		.{ .spec = .{ .name = "rebuildFiles", .summary = "Rebuild the file index", .args = &.{catalog.b("rebuildFiles")}, .safety = .safe }, .run = cmdRebuildFiles },
		.{ .spec = .{ .name = "clipMore", .summary = "Load more clipboard entries", .args = &.{catalog.b("clipMore")}, .safety = .safe }, .run = cmdClipMore },
		.{ .spec = .{ .name = "filesMore", .summary = "Load more file results", .args = &.{catalog.b("filesMore")}, .safety = .safe }, .run = cmdFilesMore },
		.{ .spec = .{ .name = "drag", .summary = "Toggle window dragging while the launcher is open", .args = &.{catalog.b("drag")}, .safety = .safe }, .run = cmdDrag },
		.{ .spec = .{ .name = "power", .summary = "Run a configured power action", .args = &.{catalog.i("power")}, .safety = .confirm }, .run = cmdPower },
		.{ .spec = .{ .name = "wake", .summary = "Wake a launcher instance through its socket", .args = &.{ catalog.s("sock"), catalog.i("pid"), catalog.s("path") }, .safety = .safe }, .run = cmdWake },
	};

	pub fn provider(self: *Launcher) hubmod.Provider {
		return hubmod.Provider.of(Launcher, "launcher", self);
	}

	fn cmdQuery(self: *Launcher, value: json.Value) void {
		if (json.field(value, "query") != null) {
			self.setQuery(
				json.textAt(value, "query"),
				json.textAt(value, "forced"),
				json.textAt(value, "group"),
				json.flag(value, "all"),
			);
		}
	}

	fn turnOf(value: json.Value) i64 {
		return json.integer(json.field(value, "turn"));
	}

	fn cmdOpen(self: *Launcher, value: json.Value) void {
		const target = json.textAt(value, "open");
		self.readLook();
		self.hear("");
		self.opened();
		self.drag(true);
		self.enter(turnOf(value), if (modeOf(target) != null) target else "", if (groupOf(target) != null) target else "");
	}

	fn cmdShut(self: *Launcher, value: json.Value) void {
		if (json.flag(value, "shut")) self.shut();
	}

	fn cmdTyped(self: *Launcher, value: json.Value) void {
		if (json.field(value, "typed") == null) return;
		self.seek(turnOf(value), json.textAt(value, "typed"), null);
	}

	fn cmdPick(self: *Launcher, value: json.Value) void {
		const id = json.textAt(value, "pick");
		if (id.len > 0) self.pick(turnOf(value), id);
	}

	fn cmdBack(self: *Launcher, value: json.Value) void {
		if (json.flag(value, "back")) self.back(turnOf(value));
	}

	fn cmdRecall(self: *Launcher, value: json.Value) void {
		if (json.field(value, "recall")) |step| self.recall(turnOf(value), json.integer(step));
	}

	fn cmdSave(self: *Launcher, value: json.Value) void {
		const save = json.textAt(value, "save");
		if (save.len > 0) self.saveQuery(save);
	}

	fn cmdHistory(self: *Launcher, value: json.Value) void {
		const history = json.textAt(value, "history");
		if (history.len > 0) self.addHistory(history);
	}

	fn cmdPlace(self: *Launcher, value: json.Value) void {
		if (json.field(value, "place")) |at| self.setPlace(Place.of(at));
	}

	fn cmdRemember(self: *Launcher, value: json.Value) void {
		const remember_id = json.textAt(value, "remember");
		if (remember_id.len > 0) self.remember(remember_id);
	}

	fn cmdClip(self: *Launcher, value: json.Value) void {
		if (json.field(value, "clip") != null) self.previewClip(json.textAt(value, "clip"));
	}

	fn cmdCopyClip(self: *Launcher, value: json.Value) void {
		const copy = json.textAt(value, "copyClip");
		if (copy.len > 0) self.copyClip(copy);
	}

	fn cmdActivate(self: *Launcher, value: json.Value) void {
		const activate_id = json.textAt(value, "activate");
		if (activate_id.len > 0) self.activate(activate_id);
	}

	fn callClipboard(self: *Launcher, _: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{ .text = try clipboard.readText(self.io, arena.allocator()) }, .{})});
	}

	fn callCopied(self: *Launcher, _: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const at = if (self.watch) |watch| watch.copied_ms.load(.monotonic) else 0;
		const text = clipboard.readText(self.io, arena.allocator()) catch "";
		return std.fmt.allocPrint(allocator, "{{\"at\":{d},\"characters\":{d}}}", .{ at, std.unicode.utf8CountCodepoints(text) catch 0 });
	}

	fn cmdCopyText(self: *Launcher, value: json.Value) void {
		if (json.field(value, "copyText") != null) self.copyText(json.textAt(value, "copyText"));
	}

	fn cmdKill(self: *Launcher, value: json.Value) void {
		const kill = json.integer(json.field(value, "kill"));
		if (kill > 0) self.killProcess(@intCast(kill));
	}

	fn cmdClips(self: *Launcher, value: json.Value) void {
		if (json.flag(value, "clips")) self.refreshClips();
	}

	fn cmdOpened(self: *Launcher, value: json.Value) void {
		if (!json.flag(value, "opened")) return;
		self.hear("");
		self.opened();
	}

	fn cmdRebuildFiles(self: *Launcher, value: json.Value) void {
		if (json.flag(value, "rebuildFiles")) self.rebuildFiles();
	}

	fn cmdClipMore(self: *Launcher, value: json.Value) void {
		if (json.flag(value, "clipMore")) self.moreClip();
	}

	fn cmdFilesMore(self: *Launcher, value: json.Value) void {
		if (json.flag(value, "filesMore")) self.moreFiles();
	}

	fn cmdDrag(self: *Launcher, value: json.Value) void {
		if (json.field(value, "drag") != null) self.drag(json.flag(value, "drag"));
	}

	fn cmdPower(self: *Launcher, value: json.Value) void {
		const power_index = json.integer(json.field(value, "power"));
		if (json.field(value, "power") != null and power_index >= 0) self.power(@intCast(power_index));
	}

	fn cmdWake(self: *Launcher, value: json.Value) void {
		if (json.field(value, "wake")) |target| {
			self.wake(
				json.textAt(target, "sock"),
				json.integer(json.field(target, "pid")),
				json.textAt(target, "path"),
			);
		}
	}


	pub fn start(self: *Launcher, deps: Deps) !void {
		self.deps = deps;
		self.load();

		self.watch = try clipwatch.Watch.create(self.allocator, self.io, self, clipsChanged);
		try self.watch.?.start();

		self.file_search.start();
		const thread = std.Thread.spawn(.{}, preloadIndex, .{self}) catch return;
		thread.detach();
	}

	fn clipsChanged(ctx: *anyopaque) void {
		const self: *Launcher = @ptrCast(@alignCast(ctx));
		self.refreshClips();
	}

	fn cachePath(self: *Launcher, allocator: Allocator, name: []const u8) ![]u8 {
		return std.fmt.allocPrint(allocator, "{s}/launcher/{s}", .{ cachepaths.cacheDir(self.io, allocator), name });
	}

	fn statePath(self: *Launcher, allocator: Allocator, name: []const u8) ![]u8 {
		return std.fmt.allocPrint(allocator, "{s}/launcher/{s}", .{ cachepaths.stateDir(self.io, allocator), name });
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
		const path = self.cachePath(self.allocator, "usage.txt") catch return;
		defer self.allocator.free(path);

		const file = persist.load(self.io, self.allocator, path);
		defer file.deinit(self.allocator);
		const body = file.body;

		var next = state_mod.parseUsage(self.allocator, body);

		// A file removed since it was last used should not come back from the
		// usage list, so drop its entry here and rewrite the file below.
		const pruned = dropGoneFiles(self.io, self.allocator, &next);

		self.mutex.lockUncancelable(self.io);
		self.clearUsage();
		self.usage = next;
		self.mutex.unlock(self.io);

		if (pruned) self.saveUsage();
	}

	fn clearUsage(self: *Launcher) void {
		usage_svc.deinit(&self.usage, self.allocator);
	}

	fn loadSaved(self: *Launcher) void {
		const path = self.statePath(self.allocator, "entries.txt") catch return;
		defer self.allocator.free(path);

		const file = persist.load(self.io, self.allocator, path);
		defer file.deinit(self.allocator);
		const body = file.body;

		const next = state_mod.parseSaved(self.allocator, body);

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
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const command = programs.get(self.io, arena.allocator(), .terminal);
		const name = command[0 .. std.mem.indexOfScalar(u8, command, ' ') orelse command.len];

		self.mutex.lockUncancelable(self.io);
		self.setStr(&self.terminal, name);
		self.mutex.unlock(self.io);
	}


	pub fn refreshClips(self: *Launcher) void {
		const out = clipboard.history(self.io, self.allocator, 60) catch return;
		defer self.allocator.free(out);

		const sources_path = self.cachePath(self.allocator, "clip-apps.txt") catch "";
		defer if (sources_path.len > 0) self.allocator.free(sources_path);

		const sources_file = persist.load(self.io, self.allocator, sources_path);
		defer sources_file.deinit(self.allocator);
		const sources = sources_file.body;

		const times_path = self.cachePath(self.allocator, "clip-times.txt") catch "";
		defer if (times_path.len > 0) self.allocator.free(times_path);

		const times_file = persist.load(self.io, self.allocator, times_path);
		defer times_file.deinit(self.allocator);
		const times = times_file.body;

		var next: std.ArrayListUnmanaged(Clip) = .empty;
		var lines = std.mem.splitScalar(u8, out, '\n');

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

	pub fn hear(self: *Launcher, text: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		self.setStr(&self.heard, text);
		if (text.len > 0) {
			self.setStr(&self.query, text);
			self.history_at = null;
		}
		self.mutex.unlock(self.io);
		self.hub.publishOne("launcher");
	}

	pub fn setQuery(self: *Launcher, query: []const u8, forced: []const u8, group: []const u8, all: bool) void {
		self.mutex.lockUncancelable(self.io);
		self.all = all;
		self.setStr(&self.query, query);
		self.setStr(&self.forced, forced);
		self.setStr(&self.group, group);
		self.mutex.unlock(self.io);

		self.hub.publishOne("launcher");
	}

	fn readLook(self: *Launcher) void {
		const cfg = Settings.load(self.io, self.allocator) orelse return;
		defer cfg.deinit();
		const look: Look = .{ .spotlight = cfg.flag("launcherSpotlight", true), .grid = cfg.flag("launcherGrid", false) };

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		self.look = look;
		self.all = look.grid;
	}

	fn enter(self: *Launcher, turn: i64, forced: []const u8, group: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		self.setStr(&self.forced, forced);
		self.setStr(&self.group, group);
		self.process_pictures.clearRetainingCapacity();
		self.mutex.unlock(self.io);

		self.seek(turn, "", null);
		if (std.mem.eql(u8, forced, "clipboard")) self.refreshClips();
	}

	fn seek(self: *Launcher, turn: i64, query: []const u8, history_at: ?usize) void {
		self.mutex.lockUncancelable(self.io);
		self.turn = turn;
		self.history_at = history_at;
		self.setStr(&self.query, query);
		self.mutex.unlock(self.io);

		self.hub.publishOne("launcher");
	}

	fn pick(self: *Launcher, turn: i64, id: []const u8) void {
		if (std.mem.startsWith(u8, id, "mode:")) return self.enter(turn, id["mode:".len..], "");
		if (std.mem.startsWith(u8, id, "group:")) return self.enter(turn, "", id["group:".len..]);

		var arena_state = std.heap.ArenaAllocator.init(self.allocator);
		defer arena_state.deinit();
		const arena = arena_state.allocator();

		self.mutex.lockUncancelable(self.io);
		const view = catalogue.effective(arena, self.forced, self.group, self.query);
		var term: []const u8 = arena.dupe(u8, self.query) catch "";
		if (term.len == 0) {
			for (self.build(arena, view.mode, view.search) catch &.{}) |row| {
				if (std.mem.eql(u8, row.id, id)) term = row.name;
			}
		}
		self.mutex.unlock(self.io);

		self.activate(id);
		self.remember(id);
		self.addHistory(term);
	}

	fn back(self: *Launcher, turn: i64) void {
		self.mutex.lockUncancelable(self.io);
		const parent = if (self.query.len == 0 and self.group.len > 0) self.allocator.dupe(u8, parentOf(self.group)) catch null else null;
		self.mutex.unlock(self.io);

		const group = parent orelse return;
		defer self.allocator.free(group);
		self.enter(turn, "", group);
	}

	fn recalls(self: *Launcher) bool {
		if (!self.look.spotlight or self.look.grid) return false;
		if (self.forced.len > 0 or self.group.len > 0 or self.history.items.len == 0) return false;
		return self.query.len == 0 or self.history_at != null;
	}

	fn recall(self: *Launcher, turn: i64, step: i64) void {
		self.mutex.lockUncancelable(self.io);
		const found = if (self.recalls()) state_mod.step(self.history.items.len, self.history_at, step) else self.history_at;
		const term = self.allocator.dupe(u8, if (found) |at| self.history.items[at] else if (self.recalls()) "" else self.query) catch {
			self.mutex.unlock(self.io);
			return;
		};
		self.mutex.unlock(self.io);
		defer self.allocator.free(term);

		self.seek(turn, term, found);
	}

	fn shut(self: *Launcher) void {
		self.drag(false);
		if (self.deps.hush) |hook| hook.run(hook.ctx);

		self.mutex.lockUncancelable(self.io);
		const term = self.allocator.dupe(u8, self.query) catch &.{};
		const turn = self.turn;
		self.mutex.unlock(self.io);
		defer self.allocator.free(term);

		self.enter(turn, "", "");
		self.previewClip("");
		if (term.len > 0) self.addHistory(term);
	}

	pub fn remember(self: *Launcher, id: []const u8) void {
		if (!rememberable(id)) return;

		const now = std.Io.Clock.real.now(self.io).toMilliseconds();

		self.mutex.lockUncancelable(self.io);

		usage_svc.bump(&self.usage, self.allocator, id, now);

		self.mutex.unlock(self.io);
		self.file_search.bump();

		self.saveUsage();
	}

	fn saveUsage(self: *Launcher) void {
		self.save_mutex.lockUncancelable(self.io);
		defer self.save_mutex.unlock(self.io);

		const path = self.cachePath(self.allocator, "usage.txt") catch return;
		defer self.allocator.free(path);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();

		var list: std.ArrayListUnmanaged(UsageEntry) = .empty;

		self.mutex.lockUncancelable(self.io);
		var it = self.usage.iterator();
		while (it.next()) |entry| {
			list.append(allocator, .{ .id = entry.key_ptr.*, .usage = entry.value_ptr.* }) catch {};
		}
		self.mutex.unlock(self.io);

		const out = state_mod.formatUsage(self.io, self.allocator, list.items) catch return;
		defer self.allocator.free(out);

		proc.writeFileAtomic(self.io, self.allocator, path, out) catch {};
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

		self.mutex.lockUncancelable(self.io);
		const out = state_mod.formatSaved(self.allocator, self.saved.items) catch {
			self.mutex.unlock(self.io);
			return;
		};
		self.mutex.unlock(self.io);
		defer self.allocator.free(out);

		proc.writeFileAtomic(self.io, self.allocator, path, out) catch {};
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
		self.mutex.lockUncancelable(self.io);
		pushHistory(self.allocator, &self.history, text);
		const out = state_mod.formatHistory(self.allocator, self.history.items) catch {
			self.mutex.unlock(self.io);
			return;
		};
		self.mutex.unlock(self.io);
		defer self.allocator.free(out);

		const path = self.statePath(self.allocator, "history.txt") catch return;
		defer self.allocator.free(path);

		proc.writeFileAtomic(self.io, self.allocator, path, out) catch {};
		self.hub.publish();
	}

	fn loadPlace(self: *Launcher) void {
		const at = Place.load(self.io, self.allocator, "launcher/position.txt");
		self.mutex.lockUncancelable(self.io);
		self.place = at;
		self.mutex.unlock(self.io);
	}

	pub fn setPlace(self: *Launcher, at: Place) void {
		self.mutex.lockUncancelable(self.io);
		const same = std.meta.eql(self.place, at);
		self.place = at;
		self.mutex.unlock(self.io);
		if (same) return;

		at.save(self.io, self.allocator, "launcher/position.txt") catch {};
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

		const result = clipboard.decode(self.io, self.allocator, id) catch return;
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

		clipboard.restore(self.io, self.allocator, id);
	}

	pub fn killProcess(self: *Launcher, pid: i32) void {
		actions.killProcess(self.io, self.allocator, pid);
	}

	pub fn power(self: *Launcher, index: usize) void {
		actions.power(self.io, self.allocator, index);
	}

	/// Window dragging is off while the launcher is open so a drag can move the launcher instead.
	pub fn drag(self: *Launcher, open: bool) void {
		self.dragging.store(open, .release);
		const thread = std.Thread.spawn(.{}, dragThread, .{self}) catch return;
		thread.detach();
	}

	fn dragThread(self: *Launcher) void {
		sleep.ms(drag_settle_ms);
		self.wake_mutex.lockUncancelable(self.io);
		defer self.wake_mutex.unlock(self.io);
		hypr.windowDrag(self.io, self.allocator, !self.dragging.load(.acquire)) catch {};
	}

	pub fn activate(self: *Launcher, id: []const u8) void {
		const target = actions.route(id);

		switch (target.kind) {
			.none => {},
			.app => if (self.deps.launch) |hook| hook.run(hook.ctx, target.arg),
			.win => if (self.deps.focus) |hook| hook.run(hook.ctx, target.arg),
			.clip => self.copyClip(target.arg),
			.saved => self.runSaved(target.arg),
			.open => actions.openUrl(self.io, target.arg),
			.emoji => self.copyText(target.arg),
			.caff => self.caffeine(target.arg),
			.calc => self.copyCalc(),
		}
	}

	fn caffeine(self: *Launcher, arg: []const u8) void {
		const hook = self.deps.keep orelse return;
		hook.run(hook.ctx, actions.parseKeep(arg) orelse return);
	}

	fn copyCalc(self: *Launcher) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();

		self.mutex.lockUncancelable(self.io);
		const view = catalogue.effective(allocator, self.forced, self.group, self.query);
		self.mutex.unlock(self.io);

		const entry = calc.evaluate(allocator, view.search) orelse return;

		self.copyText(entry.value);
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
		actions.runShell(self.io, line);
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

		self.wake_mutex.lockUncancelable(self.io);
		defer self.wake_mutex.unlock(self.io);

		actions.wake(self.io, arena.allocator(), args);
	}

	pub fn copyText(self: *Launcher, text: []const u8) void {
		if (self.watch) |watch| watch.markSelf();

		clipboard.copyDetached(self.allocator, self.io, text);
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
		const source = self.deps.awake orelse return null;
		const trimmed = std.mem.trim(u8, search, " \t");
		const head_len = std.mem.indexOfAny(u8, trimmed, " \t") orelse trimmed.len;

		var rows: std.ArrayListUnmanaged(Row) = .empty;

		switch (action) {
			.toggle => {
				if (source.run(source.ctx)) {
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
		const apps = self.deps.apps orelse return;

		_ = search;
		for (apps.run(apps.ctx, arena) catch return) |entry| {
			if (isIgnored(entry.id)) continue;
			if (isDropped(entry.id)) continue;

			const keywords = arena.alloc([]const u8, 1) catch continue;
			keywords[0] = entry.id;

			rows.append(arena, .{
				.id = std.fmt.allocPrint(arena, "app:{s}", .{entry.id}) catch continue,
				.kind = "app",
				.name = nameAlias(entry.id, entry.name),
				.glyph = "",
				.app_id = entry.id,
				.command = entry.command,
				.keywords = keywords,
			}) catch continue;
		}
	}

	fn buildProcs(self: *Launcher, arena: Allocator, search: []const u8, rows: *std.ArrayListUnmanaged(Row)) !void {
		const procs = self.deps.procs orelse return;

		for (try procs.run(procs.ctx, arena)) |entry| {
			const name = entry.name;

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
		const hits = try self.file_search.page(search);
		var out: std.ArrayListUnmanaged(Row) = .empty;
		const lead = @min(ranked.len, file_after);
		try out.appendSlice(arena, ranked[0..lead]);
		for (hits) |hit| try out.append(arena, .{ .id = hit.id, .kind = "file", .name = hit.name, .glyph = "", .icons = hit.icons, .detail = hit.detail });
		try out.appendSlice(arena, ranked[lead..]);
		return out.items;
	}

	fn lastUsedThunk(ctx: *anyopaque, id: []const u8) i64 {
		const self: *Launcher = @ptrCast(@alignCast(ctx));
		return (self.usage.get(id) orelse Usage{}).last;
	}

	fn usedFilesThunk(ctx: *anyopaque, arena: Allocator) []const []const u8 {
		const self: *Launcher = @ptrCast(@alignCast(ctx));
		var out: std.ArrayListUnmanaged([]const u8) = .empty;
		var used = self.usage.keyIterator();
		while (used.next()) |key| {
			if (std.mem.startsWith(u8, key.*, "file:")) out.append(arena, key.*["file:".len..]) catch break;
		}
		return out.items;
	}

	fn forgetFileThunk(ctx: *anyopaque, path: []const u8) void {
		const self: *Launcher = @ptrCast(@alignCast(ctx));
		const id = std.fmt.allocPrint(self.allocator, "file:{s}", .{path}) catch return;
		defer self.allocator.free(id);
		self.mutex.lockUncancelable(self.io);
		const removed = self.usage.fetchRemove(id);
		self.mutex.unlock(self.io);
		if (removed) |old| {
			self.allocator.free(old.key);
			self.saveUsage();
		}
	}

	fn filesChangedThunk(ctx: *anyopaque) void {
		const self: *Launcher = @ptrCast(@alignCast(ctx));
		self.hub.publishOne("launcher");
	}










	pub fn moreFiles(self: *Launcher) void {
		if (self.file_search.more()) self.hub.publishOne("launcher");
	}

	pub fn opened(self: *Launcher) void {
		self.file_search.opened();
	}





	pub fn rebuildFiles(self: *Launcher) void {
		self.file_search.rebuild();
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
						.name = entry.value,
						.complete = entry.text,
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

	/// The file to draw for a row, under the names the row itself gives.
	fn pictureOf(self: *Launcher, row: Row) []const u8 {
		const icons = self.deps.icons orelse return "";
		for (row.icons) |name| {
			const path = icons.lookup(name).path;
			if (path.len > 0) return path;
		}
		if (row.pid > 0) {
			const known = self.process_pictures.getOrPut(self.allocator, row.pid) catch return icons.lookupPid(row.pid).path;
			if (!known.found_existing) known.value_ptr.* = icons.lookupPid(row.pid).path;
			return known.value_ptr.*;
		}
		return if (row.app_id.len > 0) icons.lookup(row.app_id).path else "";
	}

	fn captionOf(self: *Launcher, arena: Allocator) ![]const []const u8 {
		var out: std.ArrayListUnmanaged([]const u8) = .empty;
		if (self.clip_id.len == 0) return out.items;
		if (self.clip_words > 0) try out.append(arena, try std.fmt.allocPrint(arena, "{d} {s}", .{ self.clip_words, if (self.clip_words == 1) "word" else "words" }));
		const at = self.clipTime();
		if (at > 0) {
			const cfg = Settings.load(self.io, arena);
			const pattern = if (cfg) |found| found.text("launcherClipTimeFormat", arena) orelse clips.clock else clips.clock;
			try out.append(arena, try clips.copiedText(arena, at * 1000, fmt.nowMs(self.io), pattern));
		}
		return out.items;
	}

	pub fn render(self: *Launcher, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);
		const arena = self.scratch.allocator();

		const state = catalogue.effective(arena, self.forced, self.group, self.query);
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
				.complete = row.complete,
				.mode = row.mode,
				.group = row.group,
				.clipId = row.clip_id,
				.image = row.image,
				.pid = row.pid,
				.picture = self.pictureOf(row),
				.stays = catalogue.stays(row.kind),
				.detail = if (row.detail.len > 0) row.detail else detailOf(arena, row) catch "",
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
			.turn = self.turn,
			.ghost = if (rows.len > 0) state_mod.ghost(self.query, if (rows[0].complete.len > 0) rows[0].complete else rows[0].name) else "",
			.revealed = self.look.grid or !self.look.spotlight or self.forced.len > 0 or self.group.len > 0 or self.query.len > 0,
			.recalls = self.recalls(),
			.grid = self.look.grid and (state.mode.len == 0 or std.mem.eql(u8, state.mode, "group:apps")),
			.intent = .{ .query = self.query, .forced = self.forced, .group = self.group },
			.heard = self.heard,
			.results = results.items,
			.lastFile = lastFileOf(results.items),
			.clip = .{ .id = self.clip_id, .pages = pages.items, .more = at < self.clip_full.len, .path = self.clip_path, .time = self.clipTime(), .words = self.clip_words, .caption = try self.captionOf(arena) },
			.history = self.history.items,
			.place = self.place,
		}, .{ .emit_null_optional_fields = false })});
	}
};

fn preloadIndex(self: *Launcher) void {
	self.ensureIndex();
	self.file_search.preload();
}


fn emojiRow(arena: Allocator, entry: IndexEntry) !Row {
	return .{
		.id = try std.fmt.allocPrint(arena, "emoji:{s}", .{entry.text}),
		.kind = if (entry.kind != 0) "kaomoji" else "emoji",
		.name = entry.name,
		.glyph = entry.text,
	};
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

fn detailOf(arena: Allocator, row: Row) ![]const u8 {
	if (!std.mem.eql(u8, row.kind, "proc")) return "";

	return std.fmt.allocPrint(arena, "{d:>6.1}%   {s:>9}", .{ row.value, try fmt.kbText(arena, row.memory) });
}

fn rowScore(arena: Allocator, row: Row, search: []const u8) ?f64 {
	return rank.rowScore(arena, row.name, row.keywords, search);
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

test "an index entry becomes an emoji row" {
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

fn fakeProcs(ctx: *anyopaque, _: Allocator) anyerror![]const Launcher.Proc {
	const list: *const []const Launcher.Proc = @ptrCast(@alignCast(ctx));
	return list.*;
}

test "process rows keep every process, heaviest first" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	const self = try Launcher.create(allocator, io, &hub);
	var procs = [_]Launcher.Proc{
		.{ .pid = 7, .name = "", .cpu = 0, .rss_kb = 100 },
		.{ .pid = 8, .name = "", .cpu = 9, .rss_kb = 400 },
		.{ .pid = 9, .name = "", .cpu = 3, .rss_kb = 200 },
		.{ .pid = 10, .name = "", .cpu = 6, .rss_kb = 200 },
	};
	var list: []const Launcher.Proc = &procs;
	self.deps.procs = .{ .ctx = @ptrCast(&list), .run = fakeProcs };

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
	const self = try Launcher.create(allocator, io, &hub);
	var procs = [_]Launcher.Proc{.{ .pid = 7, .name = "", .cpu = 4, .rss_kb = 0 }};
	var list: []const Launcher.Proc = &procs;
	self.deps.procs = .{ .ctx = @ptrCast(&list), .run = fakeProcs };
	self.deps.awake = .{ .ctx = @ptrCast(&list), .run = struct {
		fn run(_: *anyopaque) bool {
			return false;
		}
	}.run };
	try self.clips.append(allocator, .{
		.id = try allocator.dupe(u8, "9"),
		.text = try allocator.dupe(u8, "hello"),
		.kind = try allocator.dupe(u8, "text"),
		.format = try allocator.dupe(u8, ""),
		.app = try allocator.dupe(u8, ""),
	});

	for (modes) |mode| {
		const view = catalogue.effective(allocator, mode.mode, "", "");
		try std.testing.expectEqualStrings(mode.mode, view.mode);

		const rows = try self.build(allocator, view.mode, view.search);

		for (rows) |row| {
			const own = if (std.mem.eql(u8, mode.mode, "clipboard"))
				std.mem.eql(u8, row.kind, "clip")
			else if (std.mem.eql(u8, mode.mode, "procs"))
				std.mem.eql(u8, row.kind, "proc")
			else if (std.mem.eql(u8, mode.mode, "emoji"))
				std.mem.eql(u8, row.kind, "emoji") or std.mem.eql(u8, row.kind, "kaomoji")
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

	const clip = catalogue.effective(allocator, "clipboard", "apps", "");
	try std.testing.expectEqualStrings("clipboard", clip.mode);
	try std.testing.expectEqualStrings("Nothing copied yet", clip.empty);

	const junk = catalogue.effective(allocator, "apps", "", "dol");
	try std.testing.expectEqualStrings("", junk.mode);
	try std.testing.expectEqualStrings("apps", displayMode(junk.mode));
	try std.testing.expectEqualStrings("dol", junk.search);

	const group = catalogue.effective(allocator, "", "apps", "");
	try std.testing.expectEqualStrings("group:apps", group.mode);

	const page = catalogue.effective(allocator, "", "appearance/fonts", "");
	try std.testing.expectEqualStrings("page:appearance/fonts", page.mode);

	var rows: std.ArrayListUnmanaged(Row) = .empty;
	try Launcher.childRows(allocator, "appearance", &rows);
	try std.testing.expectEqual(@as(usize, 4), rows.items.len);
	try std.testing.expectEqualStrings("appearance/wallpaper", rows.items[0].group);

	rows = .empty;
	try Launcher.childRows(allocator, "appearance/wallpaper", &rows);
	try std.testing.expectEqual(@as(usize, 2), rows.items.len);
	try std.testing.expectEqualStrings("page:appearance/wallpaper/images", catalogue.effective(allocator, "", rows.items[0].group, "").mode);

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

	const unknown_group = catalogue.effective(allocator, "", "nope", "");
	try std.testing.expectEqualStrings("", unknown_group.mode);

	const prefix = catalogue.effective(allocator, "", "", "%x");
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

	try std.testing.expect(dropGoneFiles(io, allocator, &usage));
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

test "a visit enters, goes back, steps through history and ends clean" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	const self = try Launcher.create(allocator, io, &hub);
	for ([_][]const u8{ "old", "new" }) |term| pushHistory(allocator, &self.history, term);

	try std.testing.expect(self.recalls());
	self.recall(1, -1);
	try std.testing.expectEqualStrings("new", self.query);
	self.recall(2, -1);
	self.recall(3, -1);
	try std.testing.expectEqualStrings("old", self.query);
	self.recall(4, 1);
	self.recall(5, 1);
	try std.testing.expectEqualStrings("", self.query);
	try std.testing.expectEqual(@as(?usize, null), self.history_at);

	self.seek(6, "fire", null);
	try std.testing.expect(!self.recalls());
	self.recall(7, -1);
	try std.testing.expectEqualStrings("fire", self.query);

	self.pick(8, "group:appearance/wallpaper");
	try std.testing.expectEqualStrings("", self.query);
	try std.testing.expect(!self.recalls());
	self.back(9);
	try std.testing.expectEqualStrings("appearance", self.group);
	self.seek(10, "x", null);
	self.back(11);
	try std.testing.expectEqualStrings("appearance", self.group);
	try std.testing.expectEqual(@as(i64, 10), self.turn);

	self.pick(12, "mode:emoji");
	try std.testing.expectEqualStrings("emoji", self.forced);
	try std.testing.expectEqualStrings("", self.group);
}
