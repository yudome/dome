const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const settings = @import("../../services/settings.zig");
const configmod = @import("../../lib/config/config.zig");
const exec = @import("../../lib/sys/exec.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const proc = @import("../../lib/sys/proc.zig");
const json = @import("../../lib/text/json.zig");
const colormod = @import("../../lib/text/color.zig");
const manifest_mod = @import("../../lib/text/manifest.zig");
const emit = @import("emit.zig");
const escape = @import("../../lib/text/escape.zig");
const hyprplug = @import("hyprplug.zig");
const build = @import("build.zig");
const registry = @import("registry.zig");
const install = @import("install.zig");
const themes_mod = @import("themes.zig");
const loadlist = @import("loadlist.zig");
pub const ThemeRow = themes_mod.ThemeRow;
const ignoredPath = build.ignoredPath;
const writeLuaString = escape.lua;
const writeZshString = escape.zsh;
const writeLuaValue = emit.writeLuaValue;
const writeTomlString = escape.toml;
const writeTomlValue = emit.writeTomlValue;

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;
const Kind = manifest_mod.Kind;
const Manifest = manifest_mod.Manifest;
const parseManifest = manifest_mod.parseManifest;
const validId = @import("../../lib/text/ident.zig").validId;
const satisfies = @import("../../lib/text/version.zig").satisfies;
const default_easing = manifest_mod.default_easing;
pub const atlases = manifest_mod.atlases;
pub const manifestJson = manifest_mod.manifestJson;


pub const Paths = struct {
	load: []const u8,
	repo: []const u8,
	data: []const u8,
	state: []const u8,

	pub fn loaded(self: Paths, allocator: Allocator) ![]u8 {
		return std.fmt.allocPrint(allocator, "{s}/hypr/plugins.lua", .{self.state});
	}

	pub fn theme(self: Paths, allocator: Allocator) ![]u8 {
		return std.fmt.allocPrint(allocator, "{s}/theme.toml", .{self.state});
	}

	pub fn zsh(self: Paths, allocator: Allocator) ![]u8 {
		return std.fmt.allocPrint(allocator, "{s}/plugins.zsh", .{self.state});
	}

	pub fn build(self: Paths, allocator: Allocator, id: []const u8) ![]u8 {
		return std.fmt.allocPrint(allocator, "{s}/build/{s}", .{ self.state, id });
	}

	pub fn commit(self: Paths, allocator: Allocator, id: []const u8) ![]u8 {
		return std.fmt.allocPrint(allocator, "{s}/commits/{s}", .{ self.state, id });
	}
};

pub const Reloaded = struct {
	ctx: *anyopaque,
	run: *const fn (ctx: *anyopaque) void,
};

pub const Row = struct {
	id: []const u8,
	kind: []const u8,
	engine: []const u8 = "",
	version: []const u8,
	source: []const u8,
	dir: []const u8,
	out: []const u8,
	commit: []const u8,
	entry: []const u8,
	load: bool,
	state: []const u8,
	failure: []const u8,
	at: []const u8 = "",
	text: []const u8 = "",
};

const Out = struct {
	list: []const Row,
	shell: []const Corner = &.{},
	themes: []const ThemeRow,
	hyprland: []const u8,
	failure: []const u8,
};

const Corner = struct {
	id: []const u8,
	at: []const u8,
	text: []const u8,
};

fn shellCorners(allocator: Allocator, rows: []const Row) ![]const Corner {
	var out: std.ArrayListUnmanaged(Corner) = .empty;
	for (rows) |row| {
		if (std.mem.eql(u8, row.kind, "shell") and std.mem.eql(u8, row.state, "loaded")) try out.append(allocator, .{ .id = row.id, .at = row.at, .text = row.text });
	}
	return out.items;
}



const Loaded = struct {
	manifest: Manifest,
	dir: []const u8,
	out: []const u8,
	options: ?configmod.Value,
};

const Candidate = struct {
	row: Row,
	manifest: Manifest,
	options: ?configmod.Value,
};

const Color = struct {
	key: []const u8,
	value: []const u8,
	flag: ?bool = null,
};

const Section = struct {
	name: []const u8,
	entries: []const Color,
};

const Theme = struct {
	sections: []const Section,
};

const MergeSection = struct {
	name: []const u8,
	entries: std.ArrayListUnmanaged(Color) = .empty,
};

pub const Plugins = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	notes: ?hubmod.Notify,
	config: ?settings.Hook = null,
	reloaded: ?Reloaded = null,
	paths: Paths,
	live: bool = true,
	mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	rows: []const Row = &.{},
	themes: []const ThemeRow = &.{},
	hyprland: []const u8 = &.{},
	error_text: []const u8 = &.{},
	loaded_changed: bool = false,

	pub fn create(allocator: Allocator, io: Io, hub: *Hub, notes: ?hubmod.Notify) !*Plugins {
		return createAt(allocator, io, hub, notes, defaultPaths(io, allocator));
	}

	pub fn createAt(allocator: Allocator, io: Io, hub: *Hub, notes: ?hubmod.Notify, paths: Paths) !*Plugins {
		const self = try allocator.create(Plugins);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.notes = notes,
			.paths = paths,
			.scratch = std.heap.ArenaAllocator.init(allocator),
		};

		self.ensureDirs();

		return self;
	}

	/// The state folder Hyprland writes its own files to, made before any writer runs.
	fn ensureDirs(self: *Plugins) void {
		const dir = std.fmt.allocPrint(self.allocator, "{s}/hypr", .{self.paths.state}) catch return;
		defer self.allocator.free(dir);
		std.Io.Dir.cwd().createDirPath(self.io, dir) catch {};
	}

	pub fn themeRows(self: *Plugins, arena: Allocator) ![]ThemeRow {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const out = try arena.alloc(ThemeRow, self.themes.len);
		for (self.themes, out) |theme, *row| {
			const accents = try arena.alloc([]const u8, theme.accents.len);
			for (theme.accents, accents) |accent, *copy| copy.* = try arena.dupe(u8, accent);

			row.* = .{
				.id = try arena.dupe(u8, theme.id),
				.active = theme.active,
				.surface = try arena.dupe(u8, theme.surface),
				.foreground = try arena.dupe(u8, theme.foreground),
				.accents = accents,
				.cover = try arena.dupe(u8, theme.cover),
				.background = try arena.dupe(u8, theme.background),
			};
		}

		return out;
	}

	pub const calls = [_]catalog.Call(Plugins){
		.{ .spec = .{ .name = "list", .summary = "List loaded plugins and themes", .args = &.{}, .safety = .safe }, .run = callList },
		.{ .spec = .{ .name = "reload", .summary = "Reload the plugin list", .args = &.{}, .safety = .safe }, .run = callReload },
		.{ .spec = .{ .name = "build", .summary = "Build one plugin", .args = &.{catalog.s("id")}, .safety = .safe }, .run = callBuild },
		.{ .spec = .{ .name = "theme", .summary = "Activate a theme", .args = &.{catalog.s("id")}, .safety = .safe }, .run = callTheme },
		.{ .spec = .{ .name = "load", .summary = "Enable a plugin in the load list", .args = &.{catalog.s("id")}, .safety = .safe }, .run = callLoad },
		.{ .spec = .{ .name = "unload", .summary = "Disable a plugin in the load list", .args = &.{catalog.s("id")}, .safety = .safe }, .run = callUnload },
		.{ .spec = .{ .name = "add", .summary = "Add a plugin from a URL", .args = &.{catalog.s("url")}, .safety = .confirm }, .run = callAdd },
		.{ .spec = .{ .name = "update", .summary = "Update an installed plugin", .args = &.{catalog.s("id")}, .safety = .confirm }, .run = callUpdate },
	};

	pub fn provider(self: *Plugins) hubmod.Provider {
		return hubmod.Provider.of(Plugins, "plugins", self);
	}

	pub fn attachConfig(self: *Plugins, config: settings.Hook) void {
		self.config = config;
	}


	pub fn render(self: *Plugins, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const out = Out{ .list = self.rows, .shell = try shellCorners(arena.allocator(), self.rows), .themes = self.themes, .hyprland = self.hyprland, .failure = self.error_text };
		try writer.print("{f}", .{std.json.fmt(out, .{})});
	}

	pub fn start(self: *Plugins) !void {
		const thread = try std.Thread.spawn(.{}, startThread, .{self});
		thread.detach();
	}

	fn startThread(self: *Plugins) void {
		self.reload();
	}

	pub fn reload(self: *Plugins) void {
		self.mutex.lockUncancelable(self.io);
		self.reloadLockedMode(true);
		self.mutex.unlock(self.io);

		self.hub.publish();
		self.reloadConfig();
	}

	fn reloadConfig(self: *Plugins) void {
		if (self.config) |config| config.run(config.ctx);
		if (self.reloaded) |hook| hook.run(hook.ctx);
	}

	pub fn call(self: *Plugins, method: []const u8, args: std.json.Value, allocator: Allocator) ![]u8 {
		return catalog.dispatchCall(Plugins, self, Plugins.calls, method, args, allocator);
	}

	fn callList(self: *Plugins, args: std.json.Value, allocator: Allocator) ![]u8 {
		return self.verb("list", args, allocator);
	}

	fn callReload(self: *Plugins, args: std.json.Value, allocator: Allocator) ![]u8 {
		return self.verb("reload", args, allocator);
	}

	fn callBuild(self: *Plugins, args: std.json.Value, allocator: Allocator) ![]u8 {
		return self.verb("build", args, allocator);
	}

	fn callTheme(self: *Plugins, args: std.json.Value, allocator: Allocator) ![]u8 {
		return self.verb("theme", args, allocator);
	}

	fn callLoad(self: *Plugins, args: std.json.Value, allocator: Allocator) ![]u8 {
		return self.verb("load", args, allocator);
	}

	fn callUnload(self: *Plugins, args: std.json.Value, allocator: Allocator) ![]u8 {
		return self.verb("unload", args, allocator);
	}

	fn callAdd(self: *Plugins, args: std.json.Value, allocator: Allocator) ![]u8 {
		return self.verb("add", args, allocator);
	}

	fn callUpdate(self: *Plugins, args: std.json.Value, allocator: Allocator) ![]u8 {
		return self.verb("update", args, allocator);
	}

	fn verb(self: *Plugins, method: []const u8, args: std.json.Value, allocator: Allocator) ![]u8 {
		if (std.mem.eql(u8, method, "list")) {
			self.mutex.lockUncancelable(self.io);
			defer self.mutex.unlock(self.io);

			return self.listJson(allocator);
		}

		if (std.mem.eql(u8, method, "reload")) {
			self.mutex.lockUncancelable(self.io);
			self.reloadLocked();
			self.mutex.unlock(self.io);
			self.hub.publish();
			self.reloadConfig();

			return allocator.dupe(u8, "{\"ok\":true}");
		}

		const id = json.textAt(args, "id");
		const url = json.textAt(args, "url");

		if (std.mem.eql(u8, method, "build")) {
			if (id.len == 0) return error.MissingArgs;

			self.mutex.lockUncancelable(self.io);
			self.buildOneLocked(id) catch |err| {
				self.mutex.unlock(self.io);
				return err;
			};
			self.mutex.unlock(self.io);
			self.hub.publish();
			self.reloadConfig();

			return allocator.dupe(u8, "{\"ok\":true}");
		}

		const theme = std.mem.eql(u8, method, "theme");

		if (theme or std.mem.eql(u8, method, "load") or std.mem.eql(u8, method, "unload")) {
			if (id.len == 0) return error.MissingArgs;

			self.mutex.lockUncancelable(self.io);
			(if (theme) self.setThemeLocked(id) else self.editListLocked(id, std.mem.eql(u8, method, "load"))) catch |err| {
				self.mutex.unlock(self.io);
				return err;
			};
			self.reloadLocked();
			const body = self.loadListJson(allocator) catch |err| {
				self.mutex.unlock(self.io);
				return err;
			};
			self.mutex.unlock(self.io);
			self.hub.publish();
			self.reloadConfig();

			return body;
		}

		if (std.mem.eql(u8, method, "add")) {
			if (url.len == 0) return error.MissingArgs;

			self.mutex.lockUncancelable(self.io);
			const summary = self.addLocked(url, allocator) catch |err| {
				self.mutex.unlock(self.io);
				return err;
			};
			self.reloadLocked();
			self.mutex.unlock(self.io);
			self.hub.publish();
			self.reloadConfig();

			return summary;
		}

		if (std.mem.eql(u8, method, "update")) {
			if (id.len == 0) return error.MissingArgs;

			self.mutex.lockUncancelable(self.io);
			const summary = self.updateLocked(id, allocator) catch |err| {
				self.mutex.unlock(self.io);
				return err;
			};
			self.reloadLocked();
			self.mutex.unlock(self.io);
			self.hub.publish();
			self.reloadConfig();

			return summary;
		}

		return error.UnknownMethod;
	}

	fn listJson(self: *Plugins, allocator: Allocator) ![]u8 {
		const out = Out{ .list = self.rows, .themes = self.themes, .hyprland = self.hyprland, .failure = self.error_text };

		var buffer: Writer.Allocating = .init(allocator);
		try buffer.writer.print("{f}", .{std.json.fmt(out, .{})});
		return buffer.toOwnedSlice();
	}

	fn loadListJson(self: *Plugins, allocator: Allocator) ![]u8 {
		const arena = self.scratch.allocator();
		const state = loadlist.read(self.io, self.allocator, arena, self.paths.load) catch {
			return allocator.dupe(u8, "{\"load\":[],\"failure\":\"ConfigUnreadable\"}");
		};

		var buffer: Writer.Allocating = .init(allocator);
		try buffer.writer.writeAll("{\"load\":[");
		for (state.ids, 0..) |id, index| {
			if (index > 0) try buffer.writer.writeByte(',');
			try json.encodeText(&buffer.writer, id);
		}
		try buffer.writer.writeAll("],\"failure\":");
		try json.encodeText(&buffer.writer, state.error_text);
		try buffer.writer.writeAll("}");
		return buffer.toOwnedSlice();
	}

	fn reloadLocked(self: *Plugins) void {
		self.reloadLockedMode(false);
	}

	fn reloadLockedMode(self: *Plugins, require_env: bool) void {
		_ = self.scratch.reset(.retain_capacity);

		const arena = self.scratch.allocator();
		self.error_text = &.{};
		self.rows = &.{};
		self.themes = &.{};
		self.loaded_changed = false;

		const live = self.reloadPluginsLocked(arena, require_env);

		if (reloadNeeded(self.loaded_changed, live, require_env, self.hyprRunning())) self.reloadHyprland();
	}

	/// Hyprland already loaded the list at config load; a startup that rewrote it needs one reload.
	fn hyprRunning(self: *Plugins) bool {
		if (proc.env(self.io, self.allocator, "HYPRLAND_INSTANCE_SIGNATURE") != null) return true;
		const signature = hypr.findSignature(self.io, self.allocator) catch return false;
		self.allocator.free(signature);
		return true;
	}

	fn reloadPluginsLocked(self: *Plugins, arena: Allocator, require_env: bool) usize {
		const load = loadlist.read(self.io, self.allocator, arena, self.paths.load) catch |err| {
			self.error_text = std.fmt.allocPrint(arena, "plugins.toml: {s}", .{@errorName(err)}) catch "plugins.toml is invalid";
			self.hyprland = self.hyprlandVersion(arena);
			self.writeLoadedOwned(arena, &.{});
			self.writeThemeOwned(arena, &.{});
			self.writeZshOwned(arena, &.{});
			return 0;
		};

		if (load.error_text.len > 0) {
			self.error_text = load.error_text;
			self.hyprland = self.hyprlandVersion(arena);
			self.writeLoadedOwned(arena, &.{});
			self.writeThemeOwned(arena, &.{});
			self.writeZshOwned(arena, &.{});
			if (self.notes) |notes| notes.run(notes.ctx, "yudae", "plugins.toml is invalid", self.error_text, 8000);
			return 0;
		}

		self.hyprland = self.hyprlandVersion(arena);

		var rows: std.ArrayListUnmanaged(Row) = .empty;
		var loaded: std.ArrayListUnmanaged(Loaded) = .empty;
		var themes: std.ArrayListUnmanaged(Theme) = .empty;
		var scripts: std.ArrayListUnmanaged([]const u8) = .empty;
		var seen: std.StringHashMapUnmanaged(void) = .empty;

		for (load.ids) |id| {
			const candidate = self.rowFor(arena, id, load.config, &seen) catch |err| {
				rows.append(arena, .{
					.id = id,
					.kind = "",
					.version = "",
					.source = "",
					.dir = "",
					.out = "",
					.commit = "",
					.entry = "",
					.load = true,
					.state = "failed",
					.failure = @errorName(err),
				}) catch {};
				continue;
			};

			seen.put(arena, id, {}) catch {};

			if (candidate.manifest.kind == .hypr) {
				const built = self.prepareHypr(arena, candidate) catch |err| {
					var row = candidate.row;
					row.state = "failed";
					row.failure = self.error_textOrName(arena, err);
					rows.append(arena, row) catch {};
					continue;
				};

				var row = candidate.row;
				row.state = "loaded";
				rows.append(arena, row) catch {};
				loaded.append(arena, built) catch {};
				continue;
			}

			if (candidate.manifest.kind == .theme) {
				const theme = self.prepareTheme(arena, candidate) catch |err| {
					const detail = self.error_textOrName(arena, err);
					self.note(arena, candidate.row.id, "build failed", detail);
					var row = candidate.row;
					row.state = "failed";
					row.failure = detail;
					rows.append(arena, row) catch {};
					continue;
				};

				var row = candidate.row;
				row.state = "loaded";
				rows.append(arena, row) catch {};
				themes.append(arena, theme) catch {};
				continue;
			}

			if (candidate.manifest.kind == .shell) {
				var row = candidate.row;
				row.state = "loaded";
				row.at = @tagName(candidate.manifest.at);
				row.text = candidate.manifest.text;
				rows.append(arena, row) catch {};
				continue;
			}

			if (candidate.manifest.kind == .app) {
				self.prepareRendered(arena, candidate) catch |err| {
					const detail = self.error_textOrName(arena, err);
					self.note(arena, candidate.row.id, "build failed", detail);
					var row = candidate.row;
					row.state = "failed";
					row.failure = detail;
					rows.append(arena, row) catch {};
					continue;
				};

				var row = candidate.row;
				row.state = "loaded";
				rows.append(arena, row) catch {};
				continue;
			}

			if (candidate.manifest.kind == .zsh) {
				const entry = self.prepareZsh(arena, candidate) catch |err| {
					const detail = self.error_textOrName(arena, err);
					self.note(arena, candidate.row.id, "build failed", detail);
					var row = candidate.row;
					row.state = "failed";
					row.failure = detail;
					rows.append(arena, row) catch {};
					continue;
				};

				var row = candidate.row;
				row.state = "loaded";
				row.entry = entry;
				rows.append(arena, row) catch {};
				scripts.append(arena, entry) catch {};
				continue;
			}

			rows.append(arena, candidate.row) catch {};
		}

		self.writeLoadedOwned(arena, loaded.items);
		self.writeThemeOwned(arena, themes.items);
		self.writeZshOwned(arena, scripts.items);
		self.rows = rows.items;
		self.themes = themes_mod.scan(self.io, self.allocator, arena, self.paths.repo, self.paths.data, load.ids);

		if (!self.live) return 0;
		return self.liveLoad(loaded.items, require_env);
	}

	fn kindOf(self: *Plugins, arena: Allocator, id: []const u8) ?Kind {
		const dir = registry.findDir(self.io, arena, self.paths.repo, self.paths.data, id) orelse return null;
		const path = std.fmt.allocPrint(arena, "{s}/plugin.toml", .{dir}) catch return null;
		const body = proc.readFile(self.io, self.allocator, path) catch return null;
		defer self.allocator.free(body);

		const manifest = parseManifest(arena, id, body) catch return null;
		return manifest.kind;
	}

	fn setThemeLocked(self: *Plugins, id: []const u8) !void {
		if (!validId(id)) return error.BadId;

		const arena = self.scratch.allocator();
		if (self.kindOf(arena, id) != .theme) return error.NotATheme;

		const state = loadlist.read(self.io, self.allocator, arena, self.paths.load) catch return error.BadConfig;
		if (state.error_text.len > 0) return error.BadConfig;

		var ids: std.ArrayListUnmanaged([]const u8) = .empty;
		for (state.ids) |existing| {
			if (self.kindOf(arena, existing) == .theme) continue;
			ids.append(arena, existing) catch return error.OutOfMemory;
		}
		ids.append(arena, id) catch return error.OutOfMemory;

		try loadlist.write(self.io, self.allocator, arena, self.paths.load, state.config, ids.items);
	}

	fn rowFor(self: *Plugins, arena: Allocator, id: []const u8, load_config: configmod.Config, seen: *std.StringHashMapUnmanaged(void)) !Candidate {
		if (!validId(id)) return error.BadId;
		if (seen.contains(id)) return error.DuplicateId;

		const dir = registry.findDir(self.io, arena, self.paths.repo, self.paths.data, id) orelse return error.MissingFolder;
		const body = try proc.readFile(self.io, self.allocator, try std.fmt.allocPrint(arena, "{s}/plugin.toml", .{dir}));
		defer self.allocator.free(body);

		const manifest = try parseManifest(arena, id, body);
		if (self.sourceBinary(arena, dir)) |path| {
			self.error_text = std.fmt.allocPrint(arena, "binary in plugin folder: {s}", .{path}) catch "binary in plugin folder";
			return error.BinaryInPlugin;
		}
		const out = try self.paths.build(arena, id);
		const commit = registry.readCommit(self.io, self.allocator, arena, self.paths.commit(arena, id) catch return error.BadConfig);
		var options: ?configmod.Value = null;
		if (load_config.direct(id)) |value| {
			switch (value) {
				.table => |table| options = .{ .table = table },
				else => {},
			}
		}

		return .{
			.manifest = manifest,
			.options = options,
			.row = .{
				.id = id,
				.kind = @tagName(manifest.kind),
				.engine = if (manifest.kind == .wallpaper) "terminal" else "",
				.version = manifest.version,
				.source = if (std.mem.startsWith(u8, dir, self.paths.data)) "data" else "repo",
				.dir = dir,
				.out = out,
				.commit = commit,
				.entry = "",
				.load = true,
				.state = "ready",
				.failure = "",
			},
		};
	}

	fn prepareHypr(self: *Plugins, arena: Allocator, candidate: Candidate) !Loaded {
		const manifest = candidate.manifest;

		if (self.hyprland.len == 0) {
			self.note(arena, candidate.row.id, "hyprland headers not found", "pkg-config --modversion hyprland failed");
			return error.NoHyprlandHeaders;
		}

		if (manifest.hyprland.len > 0 and !satisfies(self.hyprland, manifest.hyprland)) {
			self.note(arena, candidate.row.id, "hyprland version mismatch", manifest.hyprland);
			return error.HyprlandVersion;
		}

		const expected = try build.stamp(self.io, self.allocator, self.hyprland, arena, candidate.row.dir, candidate.row.out);
		const current = proc.readFile(self.io, self.allocator, try std.fmt.allocPrint(arena, "{s}/stamp", .{candidate.row.out})) catch "";
		defer if (current.len > 0) self.allocator.free(current);

		if (!std.mem.eql(u8, current, expected)) {
			build.runStamped(self.io, self.allocator, self.hyprland, &self.error_text, arena, manifest, candidate.row.dir, candidate.row.out) catch |err| {
				self.note(arena, candidate.row.id, "build failed", if (self.error_text.len > 0) self.error_text else @errorName(err));
				return err;
			};
		}

		return .{ .manifest = manifest, .dir = candidate.row.dir, .out = candidate.row.out, .options = candidate.options };
	}

	fn prepareTheme(self: *Plugins, arena: Allocator, candidate: Candidate) !Theme {
		try build.run(self.io, self.allocator, &self.error_text, arena, candidate.manifest, candidate.row.dir, candidate.row.out);

		const body = try proc.readFile(self.io, self.allocator, try std.fmt.allocPrint(arena, "{s}/theme.toml", .{candidate.row.out}));
		defer self.allocator.free(body);

		const cfg = configmod.Config.parse(arena, body) catch return error.BadTheme;

		var sections: std.ArrayListUnmanaged(Section) = .empty;
		for (cfg.root.entries.items) |entry| {
			const table = switch (entry.value) {
				.table => |inner| inner,
				else => continue,
			};

			var colors: std.ArrayListUnmanaged(Color) = .empty;
			for (table.entries.items) |item| {
				switch (item.value) {
					.string => |value| colors.append(arena, .{ .key = item.key, .value = value }) catch return error.BadTheme,
					.boolean => |flag| {
						colors.append(arena, .{ .key = item.key, .value = "", .flag = flag }) catch return error.BadTheme;
					},
					else => return error.BadTheme,
				}
			}

			if (colors.items.len > 0) {
				sections.append(arena, .{ .name = entry.key, .entries = colors.items }) catch return error.BadTheme;
			}
		}

		if (sections.items.len == 0) return error.BadTheme;

		return .{ .sections = sections.items };
	}

	fn sourceBinary(self: *Plugins, arena: Allocator, dir: []const u8) ?[]const u8 {
		var handle = std.Io.Dir.cwd().openDir(self.io, dir, .{ .iterate = true }) catch return null;
		defer handle.close(self.io);

		var walker = handle.walk(self.allocator) catch return null;
		defer walker.deinit();

		while (walker.next(self.io) catch null) |entry| {
			if (entry.kind != .file) continue;
			if (ignoredPath(entry.path)) continue;

			const binary_suffix = std.mem.endsWith(u8, entry.basename, ".so") or
				std.mem.endsWith(u8, entry.basename, ".bin") or
				std.mem.endsWith(u8, entry.basename, ".o") or
				std.mem.endsWith(u8, entry.basename, ".a") or
				std.mem.endsWith(u8, entry.basename, ".dylib") or
				std.mem.endsWith(u8, entry.basename, ".dll") or
				std.mem.endsWith(u8, entry.basename, ".exe");

			if (binary_suffix) return arena.dupe(u8, entry.path) catch entry.path;

			var file = entry.dir.openFile(self.io, entry.basename, .{}) catch continue;
			var buffer: [4]u8 = undefined;
			var reader = file.reader(self.io, &buffer);
			const count = reader.interface.readSliceShort(&buffer) catch 0;
			file.close(self.io);

			if (count == 4 and std.mem.eql(u8, &buffer, "\x7fELF")) return arena.dupe(u8, entry.path) catch entry.path;
		}

		return null;
	}

	fn prepareRendered(self: *Plugins, arena: Allocator, candidate: Candidate) !void {
		try build.run(self.io, self.allocator, &self.error_text, arena, candidate.manifest, candidate.row.dir, candidate.row.out);
	}

	fn prepareZsh(self: *Plugins, arena: Allocator, candidate: Candidate) ![]const u8 {
		try build.run(self.io, self.allocator, &self.error_text, arena, candidate.manifest, candidate.row.dir, candidate.row.out);

		for (candidate.manifest.provides) |item| {
			if (!std.mem.endsWith(u8, item, ".zsh")) continue;
			return std.fmt.allocPrint(arena, "{s}/{s}", .{ candidate.row.out, item });
		}

		return error.MissingEntry;
	}

	fn writeZshOwned(self: *Plugins, arena: Allocator, entries: []const []const u8) void {
		const path = self.paths.zsh(arena) catch return;
		std.Io.Dir.cwd().createDirPath(self.io, self.paths.state) catch {};

		var out: Writer.Allocating = .init(arena);
		out.writer.writeAll("# generated by yudaemond; edits are overwritten\n") catch return;

		for (entries) |entry| {
			out.writer.writeAll("source ") catch return;
			writeZshString(&out.writer, entry) catch return;
			out.writer.writeAll("\n") catch return;
		}

		proc.writeFileAtomic(self.io, self.allocator, path, out.written()) catch {};
	}

	fn writeThemeOwned(self: *Plugins, arena: Allocator, themes: []const Theme) void {
		const path = self.paths.theme(arena) catch return;
		std.Io.Dir.cwd().createDirPath(self.io, self.paths.state) catch {};

		var merged: std.ArrayListUnmanaged(MergeSection) = .empty;
		for (themes) |theme| {
			for (theme.sections) |section| {
				var target: *MergeSection = undefined;
				var found = false;
				for (merged.items) |*existing| {
					if (!std.mem.eql(u8, existing.name, section.name)) continue;
					target = existing;
					found = true;
					break;
				}

				if (!found) {
					merged.append(arena, .{ .name = section.name }) catch return;
					target = &merged.items[merged.items.len - 1];
				}

				for (section.entries) |color| {
					var replaced = false;
					for (target.entries.items) |*existing| {
						if (!std.mem.eql(u8, existing.key, color.key)) continue;
						existing.value = color.value;
						existing.flag = color.flag;
						replaced = true;
						break;
					}
					if (!replaced) target.entries.append(arena, color) catch {};
				}
			}
		}

		var out: Writer.Allocating = .init(arena);
		for (merged.items) |section| {
			out.writer.print("[{s}]\n", .{section.name}) catch return;
			for (section.entries.items) |color| {
				out.writer.print("{s} = ", .{color.key}) catch return;
				if (color.flag) |flag| {
					out.writer.writeAll(if (flag) "true" else "false") catch return;
				} else {
					writeTomlString(&out.writer, color.value) catch return;
				}
				out.writer.writeAll("\n") catch return;
			}
			out.writer.writeAll("\n") catch return;
		}

		proc.writeFileAtomic(self.io, self.allocator, path, out.written()) catch {};
	}

	fn buildOneLocked(self: *Plugins, id: []const u8) !void {
		const arena = self.scratch.allocator();
		const dir = registry.findDir(self.io, arena, self.paths.repo, self.paths.data, id) orelse return error.MissingFolder;
		const body = try proc.readFile(self.io, self.allocator, try std.fmt.allocPrint(arena, "{s}/plugin.toml", .{dir}));
		defer self.allocator.free(body);

		const manifest = try parseManifest(arena, id, body);

		self.hyprland = self.hyprlandVersion(arena);
		const out = try self.paths.build(arena, id);
		if (manifest.kind == .hypr) {
			try build.runStamped(self.io, self.allocator, self.hyprland, &self.error_text, arena, manifest, dir, out);
		} else {
			try build.run(self.io, self.allocator, &self.error_text, arena, manifest, dir, out);
		}

		_ = self.scratch.reset(.retain_capacity);
		self.reloadLocked();
	}


	fn writeLoadedOwned(self: *Plugins, arena: Allocator, loaded: []const Loaded) void {
		const path = self.paths.loaded(arena) catch return;

		var out: Writer.Allocating = .init(arena);
		out.writer.writeAll("if hl.version() ~= ") catch return;
		writeLuaString(&out.writer, self.hyprland) catch return;
		out.writer.writeAll(" then return end\n") catch return;
		out.writer.writeAll("-- generated by yudaemond; edits are overwritten\n") catch return;

		for (loaded) |entry| {
			out.writer.writeAll("do\n\tlocal YUDAE_PLUGIN = {\n\t\tid = ") catch return;
			writeLuaString(&out.writer, entry.manifest.id) catch return;
			out.writer.writeAll(",\n\t\tdir = ") catch return;
			writeLuaString(&out.writer, entry.dir) catch return;
			out.writer.writeAll(",\n\t\tout = ") catch return;
			writeLuaString(&out.writer, entry.out) catch return;
			out.writer.writeAll(",\n\t\toptions = ") catch return;
			if (entry.options) |options| {
				writeLuaValue(&out.writer, options) catch return;
			} else {
				out.writer.writeAll("{ }") catch return;
			}
			out.writer.writeAll(",\n\t}\n") catch return;

			for (entry.manifest.provides) |item| {
				if (!std.mem.endsWith(u8, item, ".so") and !std.mem.endsWith(u8, item, ".bin")) continue;

				const binary = std.fmt.allocPrint(arena, "{s}/{s}", .{ entry.out, item }) catch return;
				out.writer.writeAll("\thl.permission({ binary = ") catch return;
				writeLuaString(&out.writer, binary) catch return;
				out.writer.writeAll(", type = \"plugin\", mode = \"allow\" })\n\thl.plugin.load(") catch return;
				writeLuaString(&out.writer, binary) catch return;
				out.writer.writeAll(")\n") catch return;
			}

			const lua_path = std.fmt.allocPrint(arena, "{s}/hypr.lua", .{entry.dir}) catch return;
			const body = proc.readFile(self.io, self.allocator, lua_path) catch "";
			defer if (body.len > 0) self.allocator.free(body);
			out.writer.writeAll(body) catch return;
			if (body.len > 0 and body[body.len - 1] != '\n') out.writer.writeAll("\n") catch return;
			out.writer.writeAll("end\n") catch return;
		}

		const previous = proc.readFileOr(self.io, self.allocator, path);
		defer if (previous.len > 0) self.allocator.free(previous);

		self.loaded_changed = !std.mem.eql(u8, previous, out.written());
		proc.writeFileAtomic(self.io, self.allocator, path, out.written()) catch {
			self.loaded_changed = false;
			return;
		};
	}

	fn liveLoad(self: *Plugins, loaded: []const Loaded, require_env: bool) usize {
		const entries = self.allocator.alloc(hyprplug.Entry, loaded.len) catch return 0;
		defer self.allocator.free(entries);
		for (loaded, entries) |item, *entry| entry.* = .{ .id = item.manifest.id, .out = item.out, .provides = item.manifest.provides };
		return hyprplug.live(self.io, self.allocator, entries, self.hyprland, require_env);
	}

	fn reloadHyprland(self: *Plugins) void {
		const result = hypr.ctl(self.io, self.allocator, &.{"reload"}) catch return;
		result.deinit(self.allocator);
	}

	fn addLocked(self: *Plugins, url: []const u8, allocator: Allocator) ![]u8 {
		const arena = self.scratch.allocator();
		const cloned = try install.clone(self.io, self.allocator, arena, self.paths.data, self.paths.repo, url);
		defer self.allocator.free(cloned.body);
		errdefer std.Io.Dir.cwd().deleteTree(self.io, cloned.dest) catch {};
		const id = cloned.id;
		const dest = cloned.dest;
		const body = cloned.body;

		const manifest = try parseManifest(arena, id, body);
		const commit = registry.gitHead(self.io, self.allocator, arena, dest);

		try registry.recordCommit(self.io, self.allocator, arena, try self.paths.commit(arena, id), commit);
		try self.editListLocked(id, true);

		var out: Writer.Allocating = .init(allocator);
		try out.writer.print("{{\"id\":", .{});
		try json.encodeText(&out.writer, id);
		try out.writer.print(",\"kind\":", .{});
		try json.encodeText(&out.writer, @tagName(manifest.kind));
		try out.writer.print(",\"version\":", .{});
		try json.encodeText(&out.writer, manifest.version);
		try out.writer.print(",\"commit\":", .{});
		try json.encodeText(&out.writer, commit);
		try out.writer.print(",\"path\":", .{});
		try json.encodeText(&out.writer, dest);
		try out.writer.writeAll(",\"files\":");
		try install.writeFileList(&out.writer, self.io, self.allocator, dest);
		try out.writer.writeAll("}");

		return out.toOwnedSlice();
	}

	fn updateLocked(self: *Plugins, id: []const u8, allocator: Allocator) ![]u8 {
		if (!validId(id)) return error.BadId;

		const arena = self.scratch.allocator();
		const dir = registry.findDir(self.io, arena, self.paths.repo, self.paths.data, id) orelse return error.MissingFolder;
		if (!std.mem.startsWith(u8, dir, self.paths.data)) return error.RepositoryPlugin;

		try install.pull(self.io, self.allocator, dir);

		const commit = registry.gitHead(self.io, self.allocator, arena, dir);
		try registry.recordCommit(self.io, self.allocator, arena, try self.paths.commit(arena, id), commit);

		var out: Writer.Allocating = .init(allocator);
		try out.writer.print("{{\"id\":", .{});
		try json.encodeText(&out.writer, id);
		try out.writer.print(",\"commit\":", .{});
		try json.encodeText(&out.writer, commit);
		try out.writer.writeAll("}");

		return out.toOwnedSlice();
	}

	fn editListLocked(self: *Plugins, id: []const u8, add: bool) !void {
		const arena = self.scratch.allocator();
		const folder_ok = registry.findDir(self.io, arena, self.paths.repo, self.paths.data, id) != null;
		try loadlist.edit(self.io, self.allocator, arena, self.paths.load, id, add, folder_ok);
	}

	fn hyprlandVersion(self: *Plugins, arena: Allocator) []const u8 {
		const result = exec.run(self.io, self.allocator, &.{ "pkg-config", "--modversion", "hyprland" }) catch return "";
		defer result.deinit(self.allocator);
		if (result.code != 0) return "";

		return arena.dupe(u8, std.mem.trim(u8, result.out, " \t\r\n")) catch "";
	}

	fn error_textOrName(self: *Plugins, arena: Allocator, err: anyerror) []const u8 {
		if (self.error_text.len > 0) return self.error_text;
		return std.fmt.allocPrint(arena, "{s}", .{@errorName(err)}) catch @errorName(err);
	}

	fn note(self: *Plugins, arena: Allocator, id: []const u8, summary: []const u8, body: []const u8) void {
		const notes = self.notes orelse return;
		const title = std.fmt.allocPrint(arena, "plugin {s}: {s}", .{ id, summary }) catch return;
		notes.run(notes.ctx, "yudae", title, body, 8000);
	}

	pub fn deinit(self: *Plugins) void {
		self.scratch.deinit();
		self.allocator.destroy(self);
	}
};

/// One reload when the startup list differs from what Hyprland loaded, none when it matches.
fn reloadNeeded(changed: bool, live: usize, require_env: bool, running: bool) bool {
	return live > 0 or (require_env and changed and running);
}

fn defaultPaths(io: Io, allocator: Allocator) Paths {
	const state = std.fmt.allocPrint(allocator, "{s}/yudae", .{proc.stateHome(io, allocator)}) catch "/tmp/yudae";
	const data = std.fmt.allocPrint(allocator, "{s}/yudae/plugins", .{proc.dataHome(io, allocator)}) catch "/tmp/yudae/plugins";
	const repo = std.fmt.allocPrint(allocator, "{s}/plugins", .{proc.repo(io, allocator)}) catch "plugins";
	const load = proc.env(io, allocator, "YUDAE_PLUGINS") orelse std.fmt.allocPrint(allocator, "{s}/plugins.toml", .{state}) catch "/tmp/yudae/plugins.toml";

	return .{ .load = load, .repo = repo, .data = data, .state = state };
}





test "creating the loader makes the hypr state folder" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const loader = try testLoader(&tmp, arena.allocator());
	defer loader.deinit();

	const dir = try std.fmt.allocPrint(arena.allocator(), "{s}/hypr", .{loader.paths.state});
	try std.testing.expect(proc.exists(std.testing.io, dir));
}

test "a changed plugin list asks for a reload and a matching one does not" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();
	loader.hyprland = "1.0";

	loader.writeLoadedOwned(a, &.{});
	try std.testing.expect(loader.loaded_changed);

	loader.writeLoadedOwned(a, &.{});
	try std.testing.expect(!loader.loaded_changed);

	loader.hyprland = "1.1";
	loader.writeLoadedOwned(a, &.{});
	try std.testing.expect(loader.loaded_changed);

	try std.testing.expect(reloadNeeded(true, 0, true, true));
	try std.testing.expect(!reloadNeeded(false, 0, true, true));
	try std.testing.expect(!reloadNeeded(true, 0, true, false));
	try std.testing.expect(!reloadNeeded(true, 0, false, true));
	try std.testing.expect(reloadNeeded(false, 2, false, true));
}

test "a plugin with no build ships its provides as they are" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	const dir = try std.fmt.allocPrint(a, "{s}/prompt", .{loader.paths.repo});
	try proc.writeFile(std.testing.io, try std.fmt.allocPrint(a, "{s}/plugin.toml", .{dir}), "id = \"prompt\"\nkind = \"zsh\"\nversion = \"0.1.0\"\nprovides = [\"prompt.zsh\"]\n");
	try proc.writeFile(std.testing.io, try std.fmt.allocPrint(a, "{s}/prompt.zsh", .{dir}), "PROMPT='> '\n");
	try proc.writeFile(std.testing.io, loader.paths.load, "load = [\"prompt\"]\n");
	loader.reloadLocked();

	try std.testing.expectEqualStrings("loaded", loader.rows[0].state);
	const shipped = try proc.readFile(std.testing.io, a, try std.fmt.allocPrint(a, "{s}/prompt.zsh", .{try loader.paths.build(a, "prompt")}));
	try std.testing.expectEqualStrings("PROMPT='> '\n", shipped);
}

fn testLoader(tmp: *std.testing.TmpDir, arena: Allocator) !*Plugins {
	const cwd = try std.process.currentPathAlloc(std.testing.io, arena);
	const base = try std.fmt.allocPrint(arena, "{s}/.zig-cache/tmp/{s}", .{ cwd, tmp.sub_path });
	const paths = Paths{
		.load = try std.fmt.allocPrint(arena, "{s}/plugins.toml", .{base}),
		.repo = try std.fmt.allocPrint(arena, "{s}/plugins", .{base}),
		.data = try std.fmt.allocPrint(arena, "{s}/data", .{base}),
		.state = try std.fmt.allocPrint(arena, "{s}/state", .{base}),
	};

	const hub = try arena.create(Hub);
	hub.* = .{ .allocator = std.testing.allocator, .io = std.testing.io };

	const loader = try Plugins.createAt(std.testing.allocator, std.testing.io, hub, null, paths);
	loader.live = false;
	return loader;
}

fn testPlugin(arena: Allocator, paths: Paths, id: []const u8, kind: []const u8, extra: []const u8) !void {
	const dir = try std.fmt.allocPrint(arena, "{s}/{s}", .{ paths.repo, id });
	const body = try std.fmt.allocPrint(arena, "id = \"{s}\"\nkind = \"{s}\"\nversion = \"0.1.0\"\nbuild = \"touch $OUT/out.txt\"\nprovides = [\"out.txt\"]\n{s}", .{ id, kind, extra });
	try proc.writeFile(std.testing.io, try std.fmt.allocPrint(arena, "{s}/plugin.toml", .{dir}), body);
}

fn parseLoad(arena: Allocator, path: []const u8) !configmod.Config {
	const body = try proc.readFile(std.testing.io, std.testing.allocator, path);
	defer std.testing.allocator.free(body);
	return configmod.Config.parse(arena, body);
}

test "an absent load list means no plugins" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const loader = try testLoader(&tmp, arena.allocator());
	defer loader.deinit();

	loader.reloadLocked();

	try std.testing.expectEqual(@as(usize, 0), loader.rows.len);
	const body = try proc.readFile(std.testing.io, std.testing.allocator, try loader.paths.loaded(arena.allocator()));
	defer std.testing.allocator.free(body);
	try std.testing.expect(std.mem.indexOf(u8, body, "generated by yudaemond") != null);
}

test "a zsh plugin writes a source line for its entry" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	const dir = try std.fmt.allocPrint(a, "{s}/theme", .{loader.paths.repo});
	try proc.writeFile(std.testing.io, try std.fmt.allocPrint(a, "{s}/plugin.toml", .{dir}), "id = \"theme\"\nkind = \"zsh\"\nversion = \"0.1.0\"\nbuild = \"touch $OUT/prompt.zsh\"\nprovides = [\"prompt.zsh\"]\n");
	try proc.writeFile(std.testing.io, loader.paths.load, "load = [\"theme\"]\n");
	loader.reloadLocked();

	try std.testing.expectEqual(@as(usize, 1), loader.rows.len);
	try std.testing.expectEqualStrings("loaded", loader.rows[0].state);

	const body = try proc.readFile(std.testing.io, std.testing.allocator, try loader.paths.zsh(a));
	defer std.testing.allocator.free(body);
	try std.testing.expect(std.mem.indexOf(u8, body, "source '") != null);
	try std.testing.expect(std.mem.indexOf(u8, body, "/theme/prompt.zsh'") != null);

	try loader.editListLocked("theme", false);
	loader.reloadLocked();

	const cleared = try proc.readFile(std.testing.io, std.testing.allocator, try loader.paths.zsh(a));
	defer std.testing.allocator.free(cleared);
	try std.testing.expect(std.mem.indexOf(u8, cleared, "source '") == null);
}

test "a listed plugin with no folder fails alone" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	try proc.writeFile(std.testing.io, loader.paths.load, "load = [\"nope\"]\n");
	loader.reloadLocked();

	try std.testing.expectEqual(@as(usize, 1), loader.rows.len);
	try std.testing.expectEqualStrings("failed", loader.rows[0].state);
	try std.testing.expectEqualStrings("MissingFolder", loader.rows[0].failure);
}

test "broken plugins.toml loads nothing and reports it" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	try proc.writeFile(std.testing.io, loader.paths.load, "load = [\n");
	loader.reloadLocked();

	try std.testing.expect(loader.error_text.len > 0);
	try std.testing.expectEqual(@as(usize, 0), loader.rows.len);
}

test "an unknown kind fails without stopping the order" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	try testPlugin(a, loader.paths, "bad", "weird", "");
	try testPlugin(a, loader.paths, "good", "app", "");
	try proc.writeFile(std.testing.io, loader.paths.load, "load = [\"bad\", \"good\"]\n");
	loader.reloadLocked();

	try std.testing.expectEqual(@as(usize, 2), loader.rows.len);
	try std.testing.expectEqualStrings("UnknownKind", loader.rows[0].failure);
	try std.testing.expectEqualStrings("good", loader.rows[1].id);
	try std.testing.expectEqualStrings("loaded", loader.rows[1].state);
}

test "duplicate ids fail and keep the first row" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	try testPlugin(a, loader.paths, "one", "app", "");
	try proc.writeFile(std.testing.io, loader.paths.load, "load = [\"one\", \"one\"]\n");
	loader.reloadLocked();

	try std.testing.expectEqual(@as(usize, 2), loader.rows.len);
	try std.testing.expectEqualStrings("loaded", loader.rows[0].state);
	try std.testing.expectEqualStrings("DuplicateId", loader.rows[1].failure);
}

test "load order is the file order" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	try testPlugin(a, loader.paths, "first", "app", "");
	try testPlugin(a, loader.paths, "second", "app", "");
	try proc.writeFile(std.testing.io, loader.paths.load, "load = [\"second\", \"first\"]\n");
	loader.reloadLocked();

	try std.testing.expectEqualStrings("second", loader.rows[0].id);
	try std.testing.expectEqualStrings("first", loader.rows[1].id);
}

test "unload edits only the load list and keeps options" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	try testPlugin(a, loader.paths, "keep", "app", "");
	try testPlugin(a, loader.paths, "drop", "app", "");
	try proc.writeFile(std.testing.io, loader.paths.load, "load = [\"keep\", \"drop\"]\n\n[keep]\ntone = \"blue\"\n");

	try loader.editListLocked("drop", false);

	const cfg = try parseLoad(a, loader.paths.load);
	const ids = try cfg.strings("load", a);
	try std.testing.expectEqual(@as(usize, 1), ids.len);
	try std.testing.expectEqualStrings("keep", ids[0]);
	const options = cfg.direct("keep") orelse return error.MissingOptions;
	try std.testing.expectEqualStrings("blue", options.table.entries.items[0].value.string);
}

test "a requires mismatch skips only the hypr plugin" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	try proc.writeFile(std.testing.io, loader.paths.load, "load = [\"future\"]\n");
	try testPlugin(a, loader.paths, "future", "hypr", "\n[requires]\nhyprland = \">=999.0\"\n");
	loader.reloadLocked();

	if (loader.hyprland.len == 0) return error.SkipZigTest;

	try std.testing.expectEqual(@as(usize, 1), loader.rows.len);
	try std.testing.expectEqualStrings("failed", loader.rows[0].state);
	try std.testing.expectEqualStrings("HyprlandVersion", loader.rows[0].failure);
}

test "a binary in a plugin folder fails that plugin" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	try testPlugin(a, loader.paths, "bad", "app", "");
	try proc.writeFile(std.testing.io, try std.fmt.allocPrint(a, "{s}/bad/x.bin", .{loader.paths.repo}), "\x7fELF");
	try proc.writeFile(std.testing.io, loader.paths.load, "load = [\"bad\"]\n");
	loader.reloadLocked();

	try std.testing.expectEqual(@as(usize, 1), loader.rows.len);
	try std.testing.expectEqualStrings("BinaryInPlugin", loader.rows[0].failure);
}

test "themes layer in load order" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	try testTheme(a, loader.paths, "base", "surface", "#101010", "red", "#ff0000");
	try testTheme(a, loader.paths, "over", "surface", "#202020", "yellow", "#ffff00");
	try proc.writeFile(std.testing.io, loader.paths.load, "load = [\"base\", \"over\"]\n");
	loader.reloadLocked();

	try std.testing.expectEqual(@as(usize, 2), loader.rows.len);
	try std.testing.expectEqualStrings("loaded", loader.rows[0].state);
	try std.testing.expectEqualStrings("loaded", loader.rows[1].state);

	const body = try proc.readFile(std.testing.io, std.testing.allocator, try loader.paths.theme(a));
	defer std.testing.allocator.free(body);
	try std.testing.expect(std.mem.indexOf(u8, body, "surface = \"#202020\"") != null);
	try std.testing.expect(std.mem.indexOf(u8, body, "red = \"#ff0000\"") != null);
	try std.testing.expect(std.mem.indexOf(u8, body, "yellow = \"#ffff00\"") != null);
}

test "the theme verb swaps the loaded theme and keeps the rest" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	try testTheme(a, loader.paths, "base", "surface", "#101010", "red", "#ff0000");
	try testTheme(a, loader.paths, "over", "surface", "#202020", "yellow", "#ffff00");
	try proc.writeFile(std.testing.io, loader.paths.load, "load = [\"base\", \"missing\"]\n");

	try loader.setThemeLocked("over");
	try std.testing.expectError(error.NotATheme, loader.setThemeLocked("missing"));
	loader.reloadLocked();

	try std.testing.expectEqual(@as(usize, 2), loader.rows.len);
	try std.testing.expectEqualStrings("missing", loader.rows[0].id);
	try std.testing.expectEqualStrings("over", loader.rows[1].id);

	try std.testing.expectEqual(@as(usize, 2), loader.themes.len);
	try std.testing.expectEqualStrings("base", loader.themes[0].id);
	try std.testing.expect(!loader.themes[0].active);
	try std.testing.expect(loader.themes[1].active);
	try std.testing.expectEqualStrings("#202020", loader.themes[1].surface);
	try std.testing.expectEqualStrings("#ffff00", loader.themes[1].accents[0]);
}

fn testTheme(arena: Allocator, paths: Paths, id: []const u8, key_a: []const u8, value_a: []const u8, key_b: []const u8, value_b: []const u8) !void {
	const dir = try std.fmt.allocPrint(arena, "{s}/{s}", .{ paths.repo, id });
	const manifest = try std.fmt.allocPrint(arena, "id = \"{s}\"\nkind = \"theme\"\nversion = \"0.1.0\"\nbuild = \"cp theme.toml $OUT\"\nprovides = [\"theme.toml\"]\n", .{id});
	const theme = try std.fmt.allocPrint(arena, "[colors]\n{s} = \"{s}\"\n{s} = \"{s}\"\n", .{ key_a, value_a, key_b, value_b });
	try proc.writeFile(std.testing.io, try std.fmt.allocPrint(arena, "{s}/plugin.toml", .{dir}), manifest);
	try proc.writeFile(std.testing.io, try std.fmt.allocPrint(arena, "{s}/theme.toml", .{dir}), theme);
}

test "a real hypr template builds and writes plugins.lua" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const loader = try testLoader(&tmp, a);
	defer loader.deinit();

	const repo = proc.repo(std.testing.io, a);
	const paths = Paths{
		.load = loader.paths.load,
		.repo = try std.fmt.allocPrint(a, "{s}/templates", .{repo}),
		.data = loader.paths.data,
		.state = loader.paths.state,
	};
	loader.paths = paths;
	loader.live = false;

	try proc.writeFile(std.testing.io, paths.load, "load = [\"_template-hypr\"]\n\n[_template-hypr]\nenabled = false\n");
	loader.reloadLocked();

	if (loader.hyprland.len == 0) return error.SkipZigTest;

	try std.testing.expectEqual(@as(usize, 1), loader.rows.len);
	try std.testing.expectEqualStrings("", loader.rows[0].failure);
	try std.testing.expectEqualStrings("loaded", loader.rows[0].state);

	const body = try proc.readFile(std.testing.io, std.testing.allocator, try paths.loaded(a));
	defer std.testing.allocator.free(body);
	const gate = try std.fmt.allocPrint(a, "if hl.version() ~= \"{s}\" then return end\n", .{loader.hyprland});
	try std.testing.expect(std.mem.startsWith(u8, body, gate));
	try std.testing.expect(std.mem.indexOf(u8, body, "template-hypr.so") != null);
	try std.testing.expect(std.mem.indexOf(u8, body, "options = { [\"enabled\"] = false }") != null);
}


pub const Transition = struct {
	shader: [:0]const u8,
	duration_ms: i64,
	easing: [4]f32,
	ink_at: f32,
	names: []const [:0]const u8,
	values: []const f32,
};

/// The shader and timing of a `transition` plugin, plus its numeric `[id]` options from the load list.
pub fn transition(io: Io, arena: Allocator, id: []const u8) ?Transition {
	if (!validId(id)) return null;

	const paths = defaultPaths(io, arena);
	const dir = registry.findDir(io, arena, paths.repo, paths.data, id) orelse return null;

	const body = proc.readFile(io, arena, std.fmt.allocPrint(arena, "{s}/plugin.toml", .{dir}) catch return null) catch return null;
	const manifest = parseManifest(arena, id, body) catch return null;
	if (manifest.kind != .transition) return null;

	const source = proc.readFileLimit(io, arena, std.fmt.allocPrint(arena, "{s}/transition.frag", .{dir}) catch return null, 256 * 1024) catch return null;
	const shader = arena.dupeSentinel(u8, source, 0) catch return null;

	var names: std.ArrayListUnmanaged([:0]const u8) = .empty;
	var values: std.ArrayListUnmanaged(f32) = .empty;

	if (proc.readFile(io, arena, paths.load)) |load_body| {
		if (configmod.Config.parse(arena, load_body)) |load| {
			if (load.direct(id)) |value| switch (value) {
				.table => |table| for (table.entries.items) |entry| {
					const number: f64 = switch (entry.value) {
						.integer => |n| @floatFromInt(n),
						.float => |n| n,
						.boolean => |b| if (b) 1 else 0,
						else => continue,
					};
					if (names.items.len >= 16) break;
					const name = arena.dupeSentinel(u8, entry.key, 0) catch continue;
					names.append(arena, name) catch continue;
					values.append(arena, @floatCast(number)) catch continue;
				},
				else => {},
			};
		} else |_| {}
	} else |_| {}

	return .{
		.shader = shader,
		.duration_ms = manifest.duration_ms,
		.easing = manifest.easing,
		.ink_at = manifest.ink_at,
		.names = names.items,
		.values = values.items,
	};
}

pub const Wallpaper = manifest_mod.Wallpaper;

/// A `wallpaper` plugin by id, whether or not the load list enables it.
pub fn wallpaper(io: Io, arena: Allocator, id: []const u8) ?Wallpaper {
	return wallpaperIn(io, arena, defaultPaths(io, arena), id);
}

/// The wallpaper plugins the load list enables, in load order.
pub fn wallpapers(io: Io, arena: Allocator) []const Wallpaper {
	const paths = defaultPaths(io, arena);
	const body = proc.readFile(io, arena, paths.load) catch return &.{};
	const cfg = configmod.Config.parse(arena, body) catch return &.{};
	const ids = cfg.strings("load", arena) catch return &.{};

	var out: std.ArrayListUnmanaged(Wallpaper) = .empty;
	for (ids) |id| {
		const found = wallpaperIn(io, arena, paths, id) orelse continue;
		out.append(arena, found) catch break;
	}
	return out.items;
}

/// A wallpaper plugin only when the load list enables it.
pub fn enabledWallpaper(io: Io, arena: Allocator, id: []const u8) ?Wallpaper {
	for (wallpapers(io, arena)) |found| {
		if (std.mem.eql(u8, found.id, id)) return found;
	}
	return null;
}

fn wallpaperIn(io: Io, arena: Allocator, paths: Paths, id: []const u8) ?Wallpaper {
	if (!validId(id)) return null;

	const dir = registry.findDir(io, arena, paths.repo, paths.data, id) orelse return null;

	const body = proc.readFile(io, arena, std.fmt.allocPrint(arena, "{s}/plugin.toml", .{dir}) catch return null) catch return null;
	const manifest = parseManifest(arena, id, body) catch return null;
	if (manifest.kind != .wallpaper) return null;

	const preview = std.fmt.allocPrint(arena, "{s}/preview.png", .{dir}) catch return null;
	return .{
		.id = manifest.id,
		.dir = dir,
		.command = manifest.command,
		.atlas = manifest.atlas,
		.title = manifest.title,
		.ink = manifest.ink,
		.preview = if (proc.exists(io, preview)) preview else "",
		.settle_ms = manifest.settle_ms,
		.ease_ms = manifest.ease_ms,
		.curve = manifest.curve,
	};
}

test "a wallpaper plugin lookup finds its folder and optional preview" {
	const io = std.testing.io;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	try tmp.dir.createDirPath(io, "repo/scene");
	try tmp.dir.writeFile(io, .{ .sub_path = "repo/scene/plugin.toml", .data = "id = \"scene\"\nkind = \"wallpaper\"\nversion = \"1\"\nengine = \"terminal\"\ncommand = [\"./run\"]\n" });

	var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	const root = buffer[0..try tmp.dir.realPath(io, &buffer)];
	const paths: Paths = .{ .load = "", .repo = try std.fmt.allocPrint(a, "{s}/repo", .{root}), .data = "/nonexistent", .state = "" };

	const bare = wallpaperIn(io, a, paths, "scene").?;
	try std.testing.expectEqualStrings("", bare.preview);
	try std.testing.expect(std.mem.endsWith(u8, bare.dir, "/repo/scene"));

	try tmp.dir.writeFile(io, .{ .sub_path = "repo/scene/preview.png", .data = "x" });
	try std.testing.expect(std.mem.endsWith(u8, wallpaperIn(io, a, paths, "scene").?.preview, "/repo/scene/preview.png"));
	try std.testing.expect(wallpaperIn(io, a, paths, "missing") == null);
}

test "a wallpaper manifest runs an argv program with a known atlas" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const head = "id = \"torus\"\nkind = \"wallpaper\"\nversion = \"1\"\nengine = \"terminal\"\n";
	const manifest = try parseManifest(a, "torus", head ++ "command = [\"python3\", \"scene.py\"]\natlas = \"mono\"\ntitle = \"Torus\"\nink = \"#ffffff\"\n");
	try std.testing.expectEqual(Kind.wallpaper, manifest.kind);
	try std.testing.expectEqual(@as(usize, 2), manifest.command.len);
	try std.testing.expectEqualStrings("scene.py", manifest.command[1]);
	try std.testing.expectEqualStrings("mono", manifest.atlas);
	try std.testing.expectEqualStrings("Torus", manifest.title);

	const plain = try parseManifest(a, "torus", head ++ "command = [\"./run\"]\n");
	try std.testing.expectEqualStrings("ascii8", plain.atlas);
	try std.testing.expectEqualStrings("torus", plain.title);
	try std.testing.expect(plain.ease_ms == null and plain.settle_ms == null and plain.curve == null);

	const timed = try parseManifest(a, "torus", head ++ "command = [\"./run\"]\nsettle = 4000\nease = 3000\ncurve = 2.5\n");
	try std.testing.expectEqual(@as(?i64, 4000), timed.settle_ms);
	try std.testing.expectEqual(@as(?i64, 3000), timed.ease_ms);
	try std.testing.expectEqual(@as(?f64, 2.5), timed.curve);

	for ([_][]const u8{
		"command = []\n",
		"command = \"python3 scene.py\"\n",
		"command = [\"python3\", 1]\n",
		"command = [\"./run\"]\natlas = \"emoji\"\n",
		"command = [\"./run\"]\nink = \"white\"\n",
		"command = [\"./run\"]\nbuild = \"make\"\n",
		"command = [\"./run\"]\nfps = 30\n",
		"command = [\"./run\"]\nease = 20000\n",
		"command = [\"./run\"]\ncurve = 0.5\n",
		"command = [\"./run\"]\nsettle = \"soon\"\n",
	}) |tail_text| {
		const text = try std.mem.concat(a, u8, &.{ head, tail_text });
		try std.testing.expectError(error.BadManifest, parseManifest(a, "torus", text));
	}
	try std.testing.expectError(error.BadManifest, parseManifest(a, "torus", "id = \"torus\"\nkind = \"wallpaper\"\nversion = \"1\"\nengine = \"glsl\"\ncommand = [\"./run\"]\n"));
}

test "a shell manifest is one line of text in a corner" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const manifest = try parseManifest(a, "badge", "id = \"badge\"\nkind = \"shell\"\nversion = \"1\"\nat = \"top-right\"\ntext = \"{agent}\"\n");
	try std.testing.expectEqualStrings("top-right", @tagName(manifest.at));
	try std.testing.expectEqualStrings("{agent}", manifest.text);

	try std.testing.expectError(error.BadManifest, parseManifest(a, "badge", "id = \"badge\"\nkind = \"shell\"\nversion = \"1\"\n"));
	try std.testing.expectError(error.BadManifest, parseManifest(a, "badge", "id = \"badge\"\nkind = \"shell\"\nversion = \"1\"\ntext = \"x\"\nat = \"middle\"\n"));
	try std.testing.expectError(error.BadManifest, parseManifest(a, "badge", "id = \"badge\"\nkind = \"shell\"\nversion = \"1\"\ntext = \"x\"\nprovides = [\"Entry.qml\"]\n"));

	const row = Row{ .id = "badge", .kind = "shell", .version = "1", .source = "", .dir = "", .out = "", .commit = "", .entry = "", .load = true, .state = "loaded", .failure = "", .at = "top-right", .text = "{agent}" };
	var failed = row;
	failed.state = "failed";
	const corners = try shellCorners(a, &.{ row, failed });
	try std.testing.expectEqual(@as(usize, 1), corners.len);
	try std.testing.expectEqualStrings("top-right", corners[0].at);
}

test "a transition manifest needs a duration and keeps its easing and ink moment" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const manifest = try parseManifest(a, "wipe", "id = \"wipe\"\nkind = \"transition\"\nversion = \"1\"\nduration = 600\neasing = [0.4, 0, 0.2, 1]\nink_at = 0.3\n");
	try std.testing.expectEqual(Kind.transition, manifest.kind);
	try std.testing.expectEqual(@as(i64, 600), manifest.duration_ms);
	try std.testing.expectEqual(@as(f32, 0.4), manifest.easing[0]);
	try std.testing.expectEqual(@as(f32, 0.3), manifest.ink_at);

	try std.testing.expectError(error.BadManifest, parseManifest(a, "wipe", "id = \"wipe\"\nkind = \"transition\"\nversion = \"1\"\n"));
	try std.testing.expectError(error.BadManifest, parseManifest(a, "wipe", "id = \"wipe\"\nkind = \"transition\"\nversion = \"1\"\nduration = 600\nbuild = \"make\"\n"));
	try std.testing.expectError(error.BadManifest, parseManifest(a, "wipe", "id = \"wipe\"\nkind = \"theme\"\nversion = \"1\"\nduration = 600\nbuild = \"make\"\nprovides = [\"a\"]\n"));
	try std.testing.expectEqualStrings("unknown manifest key", manifest_mod.manifest_reason);
}
