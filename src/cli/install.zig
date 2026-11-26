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
    var skipped: std.ArrayList([]const u8) = .empty;
    for (names.items) |n| {
        if (w.local.get(n) != null) {
            try skipped.append(ctx.arena, n);
            continue;
        }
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

    if (fp_t.items.len > 0 and flatpak.available(ctx)) {
        const apps = try flatpak.list(ctx);
        var keep: std.ArrayList([]const u8) = .empty;
        for (fp_t.items) |n| {
            var found = false;
            for (apps) |a| if (std.mem.eql(u8, a.id, n)) {
                found = true;
            };
            if (found) try skipped.append(ctx.arena, n) else try keep.append(ctx.arena, n);
        }
        fp_t = keep;
    }
    if (skipped.items.len > 0)
        ui.info("already installed, skipping: {s}", .{try std.mem.join(ctx.arena, ", ", skipped.items)});
    if (repo_t.items.len == 0 and aur_q.items.len == 0 and fp_t.items.len == 0 and files.items.len == 0) return;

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

    var resolved: []const Planned = &.{};
    if (repo_t.items.len > 0) {
        var argv: std.ArrayList([]const u8) = .empty;
        try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-Sp", "--needed", "--print-format", "%n %v %s %r %f" });
        try argv.appendSlice(ctx.arena, repo_t.items);
        const rows: []Planned = resolve(ctx, argv.items, repo_t.items) catch &.{};
        for (rows) |*r| if (r.size == 0 and r.file.len > 0) {
            const m = pacmanconf.mirror(ctx.io, ctx.arena, ctx.pacman_conf, r.repo) orelse continue;
            const f = Io.Dir.cwd().openFile(ctx.io, try ctx.path("{s}/{s}", .{ m.cache_dir, r.file }), .{}) catch continue;
            defer f.close(ctx.io);
            r.size = (f.stat(ctx.io) catch continue).size;
        };
        resolved = rows;
        if (resolved.len > 0) try showPlan(ctx, "Resolved", resolved) else ui.info("from the repos:  {s}", .{try std.mem.join(ctx.arena, ", ", repo_t.items)});
    }
    if (plan) |p| {
        var bases: std.ArrayList([]const u8) = .empty;
        for (p.order) |b| try bases.append(ctx.arena, b.base);
        ui.info("from the AUR:    {s}  (builds: {s})", .{ try joinNames(ctx, aur_targets.items), try std.mem.join(ctx.arena, ", ", bases.items) });
        if (p.repo_deps.len > 0) ui.dim("build needs from the repos: {s}", .{try std.mem.join(ctx.arena, ", ", p.repo_deps)});
    }
    if (fp_t.items.len > 0) ui.info("from Flathub:    {s}", .{try std.mem.join(ctx.arena, ", ", fp_t.items)});
    for (files.items) |f| ui.info("local file:      {s}", .{f});
    var asked: std.ArrayList([]const u8) = .empty;
    try asked.appendSlice(ctx.arena, repo_t.items);
    for (aur_targets.items) |p| try asked.append(ctx.arena, p.Name);
    try asked.appendSlice(ctx.arena, fp_t.items);
    for (files.items) |f| try asked.append(ctx.arena, std.fs.path.basename(f));
    if (!ctx.confirm("Install {s}?", .{try std.mem.join(ctx.arena, ", ", asked.items)}, true)) {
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
        if (!try installFromFiles(ctx, &w, repo_t.items, resolved, &p)) {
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
}

pub const Planned = struct { name: []const u8, version: []const u8, size: u64, repo: []const u8 = "", file: []const u8 = "", dep: bool };

pub fn resolve(ctx: *const Ctx, argv: []const []const u8, targets: []const []const u8) ![]Planned {
    const r = try ctx.capture(argv, null);
    if (r.code != 0) return error.CommandFailed;
    return parsePlan(ctx.arena, r.stdout, targets);
}

fn parsePlan(arena: std.mem.Allocator, text: []const u8, targets: []const []const u8) ![]Planned {
    var out: std.ArrayList(Planned) = .empty;
    var lines = std.mem.tokenizeScalar(u8, text, '\n');
    while (lines.next()) |l| {
        var it = std.mem.tokenizeScalar(u8, l, ' ');
        const name = it.next() orelse continue;
        const version = it.next() orelse continue;
        const size = std.fmt.parseInt(u64, it.next() orelse continue, 10) catch continue;
        var dep = true;
        for (targets) |t| dep = dep and !std.mem.eql(u8, t, name);
        try out.append(arena, .{ .name = name, .version = version, .size = size, .repo = it.next() orelse "", .file = it.next() orelse "", .dep = dep });
    }
    return out.items;
}

pub fn showPlan(ctx: *const Ctx, verb: []const u8, rows: []const Planned) !void {
    var total: u64 = 0;
    var np: usize = 0;
    var vp: usize = 0;
    var heads: std.ArrayList([]const u8) = .empty;
    for (rows) |r| {
        total += r.size;
        if (!r.dep) {
            try heads.append(ctx.arena, try ctx.path("{s} {s}", .{ r.name, r.version }));
            continue;
        }
        np = @max(np, r.name.len);
        vp = @max(vp, r.version.len);
    }
    var first = true;
    for (rows) |r| if (r.dep) {
        var sb: [32]u8 = undefined;
        ui.branch(first, "{[n]s: <[np]}  {[v]s: <[vp]}  {[s]s: >9}", .{ .n = r.name, .np = np, .v = r.version, .vp = vp, .s = ui.size(&sb, r.size) });
        first = false;
    };
    var tb: [32]u8 = undefined;
    ui.info("{s} {s} ({d} package{s}, {s})", .{ verb, try std.mem.join(ctx.arena, ", ", heads.items), rows.len, if (rows.len == 1) "" else "s", ui.size(&tb, total) });
}

test parsePlan {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const rows = try parsePlan(arena.allocator(), "nss 3.1-1 1200 extra nss-3.1-1-x86_64.pkg.tar.zst\nbad line\nfirefox 161.0-1 159600\n", &.{"firefox"});
    try std.testing.expectEqual(@as(usize, 2), rows.len);
    try std.testing.expect(rows[0].dep and !rows[1].dep);
    try std.testing.expectEqual(@as(u64, 1200), rows[0].size);
    try std.testing.expectEqualStrings("extra", rows[0].repo);
    try std.testing.expectEqualStrings("", rows[1].repo);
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

fn installFromFiles(ctx: *const Ctx, w: *const World, names: []const []const u8, plan: []const Planned, p: *tui.Progress) !bool {
    if (plan.len == 0) return false;
    for (names) |n| _ = w.sync.get(n) orelse return false;
    const dir = try ctx.path("{s}/pkg", .{ctx.cache_dir});
    var targets: std.ArrayList([]const u8) = .empty;
    var fetched: std.ArrayList([]const u8) = .empty;
    var keep: std.ArrayList([]const u8) = .empty;
    var groups: std.ArrayList(Group) = .empty;
    var dls: std.ArrayList(tui.Dl) = .empty;
    var deps: std.ArrayList([]const u8) = .empty;
    var cache_dir: []const u8 = "";
    for (plan) |pkg| {
        if (pkg.file.len == 0 or std.mem.findScalar(u8, pkg.file, '/') != null) return false;
        if (pkg.dep) try deps.append(ctx.arena, pkg.name);
        const m = pacmanconf.mirror(ctx.io, ctx.arena, ctx.pacman_conf, pkg.repo) orelse return false;
        const cached = try ctx.path("{s}/{s}", .{ m.cache_dir, pkg.file });
        if (Io.Dir.cwd().access(ctx.io, try ctx.path("{s}{s}", .{ cached, if (m.sig_required) ".sig" else "" }), .{})) {
            try targets.append(ctx.arena, cached);
            try dls.append(ctx.arena, .{ .name = pkg.name, .path = cached, .size = pkg.size });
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
        try dls.append(ctx.arena, .{ .name = pkg.name, .path = f, .size = pkg.size });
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
            p.downloading(dls.items, job_total);
            while (p.live and track.done.load(.acquire) < job_total) {
                p.tick();
                Io.sleep(ctx.io, .fromMilliseconds(80), .awake) catch {};
            }
            try group.await(ctx.io);
            var ok = true;
            for (groups.items) |g| ok = ok and g.ok;
            p.downloaded(ok);
            if (!ok) return false;
        }
    } else if (dls.items.len > 0) {
        p.downloading(dls.items, 0);
        p.downloaded(true);
    }
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-U", "--needed", "--noconfirm" });
    try argv.appendSlice(ctx.arena, targets.items);
    p.runPacman(argv.items) catch |e| switch (e) {
        error.CommandFailed => return false,
        else => return e,
    };
    if (deps.items.len > 0) {
        var d: std.ArrayList([]const u8) = .empty;
        try d.appendSlice(ctx.arena, &.{ ctx.pacman, "-D", "--asdeps" });
        try d.appendSlice(ctx.arena, deps.items);
        p.label = "";
        p.run(try ctx.rootArgv(d.items), null) catch {};
    }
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
