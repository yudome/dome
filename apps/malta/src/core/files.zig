const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;

pub fn read(ctx: *const Ctx, path: []const u8) !?[]const u8 {
    return Io.Dir.cwd().readFileAlloc(ctx.io, path, ctx.arena, .limited(16 << 20)) catch |e| switch (e) {
        error.FileNotFound, error.NotDir => null,
        else => |other| return other,
    };
}

pub fn exists(ctx: *const Ctx, path: []const u8) bool {
    Io.Dir.cwd().access(ctx.io, path, .{}) catch return false;
    return true;
}

pub fn write(ctx: *const Ctx, path: []const u8, data: []const u8) !void {
    const cwd = Io.Dir.cwd();
    const old: ?Io.Dir.Stat = cwd.statFile(ctx.io, path, .{}) catch null;
    var atomic = try cwd.createFileAtomic(ctx.io, path, .{ .replace = true, .make_path = true, .permissions = if (old) |s| s.permissions else .default_file });
    defer atomic.deinit(ctx.io);
    if (ctx.is_root) try copyOwner(atomic.file.handle, path);
    try atomic.file.writeStreamingAll(ctx.io, data);
    try atomic.file.sync(ctx.io);
    try atomic.replace(ctx.io);
}

fn copyOwner(fd: std.posix.fd_t, path: []const u8) !void {
    const linux = std.os.linux;
    var stx: linux.Statx = undefined;
    for ([_][]const u8{ path, std.fs.path.dirname(path) orelse "." }) |p| {
        const z = try std.posix.toPosixPath(p);
        if (linux.errno(linux.statx(linux.AT.FDCWD, &z, 0, .{ .UID = true, .GID = true }, &stx)) != .SUCCESS) continue;
        if (linux.errno(linux.fchown(fd, stx.uid, stx.gid)) != .SUCCESS) return error.SetOwnerFailed;
        return;
    }
}

pub fn restore(ctx: *const Ctx, path: []const u8, old: ?[]const u8) !void {
    if (old) |text| return write(ctx, path, text);
    Io.Dir.cwd().deleteFile(ctx.io, path) catch |e| if (e != error.FileNotFound) return e;
}

pub fn link(ctx: *const Ctx, path: []const u8) ?[]const u8 {
    var buf: [Io.Dir.max_path_bytes]u8 = undefined;
    const n = Io.Dir.cwd().readLink(ctx.io, path, &buf) catch return null;
    return ctx.arena.dupe(u8, buf[0..n]) catch null;
}

pub fn real(ctx: *const Ctx, path: []const u8) ?[]const u8 {
    return Io.Dir.cwd().realPathFileAlloc(ctx.io, path, ctx.arena) catch null;
}

pub const Lock = struct {
    file: Io.File,

    pub fn release(self: Lock, ctx: *const Ctx) void {
        self.file.close(ctx.io);
    }

    pub fn keepAcrossExec(self: Lock) !void {
        if (std.os.linux.errno(std.os.linux.fcntl(self.file.handle, std.posix.F.SETFD, 0)) != .SUCCESS) return error.LockLost;
    }
};

pub fn lockDir(ctx: *const Ctx, path: []const u8, kind: Io.File.Lock) !Lock {
    return (try open(ctx, path, kind, true)).?;
}

pub fn tryLockDir(ctx: *const Ctx, path: []const u8, kind: Io.File.Lock) !?Lock {
    return open(ctx, path, kind, false);
}

fn open(ctx: *const Ctx, path: []const u8, kind: Io.File.Lock, wait: bool) !?Lock {
    const dir = try Io.Dir.cwd().openDir(ctx.io, path, .{ .iterate = true });
    const file: Io.File = .{ .handle = dir.handle, .flags = .{ .nonblocking = false } };
    errdefer file.close(ctx.io);
    if (wait) try file.lock(ctx.io, kind) else if (!try file.tryLock(ctx.io, kind)) {
        file.close(ctx.io);
        return null;
    }
    return .{ .file = file };
}

pub fn copyFlake(ctx: *const Ctx, from: []const u8, to: []const u8) !void {
    const cwd = Io.Dir.cwd();
    try cwd.createDirPath(ctx.io, to);
    var dir = try cwd.openDir(ctx.io, from, .{ .iterate = true });
    defer dir.close(ctx.io);
    var it = dir.iterate();
    while (try it.next(ctx.io)) |entry| {
        if (skipped(entry.name)) continue;
        const src = try ctx.path("{s}/{s}", .{ from, entry.name });
        const dst = try ctx.path("{s}/{s}", .{ to, entry.name });
        switch (entry.kind) {
            .directory => try copyFlake(ctx, src, dst),
            .sym_link => try cwd.symLink(ctx.io, link(ctx, src) orelse return error.FileNotFound, dst, .{}),
            .file => try cwd.copyFile(src, cwd, dst, ctx.io, .{}),
            else => {},
        }
    }
}

pub const build_dir = ".malta-build";

fn skipped(name: []const u8) bool {
    for ([_][]const u8{ ".git", ".jj", ".direnv", "result", build_dir }) |n| if (std.mem.eql(u8, n, name)) return true;
    return false;
}

pub fn ignoreSignals() void {
    const act: std.posix.Sigaction = .{ .handler = .{ .handler = std.posix.SIG.IGN }, .mask = std.posix.sigemptyset(), .flags = 0 };
    for ([_]std.posix.SIG{ .INT, .TERM, .HUP, .QUIT }) |s| std.posix.sigaction(s, &act, null);
}
