const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const alpmdb = @import("../core/alpmdb.zig");
const pacmanconf = @import("../core/pacmanconf.zig");
const origins_mod = @import("../core/origins.zig");
const ui = @import("../ui.zig");

pub const World = struct {
    ctx: *const Ctx,
    repos: []const []const u8,
    sync: alpmdb.Index,
    local: alpmdb.Index,
    origins: origins_mod.Origins,
    sync_names: std.StringHashMapUnmanaged(alpmdb.Pkg) = .empty,
    local_names: std.StringHashMapUnmanaged(alpmdb.Pkg) = .empty,

    pub fn load(ctx: *const Ctx) !World {
        const repos = try pacmanconf.repos(ctx.io, ctx.arena, ctx.pacman_conf, ctx.dbpath);
        const sync = try alpmdb.loadSyncIndex(ctx.io, ctx.arena, ctx.dbpath, repos, try ctx.syncIndexPath());
        const local = alpmdb.loadLocalIndex(ctx.io, ctx.arena, ctx.dbpath, try ctx.localIndexPath()) catch |e| {
            ui.err("can't read the pacman database at {s}/local ({s})", .{ ctx.dbpath, @errorName(e) });
            return e;
        };
        var w: World = .{
            .ctx = ctx,
            .repos = repos,
            .sync = sync,
            .local = local,
            .origins = try origins_mod.Origins.load(ctx.io, ctx.arena, ctx.state_dir),
        };
        try w.indexNames(w.sync, &w.sync_names);
        try w.indexNames(w.local, &w.local_names);
        return w;
    }

    fn indexNames(w: *World, idx: alpmdb.Index, map: *std.StringHashMapUnmanaged(alpmdb.Pkg)) !void {
        var it = idx.lines();
        while (it.next()) |line| {
            const p = alpmdb.parseLine(line) orelse continue;
            const gop = try map.getOrPut(w.ctx.arena, p.name);
            if (!gop.found_existing) gop.value_ptr.* = p;
        }
    }

    pub fn reloadLocal(w: *World) !void {
        w.local = try alpmdb.loadLocalIndex(w.ctx.io, w.ctx.arena, w.ctx.dbpath, try w.ctx.localIndexPath());
        w.local_names = .empty;
        try w.indexNames(w.local, &w.local_names);
    }

    pub fn reloadSync(w: *World) !void {
        w.sync = try alpmdb.loadSyncIndex(w.ctx.io, w.ctx.arena, w.ctx.dbpath, w.repos, try w.ctx.syncIndexPath());
        w.sync_names = .empty;
        try w.indexNames(w.sync, &w.sync_names);
    }

    pub fn sourceOf(w: *const World, name: []const u8) []const u8 {
        if (w.origins.get(name)) |e| return e.source.label();
        if (w.sync_names.get(name)) |p| return p.repo;
        return "foreign";
    }

    pub fn saveOrigins(w: *const World) void {
        if (w.ctx.dry_run) return;
        w.origins.save(w.ctx.io) catch |e| ui.warn("could not save {s}: {s}", .{ w.origins.file, @errorName(e) });
    }

    pub fn suggest(w: *const World, term: []const u8, out: [][]const u8) []const []const u8 {
        var n: usize = 0;
        var it = w.sync.lines();
        while (it.next()) |line| {
            if (n == out.len) break;
            const p = alpmdb.parseLine(line) orelse continue;
            if (std.ascii.findIgnoreCase(p.name, term) != null) {
                out[n] = p.name;
                n += 1;
            }
        }
        return out[0..n];
    }
};
