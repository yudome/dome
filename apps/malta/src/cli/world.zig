const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const alpmdb = @import("../core/alpmdb.zig");
const pacmanconf = @import("../core/pacmanconf.zig");
const origins_mod = @import("../core/origins.zig");
const aur = @import("../core/aur.zig");
const provider = @import("../core/provider.zig");
const ui = @import("../ui/mod.zig");

pub const Sources = struct {
    repo: bool = true,
    aur: bool = true,
    flatpak: bool = true,
    only: bool = false,

    pub fn parse(s: *Sources, a: []const u8) bool {
        const which = std.meta.stringToEnum(enum { @"--repo", @"--aur", @"--flatpak" }, a) orelse return false;
        if (!s.only) s.* = .{ .repo = false, .aur = false, .flatpak = false, .only = true };
        switch (which) {
            .@"--repo" => s.repo = true,
            .@"--aur" => s.aur = true,
            .@"--flatpak" => s.flatpak = true,
        }
        return true;
    }
};

pub const World = struct {
    ctx: *const Ctx,
    repos: []const []const u8,
    sync: alpmdb.Index,
    local: alpmdb.Index,
    aur: ?alpmdb.Index,
    origins: origins_mod.Origins,

    pub fn load(ctx: *const Ctx) !World {
        return loadMode(ctx, false);
    }

    pub fn loadInstant(ctx: *const Ctx) !World {
        return loadMode(ctx, true);
    }

    fn loadMode(ctx: *const Ctx, instant: bool) !World {
        var w: World = .{
            .ctx = ctx,
            .repos = try pacmanconf.repos(ctx.io, ctx.arena, ctx.pacman_conf, ctx.dbpath),
            .sync = .{ .data = "" },
            .local = .{ .data = "" },
            .aur = aur.loadIndex(ctx),
            .origins = try origins_mod.Origins.load(ctx.io, ctx.arena, ctx.state_dir),
        };
        var local = ctx.io.async(loadLocalNow, .{ instant, ctx.io, ctx.arena, ctx.dbpath, try ctx.localIndexPath() });
        if (instant) {
            w.sync = alpmdb.loadSyncIndexInstant(ctx.io, ctx.arena, ctx.dbpath, w.repos, try ctx.syncIndexPath()) catch |e| {
                _ = local.cancel(ctx.io) catch {};
                return e;
            };
        } else w.reloadSync() catch |e| {
            _ = local.cancel(ctx.io) catch {};
            return e;
        };
        w.local = local.await(ctx.io) catch |e| {
            ui.err("can't read the pacman database at {s}/local ({s})", .{ ctx.dbpath, @errorName(e) });
            return e;
        };
        return w;
    }

    pub fn loadLocal(ctx: *const Ctx) !World {
        return .{
            .ctx = ctx,
            .repos = &.{},
            .sync = .{ .data = "" },
            .local = try alpmdb.loadLocalIndex(ctx.io, ctx.arena, ctx.dbpath, try ctx.localIndexPath()),
            .aur = null,
            .origins = try origins_mod.Origins.load(ctx.io, ctx.arena, ctx.state_dir),
        };
    }

    pub fn reloadLocal(w: *World) !void {
        w.local = try alpmdb.loadLocalIndex(w.ctx.io, w.ctx.arena, w.ctx.dbpath, try w.ctx.localIndexPath());
    }

    pub fn reloadSync(w: *World) !void {
        w.sync = try alpmdb.loadSyncIndex(w.ctx.io, w.ctx.arena, w.ctx.dbpath, w.repos, try w.ctx.syncIndexPath());
    }

    pub fn sourceOf(w: *const World, name: []const u8) []const u8 {
        if (w.origins.get(name)) |e| {
            if (e.source == .deb or e.source == .rpm) if (repoOfPath(e.path)) |repo| return repo;
            return e.source.label();
        }
        if (w.sync.get(name)) |p| return p.repo;
        if (w.aur) |idx| if (idx.get(name) != null) return "aur";
        return "foreign";
    }

    pub fn detect(w: *const World, name: []const u8) provider.Provider {
        return provider.detect(name, w.sync.get(name) != null, w.provides(name));
    }

    pub fn providerOf(w: *const World, name: []const u8) provider.Provider {
        if (w.origins.get(name)) |e| return switch (e.source) {
            .repo => .repo,
            .aur => .aur,
            .flatpak => .flatpak,
            .appimage => .appimage,
            .deb => .deb,
            .rpm => .rpm,
            .pkg => .file,
        };
        return if (w.sync.get(name) == null) .aur else .repo;
    }

    fn provides(w: *const World, name: []const u8) bool {
        var it = w.sync.lines();
        while (it.next()) |line| {
            const p = alpmdb.parseLine(line) orelse continue;
            var pit = std.mem.tokenizeScalar(u8, p.provides, ' ');
            while (pit.next()) |pv| if (std.mem.eql(u8, pv, name)) return true;
        }
        return false;
    }

    pub fn saveOrigins(w: *const World) void {
        if (w.ctx.dry_run) return;
        w.origins.save(w.ctx.io) catch |e| ui.warn("could not save {s}: {s}", .{ w.origins.file, @errorName(e) });
    }

    fn repoOfPath(path: []const u8) ?[]const u8 {
        if (path.len == 0 or path[0] == '/') return null;
        const i = std.mem.findScalar(u8, path, '/') orelse return null;
        return path[0..i];
    }
};

fn loadLocalNow(instant: bool, io: std.Io, gpa: std.mem.Allocator, dbpath: []const u8, cache_path: []const u8) !alpmdb.Index {
    return if (instant) alpmdb.loadLocalIndexInstant(io, gpa, dbpath, cache_path) else alpmdb.loadLocalIndex(io, gpa, dbpath, cache_path);
}

test "repoOfPath" {
    try std.testing.expectEqualStrings("fedora", World.repoOfPath("fedora/fastfetch").?);
    try std.testing.expect(World.repoOfPath("/home/u/fastfetch.rpm") == null);
    try std.testing.expect(World.repoOfPath("fastfetch.rpm") == null);
}
