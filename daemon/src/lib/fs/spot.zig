const std = @import("std");
const guardmod = @import("guard.zig");

const linux = std.os.linux;
const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Identity = struct {
	dev: u64 = 0,
	ino: u64 = 0,
	born_ns: i64 = 0,
	size: u64 = 0,
	mtime_ns: i64 = 0,
	kind: Kind = .other,

	pub const Kind = enum { file, dir, link, other };

	pub fn same(self: Identity, other: Identity) bool {
		if (self.dev != other.dev or self.ino != other.ino or self.born_ns != other.born_ns or self.kind != other.kind) return false;
		return self.kind == .dir or (self.size == other.size and self.mtime_ns == other.mtime_ns);
	}
};

pub const Spot = struct {
	dir: Io.Dir,
	name: [:0]const u8,
	path: []const u8,

	pub fn open(io: Io, arena: Allocator, path: []const u8) !Spot {
		const parent = std.fs.path.dirname(path) orelse return error.BadPath;
		const real = Io.Dir.cwd().realPathFileAlloc(io, parent, arena) catch |err| return if (err == error.FileNotFound) error.NotFound else err;
		return within(arena, real, std.fs.path.basename(path));
	}

	fn within(arena: Allocator, real: []const u8, base: []const u8) !Spot {
		if (base.len == 0 or base.len > 255 or std.mem.eql(u8, base, ".") or std.mem.eql(u8, base, "..") or std.mem.indexOfScalar(u8, base, '/') != null) return error.BadPath;
		const flags: linux.O = .{ .DIRECTORY = true, .CLOEXEC = true };
		const fd = guardmod.openat2(linux.AT.FDCWD, real, @bitCast(flags), 0, guardmod.resolve_no_symlinks) catch return error.TargetChanged;
		return .{
			.dir = .{ .handle = fd },
			.name = try arena.dupeSentinel(u8, base, 0),
			.path = if (real.len == 1) try std.fmt.allocPrint(arena, "/{s}", .{base}) else try std.fmt.allocPrint(arena, "{s}/{s}", .{ real, base }),
		};
	}

	pub fn exact(arena: Allocator, path: []const u8) !Spot {
		return within(arena, std.fs.path.dirname(path) orelse return error.BadPath, std.fs.path.basename(path));
	}

	pub fn close(self: Spot, io: Io) void {
		self.dir.close(io);
	}

	pub fn identity(self: Spot) !Identity {
		var stat: linux.Statx = undefined;
		var want = linux.STATX.BASIC_STATS;
		want.BTIME = true;
		return switch (linux.errno(linux.statx(self.dir.handle, self.name, linux.AT.SYMLINK_NOFOLLOW, want, &stat))) {
			.SUCCESS => .{
				.dev = @as(u64, stat.dev_major) << 32 | stat.dev_minor,
				.ino = stat.ino,
				.born_ns = if (stat.mask.BTIME) @as(i64, stat.btime.sec) * std.time.ns_per_s + stat.btime.nsec else 0,
				.size = stat.size,
				.mtime_ns = @as(i64, stat.mtime.sec) * std.time.ns_per_s + stat.mtime.nsec,
				.kind = switch (stat.mode & linux.S.IFMT) {
					linux.S.IFREG => .file,
					linux.S.IFDIR => .dir,
					linux.S.IFLNK => .link,
					else => .other,
				},
			},
			.NOENT, .NOTDIR => error.NotFound,
			.ACCES => error.AccessDenied,
			else => error.InputOutput,
		};
	}

	pub fn moveTo(self: Spot, to: Spot) !void {
		return self.rename(to, .{ .NOREPLACE = true });
	}

	pub fn swap(self: Spot, with: Spot) !void {
		return self.rename(with, .{ .EXCHANGE = true });
	}

	fn rename(self: Spot, to: Spot, how: linux.RENAME) !void {
		return switch (linux.errno(linux.renameat2(self.dir.handle, self.name, to.dir.handle, to.name, how))) {
			.SUCCESS => {},
			.EXIST => error.AlreadyExists,
			.XDEV => error.CrossDevice,
			.NOENT => error.NotFound,
			.ACCES, .PERM => error.AccessDenied,
			.INVAL => error.InsideItself,
			.NOSPC, .DQUOT => error.NoSpaceLeft,
			else => error.InputOutput,
		};
	}

	pub fn copyTo(self: Spot, io: Io, to: Spot) !void {
		if ((try self.identity()).kind != .dir) return copyOne(io, self.dir, self.name, to.dir, to.name);
		if (guardmod.hasPrefix(to.path, self.path)) return error.InsideItself;
		try to.dir.createDir(io, to.name, .default_dir);
		try copyInto(io, self.dir, self.name, to.dir, to.name, 0);
	}
};

fn copyInto(io: Io, from_parent: Io.Dir, from_name: []const u8, to_parent: Io.Dir, to_name: []const u8, depth: usize) !void {
	if (depth > 64) return error.TooDeep;
	var from = try from_parent.openDir(io, from_name, .{ .iterate = true, .follow_symlinks = false });
	defer from.close(io);
	var to = try to_parent.openDir(io, to_name, .{ .follow_symlinks = false });
	defer to.close(io);
	var items = from.iterate();
	while (try items.next(io)) |item| {
		if (item.kind != .directory) {
			try copyOne(io, from, item.name, to, item.name);
			continue;
		}
		try to.createDir(io, item.name, .default_dir);
		try copyInto(io, from, item.name, to, item.name, depth + 1);
	}
}

fn copyOne(io: Io, from: Io.Dir, from_name: []const u8, to: Io.Dir, to_name: []const u8) !void {
	const stat = try from.statFile(io, from_name, .{ .follow_symlinks = false });
	switch (stat.kind) {
		.file => Io.Dir.copyFile(from, from_name, to, to_name, io, .{ .replace = false }) catch |err| return if (err == error.PathAlreadyExists) error.AlreadyExists else err,
		.sym_link => {
			var buffer: [Io.Dir.max_path_bytes]u8 = undefined;
			const target = buffer[0..try from.readLink(io, from_name, &buffer)];
			to.symLink(io, target, to_name, .{}) catch |err| return if (err == error.PathAlreadyExists) error.AlreadyExists else err;
		},
		else => return error.SpecialFile,
	}
}
