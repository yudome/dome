const std = @import("std");
const folders = @import("../fs/places.zig");
const proc = @import("../sys/proc.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Map = std.StringHashMapUnmanaged([]const u8);

extern "c" fn yudae_mime_guess(name: ?[*:0]const u8, data: ?[*]const u8, len: usize, out: [*]u8, out_len: usize) c_int;
extern "c" fn yudae_mime_icons(mime: [*:0]const u8, out: [*]u8, out_len: usize) c_int;

const sniff_bytes = 512;
const max_sniffed = 8192;

const user_dirs = [_]struct { key: []const u8, icon: []const u8 }{
	.{ .key = "DESKTOP", .icon = "user-desktop" },
	.{ .key = "DOCUMENTS", .icon = "folder-documents" },
	.{ .key = "DOWNLOAD", .icon = "folder-download" },
	.{ .key = "MUSIC", .icon = "folder-music" },
	.{ .key = "PICTURES", .icon = "folder-pictures" },
	.{ .key = "PUBLICSHARE", .icon = "folder-publicshare" },
	.{ .key = "TEMPLATES", .icon = "folder-templates" },
	.{ .key = "VIDEOS", .icon = "folder-videos" },
};

const Guess = struct { mime: []const u8, uncertain: bool };

fn guess(a: Allocator, name: []const u8, data: ?[]const u8) ?Guess {
	var buffer: [256]u8 = undefined;
	const z = a.dupeSentinel(u8, name, 0) catch return null;
	const result = yudae_mime_guess(z.ptr, if (data) |bytes| bytes.ptr else null, if (data) |bytes| bytes.len else 0, &buffer, buffer.len);
	if (result < 0) return null;
	const mime = a.dupe(u8, buffer[0..@intCast(std.mem.indexOfScalar(u8, &buffer, 0) orelse buffer.len)]) catch return null;
	return .{ .mime = mime, .uncertain = result != 0 };
}

fn known(g: Guess) bool {
	return !g.uncertain or !std.mem.eql(u8, g.mime, "application/octet-stream");
}

pub const Mime = struct {
	arena: std.heap.ArenaAllocator,
	io: Io,
	mutex: std.Io.Mutex = .init,
	loaded: bool = false,
	places: Map = .empty,
	sniffed: std.StringHashMapUnmanaged([]const u8) = .empty,
	sniff_arena: ?std.heap.ArenaAllocator = null,

	pub fn init(allocator: Allocator, io: Io) Mime {
		return .{ .arena = std.heap.ArenaAllocator.init(allocator), .io = io };
	}

	pub fn warm(self: *Mime) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		self.load();
	}

	fn load(self: *Mime) void {
		if (self.loaded) return;
		self.loaded = true;
		const a = self.arena.allocator();
		const home = proc.home(self.io, a);
		self.places.put(a, home, "user-home") catch {};
		placeIcons(a, folders.load(self.io, a), home, &self.places) catch {};
	}

	pub fn icons(self: *Mime, arena: Allocator, path: []const u8, dir: bool) []const []const u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		self.load();

		var out: std.ArrayList([]const u8) = .empty;

		if (dir) {
			if (self.places.get(path)) |name| out.append(arena, name) catch {};
			out.append(arena, "folder") catch {};
			return out.items;
		}

		const name = std.fs.path.basename(path);
		const mime: []const u8 = if (guess(arena, name, null)) |found| blk: {
			if (known(found)) break :blk found.mime;
			break :blk self.sniffed.get(path) orelse "text/plain";
		} else self.sniffed.get(path) orelse "text/plain";

		var buffer: [1024]u8 = undefined;
		const z = arena.dupeSentinel(u8, mime, 0) catch return out.items;
		const written = yudae_mime_icons(z.ptr, &buffer, buffer.len);
		if (written > 0) {
			var lines = std.mem.splitScalar(u8, buffer[0..@intCast(written)], '\n');
			while (lines.next()) |line| {
				if (line.len > 0) out.append(arena, arena.dupe(u8, line) catch continue) catch {};
			}
		}
		out.append(arena, "unknown") catch {};
		return out.items;
	}

	pub fn learn(self: *Mime, path: []const u8) bool {
		const name = std.fs.path.basename(path);
		var scratch: [1024]u8 = undefined;
		var fixed = std.heap.FixedBufferAllocator.init(&scratch);
		self.mutex.lockUncancelable(self.io);
		self.load();
		const already = self.sniffed.contains(path) or if (guess(fixed.allocator(), name, null)) |found| known(found) else false;
		self.mutex.unlock(self.io);
		if (already) return false;

		var head_buffer: [sniff_bytes]u8 = undefined;
		var head_len: usize = 0;
		var read_ok = false;
		if (std.Io.Dir.cwd().openFile(self.io, path, .{})) |file| {
			defer file.close(self.io);
			var staging: [sniff_bytes]u8 = undefined;
			var reader = file.reader(self.io, &staging);
			if (reader.interface.readSliceShort(&head_buffer)) |count| {
				head_len = count;
				read_ok = true;
			} else |_| {}
		} else |_| {}

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		if (self.sniff_arena == null) self.sniff_arena = std.heap.ArenaAllocator.init(self.arena.child_allocator);
		if (self.sniffed.count() >= max_sniffed) {
			self.sniffed = .empty;
			_ = self.sniff_arena.?.reset(.retain_capacity);
		}
		const a = self.sniff_arena.?.allocator();
		const mime: []const u8 = if (!read_ok)
			"application/octet-stream"
		else blk: {
			const head = head_buffer[0..head_len];
			if (guess(a, name, head)) |found| {
				if (known(found)) break :blk found.mime;
			}
			break :blk textOrBinary(head);
		};
		const key = a.dupe(u8, path) catch return false;
		const value = a.dupe(u8, mime) catch return false;
		self.sniffed.put(a, key, value) catch return false;
		return !std.mem.eql(u8, mime, "text/plain");
	}

	pub fn typeOf(self: *Mime, arena: Allocator, name: []const u8) ?[]const u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		self.load();
		const found = guess(arena, name, null) orelse return null;
		return if (known(found)) found.mime else null;
	}
};

fn textOrBinary(head: []const u8) []const u8 {
	if (head.len == 0) return "application/x-zerosize";
	return if (std.mem.findScalar(u8, head, 0) == null) "text/plain" else "application/octet-stream";
}

fn placeIcons(a: Allocator, body: []const u8, home: []const u8, map: *Map) !void {
	for (user_dirs) |dir| {
		const path = try folders.value(a, body, home, dir.key) orelse continue;
		if (!std.mem.eql(u8, path, home)) try map.put(a, path, dir.icon);
	}
}

test "a file name finds its mime type and the icon names to try" {
	var mime = Mime.init(std.testing.allocator, std.testing.io);
	defer mime.arena.deinit();
	mime.loaded = true;
	const a = mime.arena.allocator();

	try std.testing.expectEqualStrings("text/rust", mime.typeOf(a, "Main.RS").?);
	try std.testing.expectEqualStrings("application/x-compressed-tar", mime.typeOf(a, "a.tar.gz").?);
	try std.testing.expectEqualStrings("application/gzip", mime.typeOf(a, "a.gz").?);
	try std.testing.expectEqualStrings("text/x-makefile", mime.typeOf(a, "Makefile").?);
	try std.testing.expectEqualStrings("text/x-readme", mime.typeOf(a, "README").?);
	try std.testing.expectEqualStrings("text/markdown", mime.typeOf(a, "README.md").?);
	try std.testing.expectEqualStrings("text/x-makefile", mime.typeOf(a, "Makefile.am").?);
	try std.testing.expectEqualStrings("application/x-sharedlib", mime.typeOf(a, "libc.so.6").?);
	try std.testing.expectEqualStrings("application/x-troff-man", mime.typeOf(a, "ls.1").?);
	try std.testing.expect(mime.typeOf(a, ".zshrc") == null);

	var icon_arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer icon_arena.deinit();
	const icons = mime.icons(icon_arena.allocator(), "/tmp/a.tar.gz", false);
	try std.testing.expectEqualStrings("application-x-compressed-tar", icons[0]);
	var generic = false;
	for (icons) |icon| if (std.mem.eql(u8, icon, "package-x-generic")) {
		generic = true;
	};
	try std.testing.expect(generic);

	try std.testing.expectEqualStrings("text/plain", textOrBinary("fn main() {}\n"));
	try std.testing.expectEqualStrings("application/octet-stream", textOrBinary("\x7fELF\x00\x01"));
	try std.testing.expectEqualStrings("application/x-zerosize", textOrBinary(""));

	try placeIcons(a, "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\nXDG_DESKTOP_DIR=\"$HOME/\"\n", "/home/u", &mime.places);
	try std.testing.expectEqualStrings("folder-download", mime.places.get("/home/u/Downloads").?);
	try std.testing.expect(mime.places.get("/home/u") == null);
}

test "learning sniffs unknown files once and keeps the result" {
	const io = std.testing.io;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	try tmp.dir.writeFile(io, .{ .sub_path = "notes", .data = "plain words\n" });
	try tmp.dir.writeFile(io, .{ .sub_path = "blob", .data = "\x7fELF\x00\x01" });
	const base = try std.fmt.allocPrint(std.testing.allocator, ".zig-cache/tmp/{s}", .{tmp.sub_path});
	defer std.testing.allocator.free(base);
	const notes = try std.fmt.allocPrint(std.testing.allocator, "{s}/notes", .{base});
	defer std.testing.allocator.free(notes);
	const blob = try std.fmt.allocPrint(std.testing.allocator, "{s}/blob", .{base});
	defer std.testing.allocator.free(blob);

	var mime = Mime.init(std.testing.allocator, io);
	defer mime.arena.deinit();
	defer if (mime.sniff_arena) |*arena| arena.deinit();
	mime.loaded = true;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	try std.testing.expectEqualStrings("text-plain", mime.icons(arena.allocator(), blob, false)[0]);
	try std.testing.expect(!mime.learn(notes));
	try std.testing.expect(mime.learn(blob));
	try std.testing.expect(!mime.learn(blob));
	try std.testing.expect(!std.mem.eql(u8, "text-plain", mime.icons(arena.allocator(), blob, false)[0]));
	try std.testing.expectEqualStrings("text-plain", mime.icons(arena.allocator(), notes, false)[0]);
}
