const std = @import("std");

pub const Io = std.Io;
pub const Allocator = std.mem.Allocator;

pub var spawned: std.atomic.Value(u64) = .init(0);

pub fn spawn(io: Io, options: std.process.SpawnOptions) std.process.SpawnError!std.process.Child {
	_ = spawned.fetchAdd(1, .monotonic);
	return start(io, options);
}

/// Starts `argv` with no stdio and reaps it off-thread, so it never lingers as a zombie.
pub fn detach(io: Io, argv: []const []const u8) std.process.SpawnError!void {
	const child = try spawn(io, .{ .argv = argv, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore });
	const reaper = std.Thread.spawn(.{}, reap, .{ io, child }) catch return;
	reaper.detach();
}

fn reap(io: Io, child: std.process.Child) void {
	var owned = child;
	_ = owned.wait(io) catch {};
}

fn start(io: Io, options: std.process.SpawnOptions) std.process.SpawnError!std.process.Child {
	const search = if (options.environ_map) |map| map.get("PATH") else null;
	if (options.argv.len == 0 or !runnable(options.argv[0], search orelse std.mem.span(std.c.getenv("PATH") orelse "/usr/bin"))) return error.FileNotFound;

	return std.process.spawn(io, options);
}

pub fn runnable(name: []const u8, search: []const u8) bool {
	var buffer: [std.fs.max_path_bytes]u8 = undefined;
	return which(&buffer, name, search) != null;
}

pub fn which(buffer: *[std.fs.max_path_bytes]u8, name: []const u8, search: []const u8) ?[]const u8 {
	if (std.mem.indexOfScalar(u8, name, '/') != null) return if (executable(buffer, name)) buffer[0..name.len] else null;

	var dirs = std.mem.tokenizeScalar(u8, search, ':');
	while (dirs.next()) |dir| {
		const full = std.fmt.bufPrint(buffer, "{s}/{s}", .{ dir, name }) catch continue;
		if (executable(buffer, full)) return full;
	}

	return null;
}

fn executable(buffer: *[std.fs.max_path_bytes]u8, path: []const u8) bool {
	if (path.len >= buffer.len) return false;
	if (path.ptr != buffer.ptr) @memcpy(buffer[0..path.len], path);
	buffer[path.len] = 0;
	return std.c.access(@ptrCast(buffer), std.c.X_OK) == 0;
}

test "runnable finds binaries on the search path and rejects missing ones" {
	try std.testing.expect(runnable("sh", "/nonexistent:/usr/bin:/bin"));
	try std.testing.expect(runnable("/bin/sh", ""));
	try std.testing.expect(!runnable("yudae-no-such-binary", "/usr/bin:/bin"));
	try std.testing.expect(!runnable("/nonexistent/sh", "/usr/bin"));
}

pub const Result = struct {
	code: u8,
	out: []u8,
	err: []u8,

	pub fn deinit(self: Result, allocator: Allocator) void {
		allocator.free(self.out);
		allocator.free(self.err);
	}
};

pub const Options = struct {
	env: ?*const std.process.Environ.Map = null,
	cwd: ?[]const u8 = null,
	limit: usize = 4 * 1024 * 1024,
};

pub fn run(io: Io, allocator: Allocator, argv: []const []const u8) !Result {
	return runWith(io, allocator, argv, .{});
}

pub fn runWith(io: Io, allocator: Allocator, argv: []const []const u8, options: Options) !Result {
	return runFull(io, allocator, argv, options.env, options.limit, options.cwd);
}

fn runFull(io: Io, allocator: Allocator, argv: []const []const u8, environ_map: ?*const std.process.Environ.Map, limit: usize, cwd: ?[]const u8) !Result {
	var child = try start(io, .{
		.argv = argv,
		.cwd = if (cwd) |path| .{ .path = path } else .inherit,
		.stdin = .ignore,
		.stdout = .pipe,
		.stderr = .pipe,
		.environ_map = environ_map,
	});

	var multi_buffer: Io.File.MultiReader.Buffer(2) = undefined;
	var multi: Io.File.MultiReader = undefined;
	multi.init(allocator, io, multi_buffer.toStreams(), &.{ child.stdout.?, child.stderr.? });
	defer multi.deinit();

	while (multi.fill(64, .none)) |_| {
		if (multi.reader(0).buffered().len > limit) {
			if (child.id) |pid| _ = std.posix.kill(pid, std.posix.SIG.KILL) catch {};
			break;
		}
		if (multi.reader(1).buffered().len > 64 * 1024) break;
	} else |err| switch (err) {
		error.EndOfStream => {},
		else => |e| return e,
	}

	try multi.checkAnyError();

	const term = child.wait(io) catch {
		return .{ .code = 1, .out = try multi.toOwnedSlice(0), .err = try multi.toOwnedSlice(1) };
	};

	const code: u8 = switch (term) {
		.exited => |status| status,
		else => 1,
	};

	return .{ .code = code, .out = try multi.toOwnedSlice(0), .err = try multi.toOwnedSlice(1) };
}

pub fn line(allocator: Allocator, raw: []const u8) ![]u8 {
	var out: std.ArrayList(u8) = .empty;
	errdefer out.deinit(allocator);

	var it = std.mem.tokenizeAny(u8, raw, " \t");
	while (it.next()) |token| {
		if (token[0] == '%') continue;
		const mark = out.items.len;
		if (mark > 0) try out.append(allocator, ' ');
		const begin = out.items.len;
		var index: usize = 0;
		while (index < token.len) : (index += 1) {
			if (token[index] == '%' and index + 1 < token.len) {
				index += 1;
				continue;
			}
			try out.append(allocator, token[index]);
		}
		if (out.items.len == begin) out.shrinkRetainingCapacity(mark);
	}

	return out.toOwnedSlice(allocator);
}

test "the exec line loses its field codes" {
	const text = try line(std.testing.allocator, "/usr/bin/app %U --flag=a%b %f x%%");
	defer std.testing.allocator.free(text);
	try std.testing.expectEqualStrings("/usr/bin/app --flag=a x", text);
}
