const std = @import("std");
const Io = std.Io;
const ctxmod = @import("../ctx.zig");
const Ctx = ctxmod.Ctx;
const World = @import("world.zig").World;
const aur = @import("../core/aur.zig");
const flatpak = @import("../core/flatpak.zig");
const local = @import("../core/local.zig");
const pacmanconf = @import("../core/pacmanconf.zig");
const mirrors = @import("../core/mirrors.zig");
const tui = @import("../tui.zig");
const ui = @import("../ui.zig");

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    var names: std.ArrayList([]const u8) = .empty;
    var files: std.ArrayList([]const u8) = .empty;
    var force: enum { auto, repo, aur, flatpak } = .auto;
    var skip_review = false;
    var app_name: ?[]const u8 = null;
    var i: usize = 0;
    while (i < args.len) : (i += 1) {
        const a = args[i];
        if (std.mem.eql(u8, a, "--local") or std.mem.eql(u8, a, "-l")) {
            if (i + 1 >= args.len) {
                ui.err("--local needs a file, e.g.  mt install --local ~/Downloads/app.deb", .{});
                return error.BadArgs;
            }
            i += 1;
            try files.append(ctx.arena, args[i]);
        } else if (std.mem.eql(u8, a, "--name") and i + 1 < args.len) {
            i += 1;
            app_name = args[i];
        } else if (std.mem.eql(u8, a, "--repo")) {
            force = .repo;
        } else if (std.mem.eql(u8, a, "--aur")) {
            force = .aur;
        } else if (std.mem.eql(u8, a, "--flatpak")) {
            force = .flatpak;
        } else if (std.mem.eql(u8, a, "--skip-review")) {
            skip_review = true;
        } else if (a.len > 0 and a[0] == '-') {
            ui.err("unknown option for install: {s}", .{a});
            return error.BadArgs;
        } else if (looksLikeFile(ctx, a)) {
            try files.append(ctx.arena, a);
        } else try names.append(ctx.arena, a);
    }
    if (names.items.len == 0 and files.items.len == 0) {
        ui.err("what should I install?  e.g.  mt install firefox", .{});
        return error.BadArgs;
    }

    var w = try World.load(ctx);

    var repo_t: std.ArrayList([]const u8) = .empty;
    var fp_t: std.ArrayList([]const u8) = .empty;
    var aur_q: std.ArrayList([]const u8) = .empty;
    for (names.items) |n| {
        switch (force) {
            .repo => try repo_t.append(ctx.arena, n),
            .aur => try aur_q.append(ctx.arena, n),
            .flatpak => try fp_t.append(ctx.arena, n),
            .auto => {
                if (w.sync.get(n) != null) {
                    try repo_t.append(ctx.arena, n);
                } else if (flatpak.looksLikeAppId(n)) {
                    try fp_t.append(ctx.arena, n);
                } else if (providedBySync(&w, n)) {
                    try repo_t.append(ctx.arena, n);
                } else try aur_q.append(ctx.arena, n);
            },
        }
    }

    var aur_targets: std.ArrayList(aur.Pkg) = .empty;
    if (aur_q.items.len > 0) {
        aur.refreshInBackground(ctx);
        const found = aur.lookup(ctx, aur_q.items) catch |e| {
            ui.err("couldn't reach the AUR to look up: {s}", .{try std.mem.join(ctx.arena, ", ", aur_q.items)});
            return e;
        };
        var missing = false;
        for (aur_q.items) |n| {
            var hit: ?aur.Pkg = null;
            for (found) |p| if (std.mem.eql(u8, p.Name, n)) {
                hit = p;
            };
            if (hit) |p| {
                try aur_targets.append(ctx.arena, p);
            } else {
                missing = true;
                ui.err("'{s}' isn't in the repos{s}", .{ n, if (force == .repo) "" else " or the AUR" });
                var sbuf: [3][]const u8 = undefined;
                const s = w.suggest(n, &sbuf);
                if (s.len > 0) ui.plain("    did you mean: {s}?", .{try std.mem.join(ctx.arena, ", ", s)});
                ui.plain("    try:  mt search {s}", .{n});
            }
        }
        if (missing) return error.NotFound;
    }

    var plan: ?aur.Plan = null;
    if (aur_targets.items.len > 0) plan = try aur.resolve(ctx, &w, aur_targets.items);

    if (fp_t.items.len > 0 and !flatpak.available(ctx)) {
        ui.err("{s} looks like a Flatpak app, but flatpak isn't installed", .{fp_t.items[0]});
        ui.plain("    get it with:  mt install flatpak", .{});
        return error.MissingFlatpak;
    }

    var count: usize = files.items.len + repo_t.items.len + fp_t.items.len;
    if (repo_t.items.len > 0) ui.info("from the repos:  {s}", .{try std.mem.join(ctx.arena, ", ", repo_t.items)});
    if (plan) |p| {
        var bases: std.ArrayList([]const u8) = .empty;
        for (p.order) |b| try bases.append(ctx.arena, b.base);
        count += aur_targets.items.len;
        ui.info("from the AUR:    {s}  (builds: {s})", .{ try joinNames(ctx, aur_targets.items), try std.mem.join(ctx.arena, ", ", bases.items) });
        if (p.repo_deps.len > 0) ui.dim("build needs from the repos: {s}", .{try std.mem.join(ctx.arena, ", ", p.repo_deps)});
    }
    if (fp_t.items.len > 0) ui.info("from Flathub:    {s}", .{try std.mem.join(ctx.arena, ", ", fp_t.items)});
    for (files.items) |f| ui.info("local file:      {s}", .{f});
    if (!ctx.confirm("Install {d} package{s}?", .{ count, if (count == 1) "" else "s" }, true)) {
        ui.skip("nothing installed", .{});
        return;
    }

    var side: Side = .{ .ctx = ctx, .ids = fp_t.items, .argv = if (fp_t.items.len > 0) try flatpak.installArgv(ctx, fp_t.items) else &.{} };
    var group: Io.Group = .init;
    const alongside = fp_t.items.len > 0 and !ctx.dry_run and (repo_t.items.len > 0 or plan != null);
    if (alongside) group.async(ctx.io, Side.run, .{&side});
    errdefer if (alongside) side.wait(&group) catch {};
    if (repo_t.items.len > 0) {
        if (tui.screenAvailable(ctx)) try ctx.cacheSudo();
        var p = tui.Progress.begin(ctx, "malta · installing packages", 0);
        defer p.end();
        if (!try installFromFiles(ctx, &w, repo_t.items, &p)) {
            var argv: std.ArrayList([]const u8) = .empty;
            try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-S", "--needed", "--noconfirm" });
            try argv.appendSlice(ctx.arena, repo_t.items);
            p.runPacman(argv.items) catch |e| {
                if (e == error.CommandFailed) p.fail();
                return e;
            };
        }
    }
    if (plan) |p| try aur.buildAll(ctx, &w, p, skip_review);
    if (alongside) {
        try side.wait(&group);
    } else if (fp_t.items.len > 0) try flatpak.install(ctx, side.ids, side.argv);
    var known: aur.Provided = .{};
    if (files.items.len > 0) {
        try known.addIndex(ctx.arena, w.sync);
        try known.addIndex(ctx.arena, w.local);
    }
    for (files.items) |f| {
        local.install(ctx, &w.origins, f, app_name, &known) catch |e| {
            w.saveOrigins();
            return e;
        };
    }
    w.saveOrigins();
    if (!ctx.dry_run) ui.success("done", .{});
}

const Side = struct {
    ctx: *const Ctx,
    ids: []const []const u8,
    argv: []const []const u8,
    native: anyerror!flatpak.Native = .fallback,
    report: ?ctxmod.Report = null,
    done: bool = false,

    fn run(self: *Side) void {
        self.native = flatpak.installNative(self.ctx, self.ids);
        if (self.native catch .done == .fallback) self.report = ctxmod.runCapture(self.ctx.io, std.heap.smp_allocator, self.argv, null, 64 * 1024 * 1024) catch null;
    }

    fn wait(self: *Side, group: *Io.Group) !void {
        if (self.done) return;
        self.done = true;
        group.await(self.ctx.io) catch {};
        if (try self.native == .done) return;
        const r = self.report orelse return error.SpawnFailed;
        defer std.heap.smp_allocator.free(r.stdout);
        defer std.heap.smp_allocator.free(r.stderr);
        ui.writeStdoutAll(r.stdout);
        ui.writeStderrAll(r.stderr);
        if (r.code != 0) return error.CommandFailed;
    }
};

const Group = struct { repo: []const u8, servers: []const []const u8, jobs: std.ArrayList(mirrors.Job) = .empty, ok: bool = false };

fn fetchGroup(ctx: *const Ctx, g: *Group, track: *mirrors.Tracker) void {
    const scores = ctx.path("{s}/mirrors-{s}", .{ ctx.state_dir, g.repo }) catch return;
    g.ok = mirrors.fetch(ctx.io, std.heap.smp_allocator, scores, g.servers, g.jobs.items, track) catch false;
}

fn installFromFiles(ctx: *const Ctx, w: *const World, names: []const []const u8, p: *tui.Progress) !bool {
    const dir = try ctx.path("{s}/pkg", .{ctx.cache_dir});
    var targets: std.ArrayList([]const u8) = .empty;
    var fetched: std.ArrayList([]const u8) = .empty;
    var keep: std.ArrayList([]const u8) = .empty;
    var groups: std.ArrayList(Group) = .empty;
    var cache_dir: []const u8 = "";
    for (names) |n| {
        const pkg = w.sync.get(n) orelse return false;
        if (pkg.file.len == 0 or std.mem.findScalar(u8, pkg.file, '/') != null) return false;
        if (w.local.get(n)) |l| if (std.mem.eql(u8, l.version, pkg.version)) return false;
        const m = pacmanconf.mirror(ctx.io, ctx.arena, ctx.pacman_conf, pkg.repo) orelse return false;
        const cached = try ctx.path("{s}/{s}", .{ m.cache_dir, pkg.file });
        if (Io.Dir.cwd().access(ctx.io, try ctx.path("{s}{s}", .{ cached, if (m.sig_required) ".sig" else "" }), .{})) {
            try targets.append(ctx.arena, cached);
            continue;
        } else |_| {}
        const g = for (groups.items) |*g| {
            if (std.mem.eql(u8, g.repo, pkg.repo)) break g;
        } else blk: {
            try groups.append(ctx.arena, .{ .repo = pkg.repo, .servers = m.servers });
            break :blk &groups.items[groups.items.len - 1];
        };
        const f = try ctx.path("{s}/{s}", .{ dir, pkg.file });
        try g.jobs.append(ctx.arena, .{ .path = pkg.file, .out = f, .sig = m.sig_required });
        try fetched.append(ctx.arena, f);
        try targets.append(ctx.arena, f);
        if (m.sig_required) {
            const sig = try ctx.path("{s}.sig", .{f});
            try fetched.append(ctx.arena, sig);
            try keep.appendSlice(ctx.arena, &.{ f, sig });
            cache_dir = m.cache_dir;
        }
    }
    defer for (fetched.items) |f| Io.Dir.cwd().deleteFile(ctx.io, f) catch {};
    var job_total: usize = 0;
    for (groups.items) |g| job_total += g.jobs.items.len;
    if (job_total > 0) {
        try Io.Dir.cwd().createDirPath(ctx.io, dir);
        if (ctx.dry_run) {
            for (groups.items) |g| try ctx.run(try mirrors.argv(ctx.arena, g.servers[0], g.jobs.items));
        } else {
            var track: mirrors.Tracker = .{};
            var group: Io.Group = .init;
            for (groups.items) |*g| group.async(ctx.io, fetchGroup, .{ ctx, g, &track });
            p.total = job_total;
            p.label = "downloading packages";
            while (p.screen != null and track.done.load(.acquire) < job_total) {
                p.done = track.done.load(.acquire);
                p.tick();
                Io.sleep(ctx.io, .fromMilliseconds(80), .awake) catch {};
            }
            try group.await(ctx.io);
            for (groups.items) |g| if (!g.ok) return false;
        }
    }
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-U", "--needed", "--noconfirm" });
    try argv.appendSlice(ctx.arena, targets.items);
    p.runPacman(argv.items) catch |e| switch (e) {
        error.CommandFailed => return false,
        else => return e,
    };
    if (keep.items.len > 0) {
        var cp: std.ArrayList([]const u8) = .empty;
        try cp.appendSlice(ctx.arena, &.{ "cp", "-f", "--" });
        try cp.appendSlice(ctx.arena, keep.items);
        try cp.append(ctx.arena, cache_dir);
        ctx.runRoot(cp.items) catch {};
    }
    return true;
}

fn joinNames(ctx: *const Ctx, pkgs: []const aur.Pkg) ![]const u8 {
    var n: std.ArrayList([]const u8) = .empty;
    for (pkgs) |p| try n.append(ctx.arena, p.Name);
    return std.mem.join(ctx.arena, ", ", n.items);
}

fn providedBySync(w: *const World, name: []const u8) bool {
    var it = w.sync.lines();
    while (it.next()) |line| {
        const p = @import("../core/alpmdb.zig").parseLine(line) orelse continue;
        var pit = std.mem.tokenizeScalar(u8, p.provides, ' ');
        while (pit.next()) |pv| if (std.mem.eql(u8, pv, name)) return true;
    }
    return false;
}

fn looksLikeFile(ctx: *const Ctx, a: []const u8) bool {
    const pathy = std.mem.findScalar(u8, a, '/') != null or
        std.ascii.endsWithIgnoreCase(a, ".deb") or
        std.ascii.endsWithIgnoreCase(a, ".appimage") or
        std.mem.find(u8, a, ".pkg.tar") != null;
    if (!pathy) return false;
    Io.Dir.cwd().access(ctx.io, a, .{}) catch return false;
    return true;
}
