const std = @import("std");
const proc = @import("../sys/proc.zig");
const paths = @import("../sys/paths.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const extensions = [_][]const u8{ ".png", ".svg", ".xpm" };
const prism_extensions = [_][]const u8{ ".png", ".svg", ".jpg", ".jpeg", ".ico", ".gif", ".webp" };
const max_rank: u32 = 4096;
const max_proc_file = 64 * 1024;

pub const Icons = struct {
	allocator: Allocator,
	io: Io,
	mutex: std.Io.Mutex = .init,
	files: std.StringHashMapUnmanaged([]u8) = .empty,
	ranks: std.StringHashMapUnmanaged(u32) = .empty,
	desktop: std.StringHashMapUnmanaged([]u8) = .empty,
	scanned_at: i64 = 0,

	pub fn create(allocator: Allocator, io: Io) !*Icons {
		const self = try allocator.create(Icons);
		self.* = .{ .allocator = allocator, .io = io };

		return self;
	}

	pub fn ensure(self: *Icons) void {
		self.mutex.lockUncancelable(self.io);
		const empty = self.scanned_at == 0;
		self.mutex.unlock(self.io);

		if (empty) self.scan();
	}

	pub fn scan(self: *Icons) void {
		var files: std.StringHashMapUnmanaged([]u8) = .empty;
		var ranks: std.StringHashMapUnmanaged(u32) = .empty;
		var desktop: std.StringHashMapUnmanaged([]u8) = .empty;

		const home = proc.env(self.io, self.allocator, "HOME") orelse "/";

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const roots = dataRoots(arena.allocator(), paths.dataDirs(self.io, arena.allocator()), home) catch return;

		for (roots) |root| for ([_][]const u8{ "icons", "pixmaps" }) |kind| {
			self.walkIcons(&files, &ranks, std.fs.path.join(arena.allocator(), &.{ root, kind }) catch continue, 0);
		};
		for (roots) |root| self.walkDesktop(&desktop, &files, std.fs.path.join(arena.allocator(), &.{ root, "applications" }) catch continue, 0);

		self.mutex.lockUncancelable(self.io);

		self.clearMap(&self.files);
		self.files = files;

		var rank_it = self.ranks.iterator();
		while (rank_it.next()) |entry| self.allocator.free(entry.key_ptr.*);
		self.ranks.deinit(self.allocator);
		self.ranks = ranks;

		self.clearMap(&self.desktop);
		self.desktop = desktop;

		self.scanned_at = std.Io.Clock.real.now(self.io).toMilliseconds();
		self.mutex.unlock(self.io);
	}

	fn isFolder(self: *Icons, item: std.Io.Dir.Entry, path: []const u8) bool {
		if (item.kind != .sym_link) return item.kind == .directory;
		var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
		const len = std.Io.Dir.readLinkAbsolute(self.io, path, &buffer) catch return false;
		if (!std.mem.startsWith(u8, buffer[0..len], "/nix/store/")) return false;
		return (std.Io.Dir.cwd().statFile(self.io, path, .{}) catch return false).kind == .directory;
	}

	fn clearMap(self: *Icons, map: *std.StringHashMapUnmanaged([]u8)) void {
		var it = map.iterator();

		while (it.next()) |entry| {
			self.allocator.free(entry.key_ptr.*);
			self.allocator.free(entry.value_ptr.*);
		}

		map.deinit(self.allocator);
	}

	fn walkIcons(self: *Icons, files: *std.StringHashMapUnmanaged([]u8), ranks: *std.StringHashMapUnmanaged(u32), path: []const u8, depth: usize) void {
		var dir = std.Io.Dir.cwd().openDir(self.io, path, .{ .iterate = true }) catch return;
		defer dir.close(self.io);

		var it = dir.iterate();

		while (it.next(self.io) catch null) |item| {
			const child = std.fmt.allocPrint(self.allocator, "{s}/{s}", .{ path, item.name }) catch continue;
			defer self.allocator.free(child);

			if (self.isFolder(item, child)) {
				if (depth < 3) self.walkIcons(files, ranks, child, depth + 1);
				continue;
			}

			if (item.kind != .file and item.kind != .sym_link) continue;
			if (extensionOf(item.name) == null) continue;

			const name = stemOf(item.name);
			if (name.len == 0) continue;

			const rank = rankOf(path) + if (std.mem.endsWith(u8, item.name, ".svg")) max_rank else 0;

			if (ranks.get(name)) |known| {
				if (rank <= known) continue;
			}

			const key = self.allocator.dupe(u8, name) catch continue;
			const value = self.allocator.dupe(u8, child) catch {
				self.allocator.free(key);
				continue;
			};

			if (files.getEntry(key)) |entry| {
				self.allocator.free(entry.value_ptr.*);
				entry.value_ptr.* = value;
				self.allocator.free(key);
			} else {
				files.put(self.allocator, key, value) catch {
					self.allocator.free(key);
					self.allocator.free(value);
					continue;
				};
			}

			const rank_key = self.allocator.dupe(u8, name) catch continue;

			if (ranks.getEntry(rank_key)) |entry| {
				entry.value_ptr.* = rank;
				self.allocator.free(rank_key);
			} else {
				ranks.put(self.allocator, rank_key, rank) catch {
					self.allocator.free(rank_key);
					continue;
				};
			}
		}
	}

	fn walkDesktop(self: *Icons, desktop: *std.StringHashMapUnmanaged([]u8), files: *std.StringHashMapUnmanaged([]u8), path: []const u8, depth: usize) void {
		var dir = std.Io.Dir.cwd().openDir(self.io, path, .{ .iterate = true }) catch return;
		defer dir.close(self.io);

		var it = dir.iterate();

		while (it.next(self.io) catch null) |item| {
			const child = std.fmt.allocPrint(self.allocator, "{s}/{s}", .{ path, item.name }) catch continue;
			defer self.allocator.free(child);

			if (self.isFolder(item, child)) {
				if (depth < 4) self.walkDesktop(desktop, files, child, depth + 1);
				continue;
			}

			if (!std.mem.endsWith(u8, item.name, ".desktop")) continue;

			const body = proc.readFile(self.io, self.allocator, child) catch continue;
			defer self.allocator.free(body);

			const icon = entryIcon(body) orelse continue;
			const stem = item.name[0 .. item.name.len - ".desktop".len];

			var lower_buf: [160]u8 = undefined;
			const id = lowercase(stem, &lower_buf);

			if (desktop.contains(id)) continue;

			var resolved = icon;

			if (files.get(resolved) == null) {
				if (categoryIcon(files, body)) |generic| resolved = generic;
			}

			if (!self.putMap(desktop, id, resolved)) continue;

			if (std.mem.lastIndexOfScalar(u8, id, '.')) |dot| {
				const tail = id[dot + 1 ..];

				if (tail.len > 0 and !desktop.contains(tail)) _ = self.putMap(desktop, tail, resolved);
			}

			if (entryValue(body, "Name")) |label| {
				var name_buf: [160]u8 = undefined;
				const lower_name = lowercase(label, &name_buf);

				if (lower_name.len > 0 and !std.mem.eql(u8, lower_name, id) and !desktop.contains(lower_name))
					_ = self.putMap(desktop, lower_name, resolved);
			}
		}
	}

	fn putMap(self: *Icons, map: *std.StringHashMapUnmanaged([]u8), key: []const u8, value: []const u8) bool {
		const k = self.allocator.dupe(u8, key) catch return false;
		const v = self.allocator.dupe(u8, value) catch {
			self.allocator.free(k);
			return false;
		};

		map.put(self.allocator, k, v) catch {
			self.allocator.free(k);
			self.allocator.free(v);
			return false;
		};

		return true;
	}

	pub const Found = struct {
		name: []const u8 = "",
		path: []const u8 = "",
	};

	pub fn resolve(self: *Icons, name: []const u8) []const u8 {
		return self.lookup(name).path;
	}

	pub fn lookup(self: *Icons, name: []const u8) Found {
		if (name.len == 0) return .{};

		self.ensure();

		if (std.mem.indexOfScalar(u8, name, '/') != null) {
			return if (proc.exists(self.io, name)) .{ .path = name } else .{};
		}

		var lower_buf: [160]u8 = undefined;
		const trimmed = if (std.mem.endsWith(u8, name, ".desktop")) name[0 .. name.len - ".desktop".len] else name;
		const lower = lowercase(trimmed, &lower_buf);

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		if (self.found(name)) |hit| return hit;

		if (self.desktop.get(name)) |icon| {
			if (self.found(icon)) |hit| return hit;
			if (self.fallback(icon)) |hit| return hit;
		}

		if (self.fallback(name)) |hit| return hit;

		if (!std.mem.eql(u8, lower, name)) {
			if (self.found(lower)) |hit| return hit;

			if (self.desktop.get(lower)) |icon| {
				if (self.found(icon)) |hit| return hit;
				if (self.fallback(icon)) |hit| return hit;
			}

			if (self.fallback(lower)) |hit| return hit;
		}

		return .{};
	}

	fn found(self: *Icons, name: []const u8) ?Found {
		const entry = self.files.getEntry(name) orelse return null;
		return .{ .name = entry.key_ptr.*, .path = entry.value_ptr.* };
	}

	fn fallback(self: *Icons, name: []const u8) ?Found {
		var current = name;
		var trimmed: [128]u8 = undefined;

		if (std.mem.endsWith(u8, current, "-symbolic") and current.len - "-symbolic".len < trimmed.len) {
			@memcpy(trimmed[0 .. current.len - "-symbolic".len], current[0 .. current.len - "-symbolic".len]);
			current = trimmed[0 .. current.len - "-symbolic".len];
			if (self.found(current)) |hit| return hit;
		}

		var attempts: usize = 0;

		while (attempts < 4) : (attempts += 1) {
			const dash = std.mem.lastIndexOfScalar(u8, current, '-') orelse return null;
			current = current[0..dash];

			if (self.found(current)) |hit| return hit;
		}

		return null;
	}

	pub fn lookupPid(self: *Icons, pid: i64) Found {
		if (pid <= 0) return .{};

		var current = pid;
		var hops: usize = 0;

		while (current > 1 and hops < 8) : (hops += 1) {
			if (self.prismIcon(current)) |hit| return hit;

			const comm_path = std.fmt.allocPrint(self.allocator, "/proc/{d}/comm", .{current}) catch return .{};
			defer self.allocator.free(comm_path);

			const comm = proc.readFile(self.io, self.allocator, comm_path) catch "";
			defer if (comm.len > 0) self.allocator.free(comm);

			const name = std.mem.trim(u8, comm, " \n\r");

			if (name.len > 0) {
				const hit = self.lookup(name);
				if (hit.path.len > 0) return hit;
			}

			const stat_path = std.fmt.allocPrint(self.allocator, "/proc/{d}/stat", .{current}) catch return .{};
			defer self.allocator.free(stat_path);

			const stat = proc.readFile(self.io, self.allocator, stat_path) catch return .{};
			defer self.allocator.free(stat);

			current = parentOf(stat) orelse return .{};
		}

		return .{};
	}

	fn prismIcon(self: *Icons, pid: i64) ?Found {
		const environ_path = std.fmt.allocPrint(self.allocator, "/proc/{d}/environ", .{pid}) catch return null;
		defer self.allocator.free(environ_path);

		const environ = proc.readFileLimit(self.io, self.allocator, environ_path, max_proc_file) catch return null;
		defer self.allocator.free(environ);

		const dir = proc.envFrom(environ, "INST_DIR") orelse return null;
		if (dir.len == 0) return null;

		const cfg_path = std.fmt.allocPrint(self.allocator, "{s}/instance.cfg", .{dir}) catch return null;
		defer self.allocator.free(cfg_path);

		const cfg = proc.readFileLimit(self.io, self.allocator, cfg_path, max_proc_file) catch return null;
		defer self.allocator.free(cfg);

		const key = prismIconKey(cfg) orelse return null;

		const prism_data = if (std.fs.path.dirname(dir)) |instances_dir| std.fs.path.dirname(instances_dir) orelse "" else "";
		var icons_buf: [std.Io.Dir.max_path_bytes]u8 = undefined;
		const icons_dir = if (prism_data.len > 0) std.fmt.bufPrint(&icons_buf, "{s}/icons", .{prism_data}) catch "" else "";
		const bases = [_][]const u8{ dir, icons_dir };
		var path_buf: [std.Io.Dir.max_path_bytes]u8 = undefined;

		for (bases) |base| {
			if (base.len == 0) continue;

			if (std.mem.indexOfScalar(u8, key, '.') != null) {
				const path = std.fmt.bufPrint(&path_buf, "{s}/{s}", .{ base, key }) catch continue;
				if (proc.exists(self.io, path)) return .{ .path = self.intern(path) orelse return null };
			}

			for (prism_extensions) |ext| {
				const path = std.fmt.bufPrint(&path_buf, "{s}/{s}{s}", .{ base, key, ext }) catch continue;
				if (proc.exists(self.io, path)) return .{ .path = self.intern(path) orelse return null };
			}
		}

		return null;
	}

	fn intern(self: *Icons, path: []const u8) ?[]const u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		if (self.files.get(path)) |stored| return stored;
		if (!self.putMap(&self.files, path, path)) return null;

		return self.files.get(path) orelse null;
	}
};

fn lowercase(name: []const u8, buffer: []u8) []const u8 {
	const len = @min(name.len, buffer.len);

	for (name[0..len], 0..) |byte, index| buffer[index] = std.ascii.toLower(byte);

	return buffer[0..len];
}

fn extensionOf(name: []const u8) ?[]const u8 {
	for (extensions) |extension| {
		if (std.mem.endsWith(u8, name, extension)) return extension;
	}

	return null;
}

fn stemOf(name: []const u8) []const u8 {
	const dot = std.mem.lastIndexOfScalar(u8, name, '.') orelse return name;
	return name[0..dot];
}

fn rankOf(path: []const u8) u32 {
	var rank: u32 = 1;
	var it = std.mem.splitScalar(u8, path, '/');

	while (it.next()) |part| {
		const x = std.mem.indexOfScalar(u8, part, 'x') orelse continue;

		const left = std.fmt.parseInt(u32, part[0..x], 10) catch continue;
		if (left > rank) rank = left;
	}

	return rank;
}

fn categoryIcon(files: *std.StringHashMapUnmanaged([]u8), body: []const u8) ?[]const u8 {
	const categories = entryValue(body, "Categories") orelse return null;
	const names = [_]struct { match: []const u8, icon: []const u8 }{
		.{ .match = "Terminal", .icon = "utilities-terminal" },
		.{ .match = "WebBrowser", .icon = "web-browser" },
		.{ .match = "AudioVideo", .icon = "multimedia-player" },
		.{ .match = "Audio", .icon = "multimedia-player" },
		.{ .match = "Video", .icon = "multimedia-player" },
		.{ .match = "Development", .icon = "applications-development" },
		.{ .match = "Graphics", .icon = "applications-graphics" },
		.{ .match = "Game", .icon = "applications-games" },
		.{ .match = "Office", .icon = "x-office-document" },
		.{ .match = "Network", .icon = "applications-internet" },
		.{ .match = "Utility", .icon = "applications-utilities" },
		.{ .match = "System", .icon = "applications-system" },
	};

	for (names) |entry| {
		if (std.mem.indexOf(u8, categories, entry.match) == null) continue;
		if (files.get(entry.icon)) |_| return entry.icon;
	}

	return null;
}

fn entryValue(body: []const u8, wanted: []const u8) ?[]const u8 {
	return sectionValue(body, "[Desktop Entry]", wanted);
}

fn prismIconKey(cfg: []const u8) ?[]const u8 {
	const key = sectionValue(cfg, "[General]", "iconKey") orelse return null;
	return if (key.len > 0) key else null;
}

fn sectionValue(body: []const u8, section: []const u8, wanted: []const u8) ?[]const u8 {
	var in_entry = false;

	var lines = std.mem.splitScalar(u8, body, '\n');

	while (lines.next()) |raw| {
		const line = std.mem.trim(u8, raw, " \t\r");

		if (line.len == 0 or line[0] == '#' or line[0] == ';') continue;

		if (line[0] == '[') {
			in_entry = std.mem.eql(u8, line, section);
			continue;
		}

		if (!in_entry) continue;

		const split = std.mem.indexOfScalar(u8, line, '=') orelse continue;
		const key = std.mem.trim(u8, line[0..split], " \t");

		if (std.mem.eql(u8, key, wanted)) return std.mem.trim(u8, line[split + 1 ..], " \t");
	}

	return null;
}

fn entryIcon(body: []const u8) ?[]const u8 {
	var in_entry = false;
	var hidden = false;
	var icon: []const u8 = "";

	var lines = std.mem.splitScalar(u8, body, '\n');

	while (lines.next()) |raw| {
		const line = std.mem.trim(u8, raw, " \t\r");

		if (line.len == 0 or line[0] == '#' or line[0] == ';') continue;

		if (line[0] == '[') {
			in_entry = std.mem.eql(u8, line, "[Desktop Entry]");
			continue;
		}

		if (!in_entry) continue;

		const split = std.mem.indexOfScalar(u8, line, '=') orelse continue;
		const key = std.mem.trim(u8, line[0..split], " \t");
		const value = std.mem.trim(u8, line[split + 1 ..], " \t");

		if (std.mem.eql(u8, key, "Icon")) icon = value;
		if (std.mem.eql(u8, key, "Hidden") and std.mem.eql(u8, value, "true")) hidden = true;
	}

	if (hidden or icon.len == 0) return null;

	return icon;
}

fn parentOf(stat: []const u8) ?i64 {
	const close = std.mem.lastIndexOfScalar(u8, stat, ')') orelse return null;
	const rest = std.mem.trim(u8, stat[close + 1 ..], " ");
	var fields = std.mem.tokenizeScalar(u8, rest, ' ');

	_ = fields.next() orelse return null;
	const ppid = fields.next() orelse return null;

	return std.fmt.parseInt(i64, ppid, 10) catch null;
}

fn dataRoots(arena: Allocator, dirs: []const u8, home: []const u8) ![]const []const u8 {
	var out: std.ArrayList([]const u8) = .empty;
	var parts = std.mem.tokenizeScalar(u8, dirs, ':');
	while (parts.next()) |dir| try addRoot(arena, &out, dir);
	try addRoot(arena, &out, "/var/lib/flatpak/exports/share");
	for ([_][]const u8{ ".local/share/flatpak/exports/share", ".local/share" }) |dir| try addRoot(arena, &out, try std.fs.path.join(arena, &.{ home, dir }));
	return out.items;
}

fn addRoot(arena: Allocator, out: *std.ArrayList([]const u8), dir: []const u8) !void {
	for (out.items) |known| if (std.mem.eql(u8, known, dir)) return;
	try out.append(arena, dir);
}

test "each data folder is read once" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const roots = try dataRoots(arena.allocator(), "/usr/share:/var/lib/flatpak/exports/share:/usr/share", "/home/user");
	try std.testing.expectEqual(@as(usize, 4), roots.len);
	try std.testing.expectEqualStrings("/usr/share", roots[0]);
	try std.testing.expectEqualStrings("/home/user/.local/share", roots[3]);
}

test "an icon name finds the file under a theme dir" {
	try std.testing.expectEqualStrings("audio-card", stemOf("audio-card.svg"));
	try std.testing.expectEqualStrings("audio-card", stemOf("audio-card"));
	try std.testing.expect(extensionOf("x.png") != null);
	try std.testing.expect(extensionOf("x.txt") == null);
}

test "the biggest theme dir wins" {
	try std.testing.expectEqual(@as(u32, 256), rankOf("/usr/share/icons/hicolor/256x256/apps/x.png"));
	try std.testing.expectEqual(@as(u32, 1), rankOf("/usr/share/icons/hicolor/x.png"));
}

test "a desktop entry gives up its icon" {
	const body =
		\\[Desktop Entry]
		\\Name=Helium
		\\Icon=helium-browser
		\\Hidden=false
	;

	try std.testing.expectEqualStrings("helium-browser", entryIcon(body).?);
	try std.testing.expect(entryIcon("[Desktop Entry]\nName=x\nHidden=true\nIcon=y\n") == null);
	try std.testing.expect(entryIcon("[Desktop Entry]\nName=x\n") == null);
	try std.testing.expectEqualStrings("y", entryIcon("[Desktop Entry]\nName=x\nNoDisplay=true\nIcon=y\n").?);
}

test "a lookup reports the theme name it matched on" {
	const io = std.Io.Threaded.global_single_threaded.io();
	const allocator = std.testing.allocator;
	const self = try Icons.create(allocator, io);
	defer {
		self.clearMap(&self.files);
		self.clearMap(&self.desktop);
		allocator.destroy(self);
	}
	self.scanned_at = 1;
	try self.files.put(allocator, try allocator.dupe(u8, "org.kde.dolphin"), try allocator.dupe(u8, "/icons/dolphin.svg"));
	try self.files.put(allocator, try allocator.dupe(u8, "steam"), try allocator.dupe(u8, "/icons/steam.png"));
	try self.desktop.put(allocator, try allocator.dupe(u8, "dolphin"), try allocator.dupe(u8, "org.kde.dolphin"));

	const desk = self.lookup("dolphin");
	try std.testing.expectEqualStrings("org.kde.dolphin", desk.name);
	try std.testing.expectEqualStrings("/icons/dolphin.svg", desk.path);
	try std.testing.expectEqualStrings("steam", self.lookup("steam-runtime").name);
	try std.testing.expectEqualStrings("steam", self.lookup("Steam").name);
	try std.testing.expectEqualStrings("", self.lookup("nothing").path);
}

test "a desktop id answers to its tail and name" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;
	const self = try Icons.create(allocator, io);
	defer {
		self.clearMap(&self.files);
		self.clearMap(&self.desktop);
		allocator.destroy(self);
	}

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const dir = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}", .{tmp.sub_path});
	defer allocator.free(dir);

	const path = try std.fmt.allocPrint(allocator, "{s}/org.example.desktop", .{dir});
	defer allocator.free(path);

	const alias_path = try std.fmt.allocPrint(allocator, "{s}/com.spotify.Client.desktop", .{dir});
	defer allocator.free(alias_path);

	try proc.writeFile(io, path, "[Desktop Entry]\nName=Example\nNoDisplay=true\nIcon=org.example\n");
	try proc.writeFile(io, alias_path, "[Desktop Entry]\nName=Spotify\nIcon=com.spotify.Client\n");
	self.walkDesktop(&self.desktop, &self.files, dir, 0);

	try std.testing.expectEqualStrings("org.example", self.desktop.get("example") orelse "");
	try std.testing.expectEqualStrings("com.spotify.Client", self.desktop.get("spotify") orelse "");
}

test "the parent pid is read out of stat" {
	try std.testing.expectEqual(@as(?i64, 12), parentOf("123 (name with space) S 12 123 123 0 -1"));
	try std.testing.expect(parentOf("garbage") == null);
}

test "a prism instance names its icon from env and config" {
	const environ = "HOME=/tmp\x00INST_DIR=/tmp/launcher/instances/pack\x00";
	const cfg = "[General]\nname=Pack\niconKey=pack_icon\n[UI]\niconKey=other\n";

	try std.testing.expectEqualStrings("/tmp/launcher/instances/pack", proc.envFrom(environ, "INST_DIR").?);
	try std.testing.expectEqualStrings("pack_icon", prismIconKey(cfg).?);
	try std.testing.expect(prismIconKey("[General]\nname=Pack\n") == null);
	try std.testing.expect(prismIconKey("[General]\niconKey=\n") == null);
}
