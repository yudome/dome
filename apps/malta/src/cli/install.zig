const std = @import("std");
const Io = std.Io;
const ctxmod = @import("../ctx.zig");
const Ctx = ctxmod.Ctx;
const World = @import("world.zig").World;
const alpmdb = @import("../core/alpmdb.zig");
const aur = @import("../core/aur.zig");
const eta = @import("../core/eta.zig");
const flatpak = @import("../core/flatpak.zig");
const local = @import("../core/local.zig");
const pacmanconf = @import("../core/pacmanconf.zig");
const mirrors = @import("../core/mirrors.zig");
const provider = @import("../core/provider.zig");
const suggest = @import("../core/suggest.zig");
const tui = @import("../tui/mod.zig");
const ui = @import("../ui/mod.zig");
const translate = @import("../translate/arch.zig");
const repos = @import("../repos/repo.zig");
const repo_install = @import("../repos/install.zig");
const repocli = @import("repo.zig");

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    var names: std.ArrayList([]const u8) = .empty;
    var files: std.ArrayList([]const u8) = .empty;
    var force: ?provider.Provider = null;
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
    var named: std.ArrayList([]const u8) = .empty;
    var aur_explicit: std.ArrayList([]const u8) = .empty;
    const configured = repos.load(ctx) catch &[_]repos.Repo{};
    for (names.items) |n| {
        if (w.local.get(n) != null) {
            try skipped.append(ctx.arena, n);
            continue;
        }
        if (std.mem.findScalar(u8, n, '/')) |slash| {
            const prefix = n[0..slash];
            const rest = n[slash + 1 ..];
            if (std.mem.eql(u8, prefix, "aur")) {
                try aur_q.append(ctx.arena, rest);
                try aur_explicit.append(ctx.arena, rest);
                continue;
            }
            if (std.mem.eql(u8, prefix, "flatpak") or std.mem.eql(u8, prefix, "flathub")) {
                try fp_t.append(ctx.arena, rest);
                continue;
            }
            if (hasRepo(configured, prefix)) {
                try named.append(ctx.arena, n);
                continue;
            }
        }
        switch (force orelse w.detect(n)) {
            .repo, .file, .appimage => try repo_t.append(ctx.arena, n),
            .aur => try aur_q.append(ctx.arena, n),
            .flatpak => try fp_t.append(ctx.arena, n),
            .deb, .rpm => try repo_t.append(ctx.arena, n),
        }
    }

    if (fp_t.items.len > 0) {
        var keep: std.ArrayList([]const u8) = .empty;
        for (fp_t.items) |n| try (if (flatpak.installed(ctx, n)) &skipped else &keep).append(ctx.arena, n);
        fp_t = keep;
    }
    if (skipped.items.len > 0)
        ui.info("already installed, skipping: {s}", .{try std.mem.join(ctx.arena, ", ", skipped.items)});

    var added: std.ArrayList(repos.Rec) = .empty;
    var opened: []const repos.Opened = &.{};
    if (named.items.len > 0 or (aur_q.items.len > 0 and force != .aur)) opened = try repos.openAll(ctx);
    for (named.items) |n| {
        const slash = std.mem.findScalar(u8, n, '/').?;
        var hit = repos.find(opened, n);
        if (hit == null) {
            for (configured) |r| if (std.mem.eql(u8, r.name, n[0..slash])) {
                if (repocli.Sync.start(ctx, r.name) catch null) |s| {
                    if (tui.screenAvailable(ctx)) s.waitBar();
                    _ = s.finish();
                }
                opened = try repos.openAll(ctx);
                hit = repos.find(opened, n);
                break;
            };
        }
        if (hit) |r| {
            try added.append(ctx.arena, r);
        } else {
            ui.err("no package {s} in repo {s}", .{ n[slash + 1 ..], n[0..slash] });
            return error.NotFound;
        }
    }
    if (aur_q.items.len > 0 and force != .aur) {
        var keep: std.ArrayList([]const u8) = .empty;
        for (aur_q.items) |n| {
            var explicit = false;
            for (aur_explicit.items) |x| if (std.mem.eql(u8, x, n)) {
                explicit = true;
                break;
            };
            if (!explicit) if (repos.find(opened, n)) |r| {
                try added.append(ctx.arena, r);
                continue;
            };
            try keep.append(ctx.arena, n);
        }
        aur_q = keep;
    }
    if (repo_t.items.len == 0 and aur_q.items.len == 0 and fp_t.items.len == 0 and files.items.len == 0) {
        if (added.items.len > 0) return installAdded(ctx, &w, opened, added.items);
        return;
    }

    var prep: flatpak.Prepared = undefined;
    var prep_group: Io.Group = .init;
    const prepping = fp_t.items.len > 0 and flatpak.available(ctx);
    if (prepping) {
        prep.init(ctx, fp_t.items);
        prep_group.async(ctx.io, flatpak.Prepared.load, .{&prep});
    }
    defer if (prepping) {
        prep_group.await(ctx.io) catch {};
        prep.deinit();
    };

    var aur_targets: std.ArrayList(aur.Pkg) = .empty;
    if (aur_q.items.len > 0) {
        aur.refreshInBackground(ctx);
        const found = aur.lookup(ctx, aur_q.items) catch |e| {
            ui.err("couldn't reach the AUR to look up: {s}", .{try std.mem.join(ctx.arena, ", ", aur_q.items)});
            return e;
        };
        var missing = false;
        var candidates: ?[]const suggest.Candidate = null;
        for (aur_q.items) |n| {
            var hit: ?aur.Pkg = null;
            for (found) |p| if (std.mem.eql(u8, p.Name, n)) {
                hit = p;
            };
            if (hit) |p| {
                try aur_targets.append(ctx.arena, p);
                continue;
            }
            if (candidates == null) candidates = try installCandidates(ctx, &w, opened);
            var suggested = false;
            if (suggest.closest(n, candidates.?)) |m| {
                suggested = true;
                if (suggest.offer(ctx, m)) {
                    switch (m.kind) {
                        .repo => {
                            try repo_t.append(ctx.arena, m.name);
                            continue;
                        },
                        .extra => if (repos.find(opened, m.name)) |r| {
                            try added.append(ctx.arena, r);
                            continue;
                        },
                        .flatpak => {
                            try fp_t.append(ctx.arena, m.name);
                            continue;
                        },
                        .aur => {
                            const alt = aur.lookup(ctx, &.{m.name}) catch &[_]aur.Pkg{};
                            var found_alt = false;
                            for (alt) |p| if (std.mem.eql(u8, p.Name, m.name)) {
                                try aur_targets.append(ctx.arena, p);
                                found_alt = true;
                                break;
                            };
                            if (found_alt) continue;
                        },
                        .local, .appimage => {},
                    }
                }
            }
            missing = true;
            if (!suggested) {
                ui.err("'{s}' isn't in the repos{s}", .{ n, if (force == .repo) "" else " or the AUR" });
                ui.plain("    try:  mt search {s}", .{n});
            }
        }
        if (missing) return error.NotFound;
    }
    if (repo_t.items.len == 0 and aur_targets.items.len == 0 and fp_t.items.len == 0 and files.items.len == 0) {
        if (added.items.len > 0) return installAdded(ctx, &w, opened, added.items);
        return;
    }

    var plan: ?aur.Plan = null;
    if (aur_targets.items.len > 0) plan = try aur.resolve(ctx, &w, aur_targets.items);

    if (fp_t.items.len > 0 and !flatpak.available(ctx)) {
        ui.err("{s} looks like a Flatpak app, but flatpak isn't installed", .{fp_t.items[0]});
        ui.plain("    get it with:  mt install flatpak", .{});
        return error.MissingFlatpak;
    }

    var rows: std.ArrayList(Planned) = .empty;
    var resolved: []Planned = &.{};
    if (repo_t.items.len > 0) {
        var argv: std.ArrayList([]const u8) = .empty;
        try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-Sp", "--needed", "--print-format", "%n %v %s %r %f" });
        try argv.appendSlice(ctx.arena, repo_t.items);
        resolved = resolve(ctx, argv.items, repo_t.items) catch &[_]Planned{};
        if (resolved.len > 0) try rows.appendSlice(ctx.arena, resolved) else try rows.appendSlice(ctx.arena, try plainRows(ctx, repo_t.items, .repo, false));
    }
    if (plan) |p| {
        var explicit: std.ArrayList([]const u8) = .empty;
        try explicit.appendSlice(ctx.arena, repo_t.items);
        for (aur_targets.items) |t| try explicit.append(ctx.arena, t.Name);
        if (p.repo_deps.len > 0) {
            var argv: std.ArrayList([]const u8) = .empty;
            try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-Sp", "--needed", "--print-format", "%n %v %s %r %f" });
            try argv.appendSlice(ctx.arena, p.repo_deps);
            const dep_rows = resolve(ctx, argv.items, explicit.items) catch try plainRows(ctx, p.repo_deps, .repo, true);
            for (dep_rows) |r| if (!hasRow(rows.items, r.name)) try rows.append(ctx.arena, r);
        }
        for (p.order) |b| {
            if (b.explicit.items.len > 0) {
                for (b.explicit.items) |n| try rows.append(ctx.arena, .{ .name = n, .version = b.version, .size = 0, .dep = false, .provider = .aur });
            } else try rows.append(ctx.arena, .{ .name = b.base, .version = b.version, .size = 0, .dep = true, .provider = .aur });
        }
    }
    if (prepping) {
        prep_group.await(ctx.io) catch {};
        for (try flatpak.planRows(ctx, &prep, fp_t.items)) |r| try rows.append(ctx.arena, .{ .name = r.id, .version = r.version, .size = r.size, .dep = r.dep, .provider = .flatpak });
    }
    for (files.items) |f| {
        const st = Io.Dir.cwd().statFile(ctx.io, f, .{}) catch null;
        try rows.append(ctx.arena, .{ .name = std.fs.path.basename(f), .version = "", .size = if (st) |s| s.size else 0, .dep = false, .provider = .file });
    }
    if (rows.items.len > 0) try showPlan(ctx, "", rows.items);
    var asked: std.ArrayList([]const u8) = .empty;
    try asked.appendSlice(ctx.arena, repo_t.items);
    for (aur_targets.items) |p| try asked.append(ctx.arena, p.Name);
    try asked.appendSlice(ctx.arena, fp_t.items);
    for (files.items) |f| try asked.append(ctx.arena, std.fs.path.basename(f));
    if (!ctx.confirm("Install {s}?", .{try std.mem.join(ctx.arena, ", ", asked.items)}, true)) return;

    var side: Side = .{ .ctx = ctx, .prep = if (prepping) &prep else null, .ids = fp_t.items, .argv = if (fp_t.items.len > 0) try flatpak.installArgv(ctx, fp_t.items) else &.{} };
    var group: Io.Group = .init;
    const alongside = fp_t.items.len > 0 and !ctx.dry_run and (repo_t.items.len > 0 or plan != null);
    if (alongside) group.async(ctx.io, Side.run, .{&side});
    errdefer if (alongside) side.wait(&group) catch {};
    if (repo_t.items.len > 0) {
        if (tui.screenAvailable(ctx)) try ctx.cacheSudo();
        var p = tui.Progress.begin(ctx, "malta · installing packages", resolved.len);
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
    } else if (prepping) try prep.install(side.argv);
    var installed: aur.Provided = .{};
    var known: translate.Arch = undefined;
    if (files.items.len > 0) {
        try installed.addIndex(ctx.arena, w.local);
        known = try translate.Arch.load(.{ .io = ctx.io, .gpa = ctx.arena, .dbpath = ctx.dbpath, .repos = w.repos, .cache_dir = ctx.cache_dir, .pacman_conf = ctx.pacman_conf });
        known.local = &installed.set;
    }
    for (files.items) |f| {
        local.install(ctx, &w.origins, f, app_name, &known) catch |e| {
            w.saveOrigins();
            return e;
        };
    }
    w.saveOrigins();
    if (added.items.len > 0) {
        try w.reloadLocal();
        try installAdded(ctx, &w, opened, added.items);
    }
    if (!ctx.dry_run) try w.reloadLocal();
}

fn installAdded(ctx: *const Ctx, w: *World, opened: []const repos.Opened, targets: []const repos.Rec) !void {
    var installed: aur.Provided = .{};
    try installed.addIndex(ctx.arena, w.local);
    var known = try translate.Arch.load(.{ .io = ctx.io, .gpa = ctx.arena, .dbpath = ctx.dbpath, .repos = w.repos, .cache_dir = ctx.cache_dir, .pacman_conf = ctx.pacman_conf });
    known.local = &installed.set;
    defer w.saveOrigins();
    try repo_install.run(ctx, &w.origins, &known, opened, targets);
}

pub const Planned = struct { name: []const u8, version: []const u8, size: u64, repo: []const u8 = "", file: []const u8 = "", dep: bool, provider: provider.Provider = .repo };

pub fn resolve(ctx: *const Ctx, argv: []const []const u8, targets: []const []const u8) ![]Planned {
    const r = try ctx.capture(argv, null);
    if (r.code != 0) return error.CommandFailed;
    const rows = try parsePlan(ctx.arena, r.stdout, targets);
    for (rows) |*p| if (p.size == 0 and p.file.len > 0) {
        const m = pacmanconf.mirror(ctx.io, ctx.arena, ctx.pacman_conf, p.repo) orelse continue;
        const f = Io.Dir.cwd().openFile(ctx.io, try ctx.path("{s}/{s}", .{ m.cache_dir, p.file }), .{}) catch continue;
        defer f.close(ctx.io);
        p.size = (f.stat(ctx.io) catch continue).size;
    };
    return rows;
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
    var provs: std.ArrayList([]const u8) = .empty;
    for (rows) |r| {
        total += r.size;
        try addProvider(ctx.arena, &provs, r.provider.label());
        np = @max(np, r.name.len);
        vp = @max(vp, r.version.len);
    }
    var ordered: std.ArrayList(Planned) = .empty;
    for (rows) |r| if (r.dep) try ordered.append(ctx.arena, r);
    for (rows) |r| if (!r.dep) try ordered.append(ctx.arena, r);
    const install = verb.len == 0;
    for (ordered.items, 0..) |r, i| {
        var sb: [32]u8 = undefined;
        var eb: [24]u8 = undefined;
        const size = if (r.size > 0) ui.size(&sb, r.size) else if (r.provider == .aur) "build" else "";
        const est = if (install and r.size > 0) blk: {
            var gb: [16]u8 = undefined;
            break :blk std.fmt.bufPrint(&eb, "~{s}", .{eta.format(&gb, eta.guess(r.size))}) catch "";
        } else "";
        const pos: ui.Row = if (i == 0) .top else if (i + 1 == ordered.items.len) .end else .mid;
        if (install) {
            const args = .{ .n = r.name, .np = np, .v = r.version, .vp = vp, .s = size, .e = est, .p = r.provider.label() };
            if (r.dep) ui.row(pos, "{[n]s: <[np]}  {[v]s: <[vp]}  {[s]s: >9}  {[e]s: >8}  {[p]s}", args) else ui.rowAccent(pos, "{[n]s: <[np]}  {[v]s: <[vp]}  {[s]s: >9}  {[e]s: >8}  {[p]s}", args);
        } else {
            const args = .{ .n = r.name, .np = np, .v = r.version, .vp = vp, .s = size, .p = r.provider.label() };
            if (r.dep) ui.row(pos, "{[n]s: <[np]}  {[v]s: <[vp]}  {[s]s: >9}  {[p]s}", args) else ui.rowAccent(pos, "{[n]s: <[np]}  {[v]s: <[vp]}  {[s]s: >9}  {[p]s}", args);
        }
    }
    var tb: [32]u8 = undefined;
    const from = try std.mem.join(ctx.arena, ", ", provs.items);
    const tail = if (total > 0) try ctx.path(", {s}", .{ui.size(&tb, total)}) else "";
    var eb: [16]u8 = undefined;
    const guess = if (verb.len == 0 and total > 0)
        try ctx.path(", download ~{s}", .{eta.format(&eb, eta.guess(total))})
    else
        "";
    if (verb.len > 0) {
        ui.info("{s} {d} package{s}{s} from {s}", .{ verb, ordered.items.len, if (ordered.items.len == 1) "" else "s", tail, from });
    } else {
        ui.info("{d} package{s}{s} from {s}{s}", .{ ordered.items.len, if (ordered.items.len == 1) "" else "s", tail, from, guess });
    }
}

fn addProvider(arena: std.mem.Allocator, list: *std.ArrayList([]const u8), label: []const u8) !void {
    for (list.items) |x| if (std.mem.eql(u8, x, label)) return;
    try list.append(arena, label);
}

fn hasRepo(list: []const repos.Repo, name: []const u8) bool {
    for (list) |r| if (std.mem.eql(u8, r.name, name)) return true;
    return false;
}

fn hasRow(rows: []const Planned, name: []const u8) bool {
    for (rows) |r| if (std.mem.eql(u8, r.name, name)) return true;
    return false;
}

fn plainRows(ctx: *const Ctx, names: []const []const u8, p: provider.Provider, dep: bool) ![]Planned {
    var out: std.ArrayList(Planned) = .empty;
    for (names) |n| try out.append(ctx.arena, .{ .name = n, .version = "", .size = 0, .dep = dep, .provider = p });
    return out.items;
}

fn installCandidates(ctx: *const Ctx, w: *const World, opened: []const repos.Opened) ![]suggest.Candidate {
    var out: std.ArrayList(suggest.Candidate) = .empty;
    var it = w.sync.lines();
    while (it.next()) |line| {
        const p = alpmdb.parseLine(line) orelse continue;
        if (w.local.get(p.name) != null) continue;
        try out.append(ctx.arena, .{ .name = p.name, .source = p.repo, .kind = .repo });
    }
    for (opened) |o| {
        var i: usize = 0;
        while (repos.names(o, &i)) |r| {
            if (w.local.get(r.name) != null) continue;
            try out.append(ctx.arena, .{ .name = r.name, .source = o.repo.name, .kind = .extra });
        }
    }
    if (w.aur) |idx| {
        var ai = idx.lines();
        while (ai.next()) |line| {
            const p = alpmdb.parseLine(line) orelse continue;
            if (w.local.get(p.name) != null) continue;
            try out.append(ctx.arena, .{ .name = p.name, .source = "AUR", .kind = .aur });
        }
    }
    if (flatpak.loadIndex(ctx)) |idx| {
        var fi = idx.lines();
        while (fi.next()) |line| {
            const p = alpmdb.parseLine(line) orelse continue;
            try out.append(ctx.arena, .{ .name = p.name, .source = "Flathub", .kind = .flatpak });
        }
    }
    return out.items;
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
    prep: ?*flatpak.Prepared,
    ids: []const []const u8,
    argv: []const []const u8,
    native: anyerror!flatpak.Native = .fallback,
    report: ?ctxmod.Report = null,
    done: bool = false,

    fn run(self: *Side) void {
        self.native = if (self.prep) |p| p.finish() else flatpak.installNative(self.ctx, self.ids);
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

const Group = struct { repo: []const u8, scores: []const u8, servers: []const []const u8, jobs: std.ArrayList(mirrors.Job) = .empty, ok: bool = false };

fn fetchGroup(ctx: *const Ctx, g: *Group, track: *mirrors.Tracker) void {
    g.ok = mirrors.fetch(ctx.io, std.heap.smp_allocator, g.scores, g.servers, g.jobs.items, track) catch false;
}

fn installChunk(ctx: *const Ctx, p: *tui.Progress, files: []const []const u8) !void {
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-U", "--needed", "--noconfirm" });
    try argv.appendSlice(ctx.arena, files);
    try p.runPacman(argv.items);
}

fn markDeps(ctx: *const Ctx, plan: []const Planned, upto: usize) void {
    var names: std.ArrayList([]const u8) = .empty;
    for (plan[0..@min(upto, plan.len)]) |pkg| if (pkg.dep) names.append(ctx.arena, pkg.name) catch return;
    if (names.items.len == 0) return;
    var argv: std.ArrayList([]const u8) = .empty;
    argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-Q" }) catch return;
    argv.appendSlice(ctx.arena, names.items) catch return;
    const r = ctx.capture(argv.items, null) catch return;
    var present: std.ArrayList([]const u8) = .empty;
    var it = std.mem.tokenizeScalar(u8, r.stdout, '\n');
    while (it.next()) |line| {
        const space = std.mem.findScalar(u8, line, ' ') orelse continue;
        present.append(ctx.arena, line[0..space]) catch return;
    }
    if (present.items.len == 0) return;
    var d: std.ArrayList([]const u8) = .empty;
    d.appendSlice(ctx.arena, &.{ ctx.pacman, "-D", "--asdeps" }) catch return;
    d.appendSlice(ctx.arena, present.items) catch return;
    ctx.runRoot(d.items) catch {};
}

const chunk_min = 8;

const Kept = struct { path: []const u8, dir: []const u8, mark: usize, sig: bool };

pub const Download = struct {
    dir: []const u8,
    paths: [][]const u8,
    marks: []std.atomic.Value(bool),
    groups: std.ArrayList(Group) = .empty,
    dls: std.ArrayList(tui.Dl) = .empty,
    fetched: std.ArrayList([]const u8) = .empty,
    kept: std.ArrayList(Kept) = .empty,
    job_total: usize = 0,
    track: mirrors.Tracker = .{},
    group: Io.Group = .init,
    running: bool = false,

    pub fn plan(ctx: *const Ctx, rows: []const Planned) !?Download {
        if (rows.len == 0) return null;
        var d: Download = .{
            .dir = try ctx.path("{s}/pkg", .{ctx.cache_dir}),
            .paths = try ctx.arena.alloc([]const u8, rows.len),
            .marks = try ctx.arena.alloc(std.atomic.Value(bool), rows.len),
        };
        for (d.marks) |*m| m.* = .init(false);
        d.track = .{ .marks = d.marks };
        for (rows, 0..) |pkg, i| {
            if (pkg.file.len == 0 or std.mem.findScalar(u8, pkg.file, '/') != null) return null;
            const m = pacmanconf.mirror(ctx.io, ctx.arena, ctx.pacman_conf, pkg.repo) orelse return null;
            const cached = try ctx.path("{s}/{s}", .{ m.cache_dir, pkg.file });
            if (Io.Dir.cwd().access(ctx.io, try ctx.path("{s}{s}", .{ cached, if (m.sig_required) ".sig" else "" }), .{})) {
                d.marks[i].store(true, .release);
                d.paths[i] = cached;
                try d.dls.append(ctx.arena, .{ .name = pkg.name, .path = cached, .size = pkg.size });
                continue;
            } else |_| {}
            const g = for (d.groups.items) |*g| {
                if (std.mem.eql(u8, g.repo, pkg.repo)) break g;
            } else blk: {
                try d.groups.append(ctx.arena, .{
                    .repo = pkg.repo,
                    .scores = try ctx.path("{s}/mirrors-{s}", .{ ctx.state_dir, pkg.repo }),
                    .servers = m.servers,
                });
                break :blk &d.groups.items[d.groups.items.len - 1];
            };
            const out = try ctx.path("{s}/{s}", .{ d.dir, pkg.file });
            try g.jobs.append(ctx.arena, .{ .path = pkg.file, .out = out, .sig = m.sig_required, .size = pkg.size, .mark = i });
            try d.dls.append(ctx.arena, .{ .name = pkg.name, .path = out, .size = pkg.size });
            try d.fetched.append(ctx.arena, out);
            try d.kept.append(ctx.arena, .{ .path = out, .dir = m.cache_dir, .mark = i, .sig = m.sig_required });
            d.paths[i] = out;
            if (m.sig_required) {
                const sig = try ctx.path("{s}.sig", .{out});
                try d.fetched.append(ctx.arena, sig);
                try d.kept.append(ctx.arena, .{ .path = sig, .dir = m.cache_dir, .mark = i, .sig = true });
            }
        }
        return d;
    }

    pub fn start(self: *Download, ctx: *const Ctx) !void {
        for (self.groups.items) |g| self.job_total += g.jobs.items.len;
        if (self.job_total == 0) return;
        try Io.Dir.cwd().createDirPath(ctx.io, self.dir);
        if (ctx.dry_run) {
            for (self.groups.items) |g| try ctx.run(try mirrors.argv(ctx.arena, g.servers[0], g.jobs.items));
            return;
        }
        for (self.groups.items) |*g| self.group.async(ctx.io, fetchGroup, .{ ctx, g, &self.track });
        self.running = true;
    }

    pub fn finished(self: *const Download) bool {
        return !self.running or self.track.finished.load(.acquire) == self.groups.items.len;
    }

    pub fn wait(self: *Download, ctx: *const Ctx) bool {
        if (self.running) self.group.await(ctx.io) catch {};
        var ok = true;
        for (self.groups.items) |g| ok = ok and g.ok;
        return ok;
    }

    pub fn copyToCache(self: *const Download, ctx: *const Ctx, which: Which) void {
        var cp: std.ArrayList([]const u8) = .empty;
        var dir: []const u8 = "";
        cp.appendSlice(ctx.arena, &.{ "cp", "-f", "--" }) catch return;
        for (self.kept.items) |k| {
            if (which == .signed and !k.sig) continue;
            if (!ctx.dry_run and !self.marks[k.mark].load(.acquire)) continue;
            cp.append(ctx.arena, k.path) catch return;
            dir = k.dir;
        }
        if (dir.len == 0) return;
        cp.append(ctx.arena, dir) catch return;
        if (ctx.dry_run) {
            ctx.runRoot(cp.items) catch {};
            return;
        }
        const full = ctx.rootArgv(cp.items) catch return;
        _ = ctx.capture(full, null) catch {};
    }
};

pub const Which = enum { signed, all };

fn installFromFiles(ctx: *const Ctx, w: *const World, names: []const []const u8, plan: []const Planned, p: *tui.Progress) !bool {
    if (plan.len == 0) return false;
    for (names) |n| _ = w.sync.get(n) orelse return false;
    var d = try Download.plan(ctx, plan) orelse return false;
    defer for (d.fetched.items) |file| Io.Dir.cwd().deleteFile(ctx.io, file) catch {};
    var deps: std.ArrayList([]const u8) = .empty;
    for (plan) |pkg| if (pkg.dep) try deps.append(ctx.arena, pkg.name);
    try d.start(ctx);
    if (ctx.dry_run) {
        try installChunk(ctx, p, d.paths);
    } else {
        if (d.job_total > 0) {
            p.downloading(d.dls.items, d.job_total);
        } else if (d.dls.items.len > 0) {
            p.downloading(d.dls.items, 0);
            p.downloaded(true);
        }
        var installed: usize = 0;
        var first_target = plan.len;
        for (plan, 0..) |pkg, i| if (!pkg.dep) {
            first_target = i;
            break;
        };
        var announced = d.job_total == 0;
        var attempted: usize = 0;
        var failed = false;
        while (installed < plan.len) {
            var end = installed;
            while (end < plan.len and d.marks[end].load(.acquire)) end += 1;
            const finished = d.finished();
            if (!finished) end = @min(end, first_target);
            if (end > installed and (end == plan.len or end - installed >= chunk_min or finished)) {
                if (!announced and end == plan.len) {
                    p.downloaded(true);
                    announced = true;
                }
                attempted = end;
                installChunk(ctx, p, d.paths[installed..end]) catch |e| {
                    failed = true;
                    if (e != error.CommandFailed) {
                        _ = d.wait(ctx);
                        markDeps(ctx, plan, attempted);
                        return e;
                    }
                    break;
                };
                installed = end;
                continue;
            }
            if (finished) break;
            p.tick();
            Io.sleep(ctx.io, .fromMilliseconds(50), .awake) catch {};
        }
        const ok = d.wait(ctx);
        if (d.job_total > 0 and !announced) p.downloaded(ok and installed == plan.len);
        if (failed or !ok or installed < plan.len) {
            markDeps(ctx, plan, attempted);
            return false;
        }
    }
    if (deps.items.len > 0) {
        var d2: std.ArrayList([]const u8) = .empty;
        try d2.appendSlice(ctx.arena, &.{ ctx.pacman, "-D", "--asdeps" });
        try d2.appendSlice(ctx.arena, deps.items);
        p.label = "";
        p.run(try ctx.rootArgv(d2.items), null) catch {};
    }
    d.copyToCache(ctx, .signed);
    return true;
}

test "download fills the pacman cache from a file mirror" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const io = std.testing.io;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const base = try std.fmt.allocPrint(a, "{s}/.zig-cache/tmp/{s}", .{ try std.process.currentPathAlloc(io, a), tmp.sub_path });
    const repo = try std.fmt.allocPrint(a, "{s}/repo", .{base});
    const pkgcache = try std.fmt.allocPrint(a, "{s}/pkgcache", .{base});
    try Io.Dir.cwd().createDirPath(io, repo);
    try Io.Dir.cwd().createDirPath(io, pkgcache);
    const file = "foo-1.0-1-any.pkg.tar.zst";
    try Io.Dir.cwd().writeFile(io, .{ .sub_path = try std.fmt.allocPrint(a, "{s}/{s}", .{ repo, file }), .data = "payload" });
    const conf = try std.fmt.allocPrint(a, "{s}/pacman.conf", .{base});
    try Io.Dir.cwd().writeFile(io, .{ .sub_path = conf, .data = try std.fmt.allocPrint(a, "[options]\nCacheDir = {s}\n[extra]\nSigLevel = PackageNever\nServer = file://{s}\n", .{ pkgcache, repo }) });
    var ctx: Ctx = undefined;
    ctx.io = io;
    ctx.arena = a;
    ctx.gpa = std.testing.allocator;
    ctx.dry_run = false;
    ctx.verbose = false;
    ctx.sudo = null;
    ctx.pacman_conf = conf;
    ctx.cache_dir = try std.fmt.allocPrint(a, "{s}/cache", .{base});
    ctx.state_dir = base;
    const plan = [_]Planned{.{ .name = "foo", .version = "1.0-1", .size = 7, .repo = "extra", .file = file, .dep = false }};
    var d = (try Download.plan(&ctx, &plan)).?;
    try std.testing.expectEqual(@as(usize, 1), d.dls.items.len);
    try d.start(&ctx);
    try std.testing.expectEqual(@as(usize, 1), d.job_total);
    while (!d.finished()) Io.sleep(io, .fromMilliseconds(10), .awake) catch {};
    try std.testing.expect(d.wait(&ctx));
    d.copyToCache(&ctx, .all);
    const copied = try std.fmt.allocPrint(a, "{s}/{s}", .{ pkgcache, file });
    try std.testing.expectEqualStrings("payload", try Io.Dir.cwd().readFileAlloc(io, copied, a, .limited(64)));
    var again = (try Download.plan(&ctx, &plan)).?;
    try again.start(&ctx);
    try std.testing.expectEqual(@as(usize, 0), again.job_total);
    try std.testing.expectEqualStrings(copied, again.paths[0]);
}

fn looksLikeFile(ctx: *const Ctx, a: []const u8) bool {
    const pathy = std.mem.findScalar(u8, a, '/') != null or
        std.ascii.endsWithIgnoreCase(a, ".deb") or
        std.ascii.endsWithIgnoreCase(a, ".rpm") or
        std.ascii.endsWithIgnoreCase(a, ".appimage") or
        std.mem.find(u8, a, ".pkg.tar") != null;
    if (!pathy) return false;
    Io.Dir.cwd().access(ctx.io, a, .{}) catch return false;
    return true;
}
