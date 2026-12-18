const std = @import("std");
const image = @import("../../lib/media/image.zig");
const wayland = @import("../../lib/desktop/wayland.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const inkmod = @import("ink.zig");
const pluginsmod = @import("../plugins/plugins.zig");
const configmod = @import("../settings/config.zig");
const exec = @import("../../lib/sys/exec.zig");
const proc = @import("../../lib/sys/proc.zig");
const persist = @import("../../services/persist.zig");
const pathmod = @import("../../lib/sys/paths.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const inotify = @import("../../lib/sys/watch.zig");
const Settings = @import("../../services/settings.zig").Settings;
const strmod = @import("../../lib/text/str.zig");
const manifest = @import("../../lib/text/manifest.zig");
const terminal = @import("../../engines/terminal/engine.zig");
const grid = @import("../../engines/terminal/grid.zig");

pub const plugin_prefix = "plugin:";

/// The picture of a terminal wallpaper's last stop, saved by the shell's presenter and drawn by
/// wallrender under the live grid, so a new session shows it before the shell is up.
pub fn stillPath(io: Io, allocator: Allocator, id: []const u8) ![]u8 {
	return std.fmt.allocPrint(allocator, "{s}/scene-{s}.png", .{ pathmod.cacheDir(io, allocator), id });
}

/// The plugin id of an active value `plugin:<id>`, or null for a file path.
pub fn pluginId(active: []const u8) ?[]const u8 {
	if (!std.mem.startsWith(u8, active, plugin_prefix)) return null;
	return active[plugin_prefix.len..];
}

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const default_dir = "~/Documents/Wallpaper";
const max_depth = 2;

const thumb_bin = "/usr/bin/vipsthumbnail";
const thumb_px = 480;
const preview_px = 1280;
const jpeg_quality = 80;

const Entry = struct {
	path: []u8,
	name: []u8,
	key: []u8,
	thumb: []u8,
	preview: []u8,
};

pub const EntryOut = struct {
	path: []const u8,
	name: []const u8,
	thumb: []const u8,
	preview: []const u8,
};

const Work = struct {
	key: []u8,
	path: []u8,
	thumb: []u8,
	preview: []u8,
};

pub const PluginOut = struct {
	id: []const u8,
	value: []const u8,
	title: []const u8,
	atlas: []const u8,
	preview: []const u8,
};

const Out = struct {
	dir: []const u8,
	active: []const u8,
	list: []EntryOut,
	plugins: []const PluginOut,
	plugin: ?grid.Status,
};

pub const Hook = struct {
	ctx: *anyopaque,
	run: *const fn (ctx: *anyopaque) void,
};

const control_specs = struct {
	const apply = catalog.Spec{ .name = "apply", .summary = "Apply a wallpaper file or plugin", .args = &.{ catalog.s("path"), catalog.s("transition"), catalog.s("output"), catalog.b("fade"), catalog.i("band") }, .safety = .safe };
	const scan = catalog.Spec{ .name = "scan", .summary = "Rescan the wallpaper folder", .args = &.{catalog.b("scan")}, .safety = .safe };
	const still = catalog.Spec{ .name = "still", .summary = "Show the saved still for a wallpaper plugin", .args = &.{catalog.s("still")}, .safety = .safe };
	const play = catalog.Spec{ .name = "play", .summary = "Resume wallpaper playback", .args = &.{catalog.any("play")}, .safety = .safe };
	const settle = catalog.Spec{ .name = "settle", .summary = "Settle animated wallpaper to its still", .args = &.{catalog.any("settle")}, .safety = .safe };
	const pause = catalog.Spec{ .name = "pause", .summary = "Pause or resume wallpaper playback", .args = &.{catalog.b("pause")}, .safety = .safe };
	const frame = catalog.Spec{ .name = "frame", .summary = "Save a still frame from a video wallpaper", .args = &.{ catalog.s("path"), catalog.n("t") }, .safety = .safe };
	const filmstrip = catalog.Spec{ .name = "filmstrip", .summary = "Extract filmstrip frames from a video wallpaper", .args = &.{catalog.s("path")}, .safety = .safe };
	const preview = catalog.Spec{ .name = "preview", .summary = "Render a preview frame from a video wallpaper", .args = &.{ catalog.s("path"), catalog.n("t") }, .safety = .safe };
	const stats = catalog.Spec{ .name = "stats", .summary = "Read wallpaper renderer counters", .args = &.{}, .safety = .safe, .hidden = true };
};

pub const Control = struct {
	allocator: Allocator,
	io: Io,
	wallpaper: *Wallpaper,
	plugins: *pluginsmod.Plugins,
	config: *configmod.Config,
	ink: *inkmod.Ink,
	terminal: *terminal.Terminal,

	pub const commands = [_]catalog.Command(Control){
		.{ .spec = control_specs.apply, .run = cmdApply },
		.{ .spec = control_specs.scan, .run = cmdScan },
		.{ .spec = control_specs.still, .run = cmdStill },
		.{ .spec = control_specs.play, .run = cmdPlay },
		.{ .spec = control_specs.settle, .run = cmdSettle },
		.{ .spec = control_specs.pause, .run = cmdPause },
		.{ .spec = control_specs.frame, .run = cmdFrame },
	};

	pub const calls = [_]catalog.Call(Control){
		.{ .spec = control_specs.filmstrip, .run = callFilmstrip },
		.{ .spec = control_specs.preview, .run = callPreview },
		.{ .spec = control_specs.frame, .run = callFrame },
		.{ .spec = control_specs.stats, .run = callStats },
	};

	fn applyWallpaper(self: *Control, path: []const u8, band: i64, transition: []const u8, fade: bool, output: []const u8) void {
		if (pluginId(path)) |id| {
			var arena = std.heap.ArenaAllocator.init(self.allocator);
			defer arena.deinit();
			if (pluginsmod.enabledWallpaper(self.io, arena.allocator(), id)) |found| {
				self.wallpaper.save(path);
				if (band > 0) self.ink.set(band, null);
				self.ink.scene(true);
				self.ink.sceneStill(id);
				if (found.ink.len > 0) self.ink.paintAll(found.ink);
				self.terminal.apply(id);
			}
		} else if (path.len > 0) {
			if (output.len == 0) {
				self.wallpaper.save(path);
				if (self.terminal.active()) self.terminal.apply("");
				self.ink.scene(false);
			}
			self.ink.apply(path, band, transition, fade, output);
		}
	}

	fn callJson(self: *Control, arena: Allocator, target: enum { theme, font }, args: anytype) void {
		const body = std.fmt.allocPrint(arena, "{f}", .{std.json.fmt(args, .{})}) catch return;
		const parsed = json.parse(arena, body) catch return;

		_ = switch (target) {
			.theme => self.plugins.call("theme", parsed.value, arena),
			.font => self.config.call("set", parsed.value, arena),
		} catch {};
	}

	pub fn activateAppearance(self: *Control, id: []const u8) bool {
		var arena_state = std.heap.ArenaAllocator.init(self.allocator);
		defer arena_state.deinit();
		const arena = arena_state.allocator();

		if (std.mem.startsWith(u8, id, "wallpaper:")) {
			self.applyWallpaper(id["wallpaper:".len..], 0, "", true, "");
		} else if (std.mem.startsWith(u8, id, "color:")) {
			self.callJson(arena, .theme, .{ .id = id["color:".len..] });
		} else if (std.mem.startsWith(u8, id, "theme:")) {
			const theme = id["theme:".len..];
			self.callJson(arena, .theme, .{ .id = theme });

			const rows = self.plugins.themeRows(arena) catch return true;
			for (rows) |row| {
				if (std.mem.eql(u8, row.id, theme) and row.background.len > 0) self.applyWallpaper(row.background, 0, "", true, "");
			}
		} else if (std.mem.startsWith(u8, id, "font:")) {
			self.callJson(arena, .font, .{ .key = "fontFamily", .value = id["font:".len..] });
		} else {
			return false;
		}

		return true;
	}

	fn cmdApply(self: *Control, value: json.Value) void {
		if (json.field(value, "apply")) |target| {
			const fade = if (json.field(target, "fade")) |_| json.flag(target, "fade") else true;
			self.applyWallpaper(json.textAt(target, "path"), json.integer(json.field(target, "band")), json.textAt(target, "transition"), fade, json.textAt(target, "output"));
		}
	}

	fn cmdScan(self: *Control, value: json.Value) void {
		if (json.flag(value, "scan")) self.wallpaper.reload();
	}

	fn cmdStill(self: *Control, value: json.Value) void {
		const still = json.textAt(value, "still");
		if (still.len > 0) if (self.wallpaper.activePlugin(self.allocator)) |id| {
			defer self.allocator.free(id);
			if (std.mem.eql(u8, id, still)) self.ink.sceneStill(id);
		};
	}

	fn cmdPlay(self: *Control, value: json.Value) void {
		if (json.field(value, "play") == null) return;
		if (self.terminal.active()) self.terminal.play() else wayland.play();
	}

	fn cmdSettle(self: *Control, value: json.Value) void {
		if (json.field(value, "settle") == null) return;
		if (self.terminal.active()) self.terminal.settle() else wayland.settle();
	}

	fn cmdPause(self: *Control, value: json.Value) void {
		if (json.field(value, "pause")) |paused| {
			const flag = paused == .bool and paused.bool;
			if (self.terminal.active()) self.terminal.pause(flag) else wayland.pause(flag);
		}
	}

	fn cmdFrame(self: *Control, value: json.Value) void {
		if (json.field(value, "frame")) |frame| self.ink.saveStill(json.textAt(frame, "path"), json.numberAt(frame, "t"));
	}

	fn callFilmstrip(self: *Control, args: json.Value, alloc: Allocator) anyerror![]u8 {
		return self.ink.call("filmstrip", args, alloc);
	}

	fn callPreview(self: *Control, args: json.Value, alloc: Allocator) anyerror![]u8 {
		return self.ink.call("preview", args, alloc);
	}

	fn callFrame(self: *Control, args: json.Value, alloc: Allocator) anyerror![]u8 {
		return self.ink.call("frame", args, alloc);
	}

	fn callStats(self: *Control, args: json.Value, alloc: Allocator) anyerror![]u8 {
		return self.ink.call("stats", args, alloc);
	}
};

pub const Wallpaper = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	dir: []u8 = &.{},
	active: []u8 = &.{},
	cache: []u8 = &.{},
	entries: std.ArrayListUnmanaged(Entry) = .empty,
	seen_at: std.Io.Timestamp = .zero,
	hook: ?Hook = null,
	working: std.atomic.Value(bool) = .init(false),
	settle_ms: i32 = 300,
	terminal: ?*terminal.Terminal = null,
	found_arena: ?std.heap.ArenaAllocator = null,
	found: []const manifest.Wallpaper = &.{},
	finder: ?*const fn (Io, Allocator) []const manifest.Wallpaper = null,

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Wallpaper {
		const self = try allocator.create(Wallpaper);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.scratch = std.heap.ArenaAllocator.init(allocator),
		};

		return self;
	}

	pub fn provider(self: *Wallpaper) hubmod.Provider {
		var result = hubmod.Provider.of(Wallpaper, "wallpaper", self);
		result.catalog_commands = catalog.specsOf(Control.commands);
		result.catalog_calls = catalog.specsOf(Control.calls);
		return result;
	}


	pub fn start(self: *Wallpaper) !void {
		if (Settings.load(self.io, self.allocator)) |cfg| {
			defer cfg.deinit();
			self.settle_ms = @intCast(@max(0, cfg.int("wallpaperWatchMs", 300)));
		}

		self.reload();

		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();
	}

	fn loop(self: *Wallpaper) void {
		var watcher = inotify.Watcher.init() catch {
			while (true) {
				sleep.ms(2000);
				self.watch();
			}
		};

		self.watchTree(&watcher);

		while (true) {
			if (!watcher.wait(2000)) {
				self.watch();
				continue;
			}

			watcher.drain();

			while (true) {
				sleep.ms(@intCast(self.settle_ms));
				if (!watcher.wait(0)) break;
				watcher.drain();
			}

			self.reload();
			self.watchTree(&watcher);
		}
	}

	fn watchTree(self: *Wallpaper, watcher: *inotify.Watcher) void {
		self.mutex.lockUncancelable(self.io);
		const dir = self.allocator.dupe(u8, self.dir) catch {
			self.mutex.unlock(self.io);
			return;
		};
		self.mutex.unlock(self.io);
		defer self.allocator.free(dir);

		const expanded = expand(self.allocator, proc.home(self.io, self.allocator), dir) catch return;
		defer self.allocator.free(expanded);

		self.watchDir(watcher, expanded, 0);
	}

	fn watchDir(self: *Wallpaper, watcher: *inotify.Watcher, path: []const u8, depth: usize) void {
		const z = self.allocator.allocSentinel(u8, path.len, 0) catch return;
		@memcpy(z, path);
		defer self.allocator.free(z);

		watcher.add(z) catch return;

		var dir = std.Io.Dir.cwd().openDir(self.io, path, .{ .iterate = true }) catch return;
		defer dir.close(self.io);

		var it = dir.iterate();

		while (it.next(self.io) catch null) |item| {
			if (item.kind != .directory or depth + 1 >= max_depth) continue;

			const child = std.fmt.allocPrint(self.allocator, "{s}/{s}", .{ path, item.name }) catch continue;
			defer self.allocator.free(child);

			self.watchDir(watcher, child, depth + 1);
		}
	}

	fn watch(self: *Wallpaper) void {
		const settings = settingsPath(self.io, self.allocator) catch return;
		defer self.allocator.free(settings);

		if (!persist.changed(self.io, settings, self.seen_at)) return;

		self.reload();
	}

	pub fn reload(self: *Wallpaper) void {
		const settings = settingsPath(self.io, self.allocator) catch return;
		defer self.allocator.free(settings);

		const file = persist.load(self.io, self.allocator, settings);
		defer file.deinit(self.allocator);
		const body = file.body;

		var dir: []const u8 = strmod.luaString(body, "wallpaperDir") orelse default_dir;
		if (dir.len == 0) dir = default_dir;

		const active: []const u8 = strmod.luaString(body, "wallpaper") orelse "";

		var next: std.ArrayListUnmanaged(Entry) = .empty;

		const home = proc.home(self.io, self.allocator);
		const expanded = expand(self.allocator, home, dir) catch self.allocator.dupe(u8, dir) catch return;
		defer self.allocator.free(expanded);

		const cache = pathmod.cacheFile(self.io, self.allocator, "wallpaper");
		defer self.allocator.free(cache);

		std.Io.Dir.cwd().createDirPath(self.io, cache) catch {};

		self.scanDir(expanded, &next, 0);

		var found_arena = std.heap.ArenaAllocator.init(self.allocator);
		const found = if (self.finder) |find| find(self.io, found_arena.allocator()) else &.{};

		std.mem.sort(Entry, next.items, {}, struct {
			fn less(_: void, a: Entry, b: Entry) bool {
				return std.mem.lessThan(u8, a.path, b.path);
			}
		}.less);

		for (next.items) |*entry| self.derive(entry, cache);

		self.mutex.lockUncancelable(self.io);
		for (self.entries.items) |entry| freeEntry(self.allocator, entry);
		self.entries.deinit(self.allocator);
		self.entries = next;
		self.setStr(&self.dir, dir);
		self.setStr(&self.active, active);
		if (self.found_arena) |*old| old.deinit();
		self.found_arena = found_arena;
		self.found = found;
		if (self.cache.len == 0) self.cache = self.allocator.dupe(u8, cache) catch &.{};
		if (file.mtime) |at| self.seen_at = at;
		self.mutex.unlock(self.io);

		self.hub.publish();
		self.prune(cache);
		self.ensureWorker();

		if (self.hook) |hook| hook.run(hook.ctx);
	}

	pub fn reloadThunk(ctx: *anyopaque) void {
		const self: *Wallpaper = @ptrCast(@alignCast(ctx));
		self.reload();
	}

	pub fn onRescan(self: *Wallpaper, hook: Hook) void {
		self.hook = hook;
	}

	pub fn paths(self: *Wallpaper, allocator: Allocator) ![][]const u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const out = try allocator.alloc([]const u8, self.entries.items.len);
		var count: usize = 0;

		for (self.entries.items) |entry| {
			out[count] = allocator.dupe(u8, entry.path) catch continue;
			count += 1;
		}

		return out[0..count];
	}

	fn derive(self: *Wallpaper, entry: *Entry, cache: []const u8) void {
		entry.thumb = self.derived(cache, entry.key, "thumb");
		entry.preview = self.derived(cache, entry.key, "preview");
	}

	fn derived(self: *Wallpaper, cache: []const u8, key: []const u8, kind: []const u8) []u8 {
		const path = std.fmt.allocPrint(self.allocator, "{s}/{s}-{s}.jpg", .{ cache, key, kind }) catch return &.{};
		if (proc.exists(self.io, path)) return path;

		self.allocator.free(path);
		return self.allocator.dupe(u8, "") catch &.{};
	}

	fn prune(self: *Wallpaper, cache: []const u8) void {
		var keep = std.StringHashMap(void).init(self.allocator);
		defer {
			var keys = keep.keyIterator();
			while (keys.next()) |key| self.allocator.free(key.*);
			keep.deinit();
		}

		self.mutex.lockUncancelable(self.io);
		for (self.entries.items) |entry| {
			for ([_][]const u8{ "thumb", "preview" }) |kind| {
				const name = std.fmt.allocPrint(self.allocator, "{s}-{s}.jpg", .{ entry.key, kind }) catch continue;
				keep.put(name, {}) catch self.allocator.free(name);
			}
		}
		self.mutex.unlock(self.io);

		var dir = std.Io.Dir.cwd().openDir(self.io, cache, .{ .iterate = true }) catch return;
		defer dir.close(self.io);

		var it = dir.iterate();
		while (it.next(self.io) catch null) |item| {
			if (item.kind != .file) continue;
			if (!std.mem.endsWith(u8, item.name, ".jpg")) continue;
			if (std.mem.endsWith(u8, item.name, ".part.jpg")) continue;
			if (keep.contains(item.name)) continue;

			const path = std.fmt.allocPrint(self.allocator, "{s}/{s}", .{ cache, item.name }) catch continue;
			defer self.allocator.free(path);
			std.Io.Dir.cwd().deleteFile(self.io, path) catch {};
		}
	}

	fn ensureWorker(self: *Wallpaper) void {
		if (self.working.swap(true, .acquire)) return;

		const thread = std.Thread.spawn(.{}, renderLoop, .{self}) catch {
			self.working.store(false, .release);
			return;
		};
		thread.detach();
	}

	fn renderLoop(self: *Wallpaper) void {
		var stalled = false;

		while (true) {
			var work: std.ArrayListUnmanaged(Work) = .empty;

			self.mutex.lockUncancelable(self.io);
			for (self.entries.items) |entry| {
				if (entry.thumb.len > 0 and entry.preview.len > 0) continue;

				work.append(self.allocator, .{
					.key = self.allocator.dupe(u8, entry.key) catch continue,
					.path = self.allocator.dupe(u8, entry.path) catch continue,
					.thumb = std.fmt.allocPrint(self.allocator, "{s}/{s}-thumb.jpg", .{ self.cache, entry.key }) catch &.{},
					.preview = std.fmt.allocPrint(self.allocator, "{s}/{s}-preview.jpg", .{ self.cache, entry.key }) catch &.{},
				}) catch continue;
			}
			self.mutex.unlock(self.io);

			if (work.items.len == 0) {
				work.deinit(self.allocator);
				break;
			}

			var progressed = false;
			for (work.items) |item| progressed = self.renderOne(item) or progressed;

			for (work.items) |item| {
				self.allocator.free(item.key);
				self.allocator.free(item.path);
				self.allocator.free(item.thumb);
				self.allocator.free(item.preview);
			}
			work.deinit(self.allocator);

			if (!progressed) {
				stalled = true;
				break;
			}
		}

		self.working.store(false, .release);
		if (!stalled and self.missing()) self.ensureWorker();
	}

	fn missing(self: *Wallpaper) bool {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		for (self.entries.items) |entry| {
			if (entry.thumb.len == 0 or entry.preview.len == 0) return true;
		}

		return false;
	}

	fn renderOne(self: *Wallpaper, item: Work) bool {
		const thumb = self.convert(item.path, item.thumb, thumb_px);
		const preview = self.convert(item.path, item.preview, preview_px);

		if (!thumb and !preview) return false;

		self.mutex.lockUncancelable(self.io);
		for (self.entries.items) |*entry| {
			if (!std.mem.eql(u8, entry.key, item.key)) continue;

			if (thumb and entry.thumb.len == 0) self.setStr(&entry.thumb, item.thumb);
			if (preview and entry.preview.len == 0) self.setStr(&entry.preview, item.preview);
		}
		self.mutex.unlock(self.io);

		self.hub.publish();
		return true;
	}

	fn convert(self: *Wallpaper, src: []const u8, dest: []const u8, px: u32) bool {
		if (dest.len == 0) return false;
		if (proc.exists(self.io, dest)) return true;

		if (image.isVideo(src)) {
			var arena = std.heap.ArenaAllocator.init(self.allocator);
			defer arena.deinit();
			const a = arena.allocator();
			const src_z = a.dupeSentinel(u8, src, 0) catch return false;
			const dest_z = a.dupeSentinel(u8, dest, 0) catch return false;
			return wayland.thumb(src_z, 0, @intCast(px), jpeg_quality, dest_z);
		}

		const size = std.fmt.allocPrint(self.allocator, "{d}x{d}", .{ px, px }) catch return false;
		defer self.allocator.free(size);

		const part = std.fmt.allocPrint(self.allocator, "{s}.part.jpg", .{dest}) catch return false;
		defer self.allocator.free(part);

		const target = std.fmt.allocPrint(self.allocator, "{s}[Q={d},strip]", .{ part, jpeg_quality }) catch return false;
		defer self.allocator.free(target);

		const result = exec.run(self.io, self.allocator, &.{ thumb_bin, src, "-s", size, "-o", target }) catch return false;
		defer result.deinit(self.allocator);

		if (result.code != 0) {
			std.Io.Dir.cwd().deleteFile(self.io, part) catch {};
			return false;
		}

		std.Io.Dir.cwd().rename(part, std.Io.Dir.cwd(), dest, self.io) catch return false;
		return true;
	}

	fn scanDir(self: *Wallpaper, path: []const u8, out: *std.ArrayListUnmanaged(Entry), depth: usize) void {
		var dir = std.Io.Dir.cwd().openDir(self.io, path, .{ .iterate = true }) catch return;
		defer dir.close(self.io);

		var it = dir.iterate();

		while (it.next(self.io) catch null) |item| {
			const child = std.fmt.allocPrint(self.allocator, "{s}/{s}", .{ path, item.name }) catch continue;
			defer self.allocator.free(child);

			if (item.kind == .directory) {
				if (depth + 1 < max_depth) self.scanDir(child, out, depth + 1);
				continue;
			}

			if (item.kind != .file and item.kind != .sym_link) continue;
			if (!image.supported(item.name)) continue;

			const stat = std.Io.Dir.cwd().statFile(self.io, child, .{}) catch continue;

			out.append(self.allocator, .{
				.path = self.allocator.dupe(u8, child) catch continue,
				.name = nameOf(self.allocator, item.name) catch continue,
				.key = cacheKey(self.allocator, child, stat.mtime.nanoseconds) catch continue,
				.thumb = self.allocator.dupe(u8, "") catch continue,
				.preview = self.allocator.dupe(u8, "") catch continue,
			}) catch continue;
		}
	}

	pub const Listing = struct {
		active: []const u8,
		list: []const EntryOut,
		plugins: []const PluginOut,
	};

	pub fn listing(self: *Wallpaper, arena: Allocator) !Listing {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const list = try arena.alloc(EntryOut, self.entries.items.len);
		for (self.entries.items, list) |entry, *out| out.* = .{
			.path = try arena.dupe(u8, entry.path),
			.name = try arena.dupe(u8, entry.name),
			.thumb = try arena.dupe(u8, entry.thumb),
			.preview = try arena.dupe(u8, entry.preview),
		};

		const found = try arena.alloc(PluginOut, self.found.len);
		for (self.found, found) |plugin, *out| out.* = .{
			.id = try arena.dupe(u8, plugin.id),
			.value = try std.fmt.allocPrint(arena, plugin_prefix ++ "{s}", .{plugin.id}),
			.title = try arena.dupe(u8, plugin.title),
			.atlas = try arena.dupe(u8, plugin.atlas),
			.preview = try arena.dupe(u8, plugin.preview),
		};

		return .{ .active = try arena.dupe(u8, self.active), .list = list, .plugins = found };
	}

	pub fn activePath(self: *Wallpaper, allocator: Allocator) ?[]u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		if (self.active.len == 0 or pluginId(self.active) != null) return null;

		return allocator.dupe(u8, self.active) catch null;
	}

	/// The id of the active wallpaper plugin, null when the active wallpaper is a file.
	pub fn activePlugin(self: *Wallpaper, allocator: Allocator) ?[]u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const id = pluginId(self.active) orelse return null;
		return allocator.dupe(u8, id) catch null;
	}

	pub fn save(self: *Wallpaper, path: []const u8) void {
		const settings = settingsPath(self.io, self.allocator) catch return;
		defer self.allocator.free(settings);

		self.mutex.lockUncancelable(self.io);
		const dir = self.allocator.dupe(u8, self.dir) catch {
			self.mutex.unlock(self.io);
			return;
		};
		self.mutex.unlock(self.io);
		defer self.allocator.free(dir);

		const body = std.fmt.allocPrint(self.allocator, "return {{\n    wallpaper = \"{s}\",\n    wallpaperDir = \"{s}\",\n}}\n", .{ path, dir }) catch return;
		defer self.allocator.free(body);

		const stamp = persist.save(self.io, self.allocator, settings, body) catch null;

		self.mutex.lockUncancelable(self.io);
		self.setStr(&self.active, path);
		if (stamp) |at| self.seen_at = at;
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	fn setStr(self: *Wallpaper, slot: *[]u8, text: []const u8) void {
		strmod.setStr(self.allocator, slot, text) catch {};
	}

	pub fn render(self: *Wallpaper, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);
		const arena = self.scratch.allocator();

		var list: std.ArrayListUnmanaged(EntryOut) = .empty;

		for (self.entries.items) |entry| {
			try list.append(arena, .{
				.path = entry.path,
				.name = entry.name,
				.thumb = entry.thumb,
				.preview = entry.preview,
			});
		}

		var found: std.ArrayListUnmanaged(PluginOut) = .empty;
		for (self.found) |plugin| {
			try found.append(arena, .{
				.id = plugin.id,
				.value = try std.fmt.allocPrint(arena, plugin_prefix ++ "{s}", .{plugin.id}),
				.title = plugin.title,
				.atlas = plugin.atlas,
				.preview = plugin.preview,
			});
		}

		try writer.print("{f}", .{std.json.fmt(Out{
			.dir = self.dir,
			.active = self.active,
			.list = list.items,
			.plugins = found.items,
			.plugin = if (self.terminal) |engine| engine.status(arena) else null,
		}, .{})});
	}
};

fn settingsPath(io: Io, allocator: Allocator) ![]u8 {
	return @constCast(pathmod.stateFile(io, allocator, "settings.lua"));
}

fn expand(allocator: Allocator, home: []const u8, dir: []const u8) ![]u8 {
	if (std.mem.startsWith(u8, dir, "~/")) return std.fmt.allocPrint(allocator, "{s}/{s}", .{ home, dir[2..] });

	return allocator.dupe(u8, dir);
}

fn freeEntry(allocator: Allocator, entry: Entry) void {
	allocator.free(entry.path);
	allocator.free(entry.name);
	allocator.free(entry.key);
	allocator.free(entry.thumb);
	allocator.free(entry.preview);
}

fn cacheKey(allocator: Allocator, path: []const u8, mtime: i128) ![]u8 {
	var hash = std.hash.Wyhash.init(0);
	hash.update(path);
	hash.update(std.mem.asBytes(&mtime));

	var buf: [32]u8 = undefined;
	const stem = stemOf(path, &buf);

	return std.fmt.allocPrint(allocator, "{s}-{x:0>16}", .{ stem, hash.final() });
}

fn stemOf(path: []const u8, buf: *[32]u8) []const u8 {
	const base = std.fs.path.basename(path);
	const dot = std.mem.lastIndexOfScalar(u8, base, '.') orelse base.len;

	var len: usize = 0;
	for (base[0..dot]) |ch| {
		if (len == buf.len) break;
		if (!std.ascii.isAlphanumeric(ch)) continue;

		buf[len] = std.ascii.toLower(ch);
		len += 1;
	}

	if (len == 0) return "wall";
	return buf[0..len];
}

fn nameOf(allocator: Allocator, file: []const u8) ![]u8 {
	const dot = std.mem.lastIndexOfScalar(u8, file, '.') orelse file.len;
	const base = if (dot == 0) file else file[0..dot];
	const trimmed = std.mem.trim(u8, base, " -_");

	const out = try allocator.alloc(u8, trimmed.len);

	for (trimmed, 0..) |ch, index| {
		out[index] = if (ch == '-' or ch == '_') ' ' else ch;
	}

	return out;
}

test "settings values are read from the lua the shell writes" {
	const body =
		\\return {
		\\    wallpaper = "/home/me/wall.png",
		\\    wallpaperDir = "~/Pictures/Walls",
		\\}
	;

	try std.testing.expectEqualStrings("/home/me/wall.png", strmod.luaString(body, "wallpaper").?);
	try std.testing.expectEqualStrings("~/Pictures/Walls", strmod.luaString(body, "wallpaperDir").?);
	try std.testing.expect(strmod.luaString(body, "missing") == null);
	try std.testing.expectEqualStrings("/home/me/wall.png", strmod.luaString(body, "wallpaper").?);
}

test "an active plugin value is not a file path" {
	try std.testing.expectEqualStrings("ascii-torus", pluginId("plugin:ascii-torus").?);
	try std.testing.expect(pluginId("/home/user/wall.png") == null);
}

test "wallpaper files are the ones the picker shows" {
	try std.testing.expect(image.supported("a.PNG"));
	try std.testing.expect(image.supported("b.jpeg"));
	try std.testing.expect(!image.supported("c.txt"));
	try std.testing.expect(!image.supported("noext"));
}

test "the cache key follows the path and its mtime" {
	const a = try cacheKey(std.testing.allocator, "/walls/My Wall 2.jpg", 1000);
	defer std.testing.allocator.free(a);

	const same = try cacheKey(std.testing.allocator, "/walls/My Wall 2.jpg", 1000);
	defer std.testing.allocator.free(same);

	const changed = try cacheKey(std.testing.allocator, "/walls/My Wall 2.jpg", 1001);
	defer std.testing.allocator.free(changed);

	const other = try cacheKey(std.testing.allocator, "/walls/Other.jpg", 1000);
	defer std.testing.allocator.free(other);

	try std.testing.expectEqualStrings(a, same);
	try std.testing.expect(!std.mem.eql(u8, a, changed));
	try std.testing.expect(!std.mem.eql(u8, a, other));
	try std.testing.expect(std.mem.startsWith(u8, a, "mywall2-"));
	try std.testing.expect(std.mem.indexOfScalar(u8, a, '/') == null);
}

test "the scan lists the wallpapers under the directory" {
	const io = std.Io.Threaded.global_single_threaded.io();

	var hub: hubmod.Hub = .{ .allocator = std.testing.allocator, .io = io };
	const self = try Wallpaper.create(std.testing.allocator, io, &hub);
	defer {
		for (self.entries.items) |entry| freeEntry(std.testing.allocator, entry);
		self.entries.deinit(std.testing.allocator);
		std.testing.allocator.free(self.dir);
		std.testing.allocator.free(self.active);
		std.testing.allocator.free(self.cache);
		self.scratch.deinit();
		std.testing.allocator.destroy(self);
	}

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	try tmp.dir.writeFile(io, .{ .sub_path = "one.png", .data = "" });
	try tmp.dir.writeFile(io, .{ .sub_path = "two.JPG", .data = "" });
	try tmp.dir.writeFile(io, .{ .sub_path = "notes.txt", .data = "" });
	try tmp.dir.createDirPath(io, "inner");
	try tmp.dir.writeFile(io, .{ .sub_path = "inner/three-wall.webp", .data = "" });

	var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	const len = try tmp.dir.realPath(io, &buffer);

	var out: std.ArrayListUnmanaged(Entry) = .empty;
	defer {
		for (out.items) |entry| freeEntry(std.testing.allocator, entry);
		out.deinit(std.testing.allocator);
	}

	self.scanDir(buffer[0..len], &out, 0);

	try std.testing.expectEqual(@as(usize, 3), out.items.len);

	var names: [3][]const u8 = undefined;
	for (out.items, 0..) |entry, index| names[index] = entry.name;

	std.mem.sort([]const u8, &names, {}, struct {
		fn less(_: void, a: []const u8, b: []const u8) bool {
			return std.mem.lessThan(u8, a, b);
		}
	}.less);

	try std.testing.expectEqualStrings("one", names[0]);
	try std.testing.expectEqualStrings("three wall", names[1]);
	try std.testing.expectEqualStrings("two", names[2]);
}
