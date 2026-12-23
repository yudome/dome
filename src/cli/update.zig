const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const World = @import("world.zig").World;
const Sources = @import("world.zig").Sources;
const alpmdb = @import("../core/alpmdb.zig");
const aur = @import("../core/aur.zig");
const vercmp = @import("../core/vercmp.zig").vercmp;
const flatpak = @import("../core/flatpak.zig");
const install = @import("install.zig");
const ui = @import("../ui/mod.zig");
const tui = @import("../tui/mod.zig");
const repocli = @import("repo.zig");

pub const Upgrade = struct { name: []const u8, from: []const u8, to: []const u8, source: []const u8 };

pub const Pending = struct { ups: []Upgrade, n_repo: usize, targets: []aur.Pkg };

const Opts = struct {
    repo: bool = true,
    flatpak: bool = true,
    aur: bool = false,
    only: bool = false,
    check: bool = false,
    skip_review: bool = false,
    unknown: ?[]const u8 = null,

    fn restrict(o: *Opts, repo: bool) void {
        if (!o.only) {
            o.repo = false;
            o.flatpak = false;
            o.only = true;
        }
        if (repo) o.repo = true else o.flatpak = true;
    }
};

fn parse(args: []const []const u8) Opts {
    var o: Opts = .{};
    for (args) |a| {
        if (std.mem.eql(u8, a, "--check") or std.mem.eql(u8, a, "-c")) {
            o.check = true;
        } else if (std.mem.eql(u8, a, "--skip-review")) {
            o.skip_review = true;
        } else if (std.meta.stringToEnum(enum { @"--repo", @"--aur", @"--flatpak" }, a)) |which| {
            switch (which) {
                .@"--repo" => o.restrict(true),
                .@"--flatpak" => o.restrict(false),
                .@"--aur" => o.aur = true,
            }
        } else if (o.unknown == null) o.unknown = a;
    }
    return o;
}

fn plural(n: usize) []const u8 {
    return if (n == 1) "" else "s";
}

pub fn pending(ctx: *const Ctx, w: *World, want: Sources) !Pending {
    var ups: std.ArrayList(Upgrade) = .empty;
    var targets: std.ArrayList(aur.Pkg) = .empty;
    if (want.repo) try repoUpgrades(w, &ups);
    const n_repo = ups.items.len;
    if (want.aur) try aurUpgrades(ctx, w, &ups, &targets);
    return .{ .ups = ups.items, .n_repo = n_repo, .targets = targets.items };
}

pub fn only(ctx: *const Ctx, names: []const []const u8) !void {
    var want: Sources = .{};
    if (ctx.env.get("MALTA_NO_FLATPAK") != null or !flatpak.available(ctx)) want.flatpak = false;
    var w = try World.load(ctx);
    const syncing = try startSync(ctx);
    defer if (syncing) |s| {
        _ = s.finish();
    };
    var none: [0]Job = .{};
    try syncUp(ctx, &w, &none);
    const p = try pending(ctx, &w, want);
    const items = try toItems(ctx, p.ups);
    for (items) |*it| it.on = for (names) |n| {
        if (std.mem.eql(u8, n, it.label)) break true;
    } else false;
    const skipped = try apply(ctx, &w, want, p, items, false);
    if (syncing) |s| _ = s.finish();
    if (ctx.dry_run) return;
    if (skipped > 0) ui.success("done, {d} update{s} skipped", .{ skipped, plural(skipped) }) else ui.success("system is up to date", .{});
}

pub fn toItems(ctx: *const Ctx, ups: []const Upgrade) ![]tui.Item {
    const items = try ctx.arena.alloc(tui.Item, ups.len);
    for (ups, items) |u, *it| it.* = .{
        .label = u.name,
        .tag = u.source,
        .detail = try std.fmt.allocPrint(ctx.arena, "{s} -> {s}", .{ u.from, u.to }),
        .on = true,
    };
    return items;
}

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    var o = parse(args);
    if (o.unknown) |a| {
        ui.err("unknown option for update: {s}", .{a});
        return error.BadArgs;
    }
    if (ctx.env.get("MALTA_NO_FLATPAK") != null or !flatpak.available(ctx)) o.flatpak = false;

    var w = try World.loadInstant(ctx);
    if (o.check) return check(ctx, &w, o);
    defer {
        if (!ctx.dry_run and (o.aur or !o.only)) aur.refreshInBackground(ctx);
    }

    const want: Sources = .{ .repo = o.repo, .aur = o.aur or !o.only };
    const foreign: []const []const u8 = if (want.aur) try foreignNames(ctx, &w) else &.{};

    const cached = try cachedPending(&w, want);
    const cached_fp: []const flatpak.App = if (o.flatpak) flatpak.pendingUpdates(ctx) else &.{};
    if (cached.ups.len + cached_fp.len > 0) listUpdates(ctx, cached, cached_fp, true);

    const syncing: ?*repocli.Sync = if (o.repo) try startSync(ctx) else null;
    defer if (syncing) |s| {
        _ = s.finish();
    };

    var scans: [2]Job = .{
        .{ .arena = .init(ctx.gpa), .ctx = ctx.*, .kind = .flatpak },
        .{ .arena = .init(ctx.gpa), .ctx = ctx.*, .kind = .aur, .foreign = foreign },
    };
    defer for (&scans) |*j| j.arena.deinit();
    for (&scans) |*j| j.ctx.arena = j.arena.allocator();
    if (o.flatpak) scans[0].start();
    if (foreign.len > 0) scans[1].start();

    if (o.repo) {
        try syncUp(ctx, &w, &scans);
    } else {
        try joinScans(&scans);
        try w.reloadLocal();
    }

    const found = try listStep(ctx, &w, want, &scans, foreign);
    const p = found.pending;
    if (p.ups.len == 0 and found.flatpak.len == 0 and !(ctx.dry_run and o.flatpak)) {
        if (syncing) |s| _ = s.finish();
        return ui.success("everything is up to date", .{});
    }
    if (cached.ups.len + cached_fp.len == 0) {
        listUpdates(ctx, p, found.flatpak, true);
    } else announceNew(ctx, cached, cached_fp, p, found.flatpak);

    const build_aur = askAur(ctx, o, p);
    var applied: usize = 0;
    if (o.repo and p.n_repo > 0) {
        try upgradeStep(ctx, &w, &.{});
        applied += p.n_repo;
    }
    if (o.flatpak) {
        try flatpakPhase(ctx);
        applied += found.flatpak.len;
    }
    if (build_aur) {
        try aurPhase(ctx, &w, p.targets, o.skip_review);
        applied += p.targets.len;
    }
    if (syncing) |s| _ = s.finish();
    if (ctx.dry_run) return;
    if (applied > 0) return ui.success("{d} update{s} applied", .{ applied, plural(applied) });
    if (p.targets.len > 0) return ui.success("nothing updated, {d} AUR update{s} left (mt update --aur)", .{ p.targets.len, plural(p.targets.len) });
    ui.success("nothing updated", .{});
}

fn startSync(ctx: *const Ctx) !?*repocli.Sync {
    if (tui.screenAvailable(ctx)) try ctx.cacheSudo();
    if (ctx.dry_run) return null;
    return repocli.Sync.startBackground(ctx) catch null;
}

fn syncUp(ctx: *const Ctx, w: *World, scans: []Job) !void {
    try syncStep(ctx, scans);
    try joinScans(scans);
    try w.reloadSync();
    try w.reloadLocal();
}

fn syncStep(ctx: *const Ctx, scans: []Job) !void {
    if (!tui.screenAvailable(ctx)) ui.info("syncing repos", .{});
    ui.startCapture();
    var up = tui.Progress.begin(ctx, "syncing repos", 0);
    up.runPacman(&.{ ctx.pacman, "-Sy" }) catch |e| {
        if (e == error.CommandFailed) up.fail();
        ui.endCapture();
        joinScans(scans) catch {};
        return e;
    };
    if (up.live) {
        up.total = 1;
        for (scans) |*j| up.total += @intFromBool(j.started);
        up.done = 1;
        up.tick();
        while (up.done < up.total) {
            up.tick();
            std.Io.sleep(ctx.io, .fromMilliseconds(50), .awake) catch {};
            up.done = 1;
            for (scans) |*j| up.done += @intFromBool(j.started and j.done.load(.acquire));
        }
        up.tick();
    }
    up.end();
    ui.endCapture();
}

fn joinScans(scans: []Job) !void {
    var err: ?anyerror = null;
    for (scans) |*j| j.join() catch |e| {
        err = err orelse e;
    };
    if (err) |e| return e;
}

const Listed = struct { pending: Pending, flatpak: []const flatpak.App };

fn listStep(ctx: *const Ctx, w: *World, want: Sources, scans: []Job, foreign: []const []const u8) !Listed {
    var ups: std.ArrayList(Upgrade) = .empty;
    var targets: std.ArrayList(aur.Pkg) = .empty;
    if (want.repo) try repoUpgrades(w, &ups);
    const n_repo = ups.items.len;
    if (foreign.len > 0) {
        if (scans[1].failed) ui.warn("couldn't reach the AUR, skipping AUR updates", .{}) else try aurAppend(ctx, w, scans[1].found, &ups, &targets);
    }
    return .{ .pending = .{ .ups = ups.items, .n_repo = n_repo, .targets = targets.items }, .flatpak = scans[0].fp };
}

fn cachedPending(w: *World, want: Sources) !Pending {
    var ups: std.ArrayList(Upgrade) = .empty;
    if (want.repo) try repoUpgrades(w, &ups);
    const n_repo = ups.items.len;
    if (want.aur) try aurCached(w, &ups);
    return .{ .ups = ups.items, .n_repo = n_repo, .targets = &.{} };
}

fn aurCached(w: *World, ups: *std.ArrayList(Upgrade)) !void {
    const idx = w.aur orelse return;
    var it = w.local.lines();
    while (it.next()) |line| {
        const p = alpmdb.parseLine(line) orelse continue;
        if (w.sync.get(p.name) != null) continue;
        if (w.origins.get(p.name)) |e| if (e.source != .aur) continue;
        const a = idx.get(p.name) orelse continue;
        if (vercmp(a.version, p.version) <= 0) continue;
        try ups.append(w.ctx.arena, .{ .name = p.name, .from = p.version, .to = a.version, .source = "aur" });
    }
}

fn announceNew(ctx: *const Ctx, before: Pending, before_fp: []const flatpak.App, after: Pending, after_fp: []const flatpak.App) void {
    var ups: std.ArrayList(Upgrade) = .empty;
    for (after.ups) |u| {
        var seen = false;
        for (before.ups) |b| if (std.mem.eql(u8, u.name, b.name) and std.mem.eql(u8, u.source, b.source) and std.mem.eql(u8, u.to, b.to)) {
            seen = true;
            break;
        };
        if (!seen) ups.append(ctx.arena, u) catch return;
    }
    var fp: std.ArrayList(flatpak.App) = .empty;
    for (after_fp) |a| {
        var seen = false;
        for (before_fp) |b| if (std.mem.eql(u8, a.id, b.id)) {
            seen = true;
            break;
        };
        if (!seen) fp.append(ctx.arena, a) catch return;
    }
    const n = ups.items.len + fp.items.len;
    if (n == 0) return;
    ui.info("{d} more after sync", .{n});
    listUpdates(ctx, .{ .ups = ups.items, .n_repo = ups.items.len, .targets = &.{} }, fp.items, false);
}

fn askAur(ctx: *const Ctx, o: Opts, p: Pending) bool {
    var build = o.aur;
    if (!build and !o.only and p.targets.len > 0) build = if (ctx.yes)
        true
    else if (ui.stdinIsInteractive())
        ctx.confirm("Update {d} AUR package{s}?", .{ p.targets.len, plural(p.targets.len) }, true)
    else
        false;
    if (!build and p.targets.len > 0) ui.dim("{d} AUR update{s} skipped (mt update --aur)", .{ p.targets.len, plural(p.targets.len) });
    return build;
}

fn upgradeStep(ctx: *const Ctx, w: *World, held: []const []const u8) !void {
    var up = tui.Progress.begin(ctx, "updating packages", 0);
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-Su", "--noconfirm" });
    if (held.len > 0) try argv.appendSlice(ctx.arena, &.{ "--ignore", try std.mem.join(ctx.arena, ",", held) });
    prefetch(ctx, &up, held);
    up.runPacman(argv.items) catch |e| {
        if (e == error.CommandFailed) up.fail();
        return e;
    };
    up.end();
    try w.reloadLocal();
}

fn prefetch(ctx: *const Ctx, up: *tui.Progress, held: []const []const u8) void {
    if (!up.live) return;
    var argv: std.ArrayList([]const u8) = .empty;
    argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-Sup", "--noconfirm", "--print-format", "%n %v %s %r %f" }) catch return;
    if (held.len > 0) argv.appendSlice(ctx.arena, &.{ "--ignore", std.mem.join(ctx.arena, ",", held) catch return }) catch return;
    const rows = install.resolve(ctx, argv.items, &.{}) catch return;
    const got = install.Download.plan(ctx, rows) catch return;
    var d = got orelse return;
    defer for (d.fetched.items) |file| std.Io.Dir.cwd().deleteFile(ctx.io, file) catch {};
    d.start(ctx) catch return;
    if (d.job_total > 0) {
        up.downloading(d.dls.items, d.job_total);
    } else {
        up.downloading(d.dls.items, 0);
        up.downloaded(true);
    }
    while (!d.finished()) {
        up.tick();
        std.Io.sleep(ctx.io, .fromMilliseconds(50), .awake) catch {};
    }
    const ok = d.wait(ctx);
    if (d.job_total > 0) up.downloaded(ok);
    if (d.kept.items.len > 0) up.note("caching packages", .{});
    d.copyToCache(ctx, .all);
}

fn listUpdates(ctx: *const Ctx, p: Pending, fp: []const flatpak.App, show_total: bool) void {
    var out = Out.init(ctx.arena);
    renderUpdates(&out, p.ups, fp, ui.termWidth(), show_total);
    out.flush();
}

fn check(ctx: *const Ctx, w: *World, o: Opts) !void {
    const p = try cachedPending(w, .{ .repo = o.repo, .aur = o.aur });
    const fp: []const flatpak.App = if (o.flatpak) flatpak.pendingUpdates(ctx) else &.{};
    defer if (!ctx.dry_run and o.aur) aur.refreshInBackground(ctx);
    if (p.ups.len + fp.len == 0) return ui.success("everything is up to date (as of your last sync)", .{});
    listUpdates(ctx, p, fp, true);
    if (!o.aur and !o.only) ui.dim("    AUR updates are checked only with --aur", .{});
    ui.dim("    run: mt update", .{});
}

fn groupOf(source: []const u8) []const u8 {
    return if (std.mem.eql(u8, source, "aur")) "aur" else "pacman";
}

fn pad(out: *Out, n: usize) void {
    for (0..n) |_| out.print(" ", .{});
}

fn heading(out: *Out, name: []const u8, n: usize) void {
    var count: [32]u8 = undefined;
    out.print("\n  ", .{});
    out.styled(ui.sourceStyle(name), name);
    out.print(" ", .{});
    out.styled(.dim, std.fmt.bufPrint(&count, "{d}", .{n}) catch "");
    out.print("\n", .{});
}

const group_max = 18;

fn upgradeRow(out: *Out, name: []const u8, from: []const u8, to: []const u8, namew: usize, ow: usize, nw: usize) void {
    out.print("  ", .{});
    if (name.len > namew) {
        if (namew > 0) out.print("{s}…", .{name[0 .. namew - 1]});
    } else {
        out.print("{s}", .{name});
        pad(out, namew - name.len);
    }
    const left = from.len > ow;
    const old = if (left) from[0 .. ow - 1] else from;
    pad(out, ow - old.len - @intFromBool(left));
    out.print("{s}", .{old});
    if (left) out.print("…", .{});
    out.print("  →  ", .{});
    const right = to.len > nw;
    const new = if (right) to[0 .. nw - 1] else to;
    out.styled(.green, new);
    if (right) out.print("…", .{});
    pad(out, nw - new.len - @intFromBool(right));
    out.print("\n", .{});
}

fn renderUpdates(out: *Out, ups: []const Upgrade, fpk: []const flatpak.App, width: usize, show_total: bool) void {
    var n_pacman: usize = 0;
    var n_aur: usize = 0;
    var ow: usize = 0;
    var nw: usize = 0;
    for (ups) |u| {
        if (std.mem.eql(u8, groupOf(u.source), "pacman")) n_pacman += 1 else n_aur += 1;
        ow = @max(ow, u.from.len);
        nw = @max(nw, u.to.len);
    }
    ow = @min(ow, group_max);
    nw = @min(nw, group_max);
    while (ow + nw > width -| 8 and (ow > 1 or nw > 1)) {
        if (ow >= nw and ow > 1) ow -= 1 else if (nw > 1) nw -= 1 else ow -= 1;
    }
    const namew = width -| (2 + 5 + ow + nw);

    const total = ups.len + fpk.len;
    var head: [64]u8 = undefined;
    if (show_total) {
        out.print("  ", .{});
        out.styled(.bold, std.fmt.bufPrint(&head, "{d} update{s}", .{ total, plural(total) }) catch "");
        out.print("\n", .{});
    }
    if (n_pacman > 0) {
        heading(out, "pacman", n_pacman);
        for (ups) |u| if (std.mem.eql(u8, groupOf(u.source), "pacman")) upgradeRow(out, u.name, u.from, u.to, namew, ow, nw);
    }
    if (n_aur > 0) {
        heading(out, "aur", n_aur);
        for (ups) |u| if (std.mem.eql(u8, groupOf(u.source), "aur")) upgradeRow(out, u.name, u.from, u.to, namew, ow, nw);
    }
    if (fpk.len > 0) {
        heading(out, "flatpak", fpk.len);
        for (fpk) |a| out.print("  {s}\n", .{a.id});
    }
}

fn flatpakPhase(ctx: *const Ctx) !void {
    var p = tui.Progress.begin(ctx, "updating Flatpak apps", 0);
    p.runQuiet(&.{ "flatpak", "update", "-y", "--noninteractive" }) catch |e| {
        if (e == error.CommandFailed) p.fail();
        return e;
    };
    p.end();
    if (!ctx.dry_run) {
        flatpak.clearPending(ctx);
        flatpak.gcIfNeeded(ctx);
    }
}

fn aurPhase(ctx: *const Ctx, w: *World, chosen: []const aur.Pkg, skip_review: bool) !void {
    if (chosen.len == 0) return;
    try aur.buildAll(ctx, w, try aur.resolve(ctx, w, chosen), skip_review);
    try w.reloadLocal();
}

fn apply(ctx: *const Ctx, w: *World, want: Sources, p: Pending, items: []const tui.Item, skip_review: bool) !usize {
    const n_repo = p.n_repo;
    var skipped: usize = 0;
    for (items) |it| skipped += @intFromBool(!it.on);

    var held: std.ArrayList([]const u8) = .empty;
    for (items[0..n_repo]) |it| if (!it.on) try held.append(ctx.arena, it.label);
    if (want.repo and held.items.len < n_repo) {
        if (tui.screenAvailable(ctx)) try ctx.cacheSudo();
        try upgradeStep(ctx, w, held.items);
    }

    if (want.flatpak) try flatpakPhase(ctx);

    var chosen: std.ArrayList(aur.Pkg) = .empty;
    for (items[n_repo..], p.targets) |it, t| if (it.on) try chosen.append(ctx.arena, t);
    try aurPhase(ctx, w, chosen.items, skip_review);

    return skipped;
}

fn repoUpgrades(w: *World, ups: *std.ArrayList(Upgrade)) !void {
    var it = w.local.lines();
    while (it.next()) |line| {
        const p = alpmdb.parseLine(line) orelse continue;
        const s = w.sync.get(p.name) orelse continue;
        if (vercmp(s.version, p.version) > 0) try ups.append(w.ctx.arena, .{ .name = p.name, .from = p.version, .to = s.version, .source = s.repo });
    }
}

fn foreignNames(ctx: *const Ctx, w: *World) ![]const []const u8 {
    var foreign: std.ArrayList([]const u8) = .empty;
    var it = w.local.lines();
    while (it.next()) |line| {
        const p = alpmdb.parseLine(line) orelse continue;
        if (w.sync.get(p.name) != null) continue;
        if (w.origins.get(p.name)) |e| if (e.source != .aur) continue;
        try foreign.append(ctx.arena, p.name);
    }
    return foreign.items;
}

fn aurAppend(ctx: *const Ctx, w: *World, found: []const aur.Pkg, ups: *std.ArrayList(Upgrade), targets: *std.ArrayList(aur.Pkg)) !void {
    for (found) |a| {
        const l = w.local.get(a.Name) orelse continue;
        if (vercmp(a.Version, l.version) <= 0) continue;
        try ups.append(ctx.arena, .{ .name = a.Name, .from = l.version, .to = a.Version, .source = "aur" });
        try targets.append(ctx.arena, a);
    }
}

fn aurUpgrades(ctx: *const Ctx, w: *World, ups: *std.ArrayList(Upgrade), targets: *std.ArrayList(aur.Pkg)) !void {
    const foreign = try foreignNames(ctx, w);
    if (foreign.len == 0) return;
    const found = aur.info(ctx, foreign) catch {
        ui.warn("couldn't reach the AUR, skipping AUR updates", .{});
        return;
    };
    try aurAppend(ctx, w, found, ups, targets);
}

const Kind = enum { flatpak, aur };

const Job = struct {
    arena: std.heap.ArenaAllocator,
    ctx: Ctx,
    kind: Kind,
    foreign: []const []const u8 = &.{},
    thread: ?std.Thread = null,
    started: bool = false,
    done: std.atomic.Value(bool) = .init(false),
    err: ?anyerror = null,
    failed: bool = false,
    fp: []const flatpak.App = &.{},
    found: []const aur.Pkg = &.{},

    fn start(self: *Job) void {
        self.started = true;
        self.thread = std.Thread.spawn(.{}, Job.work, .{self}) catch null;
        if (self.thread == null) self.work();
    }

    fn work(self: *Job) void {
        defer self.done.store(true, .release);
        switch (self.kind) {
            .flatpak => self.fp = flatpak.updates(&self.ctx) catch |e| {
                self.err = e;
                return;
            },
            .aur => self.found = aur.info(&self.ctx, self.foreign) catch {
                self.failed = true;
                return;
            },
        }
    }

    fn join(self: *Job) !void {
        if (self.thread) |t| {
            t.join();
            self.thread = null;
        }
        if (self.err) |e| return e;
    }
};

test "update options" {
    const d = parse(&.{});
    try std.testing.expect(d.repo and d.flatpak and !d.aur and !d.check and !d.only and d.unknown == null);
    const a = parse(&.{"--aur"});
    try std.testing.expect(a.repo and a.flatpak and a.aur and !a.only);
    const r = parse(&.{"--repo"});
    try std.testing.expect(r.repo and !r.flatpak and !r.aur and r.only);
    const f = parse(&.{"--flatpak"});
    try std.testing.expect(!f.repo and f.flatpak and !f.aur and f.only);
    const rf = parse(&.{ "--repo", "--flatpak" });
    try std.testing.expect(rf.repo and rf.flatpak and !rf.aur and rf.only);
}

fn columns(s: []const u8) usize {
    var n: usize = 0;
    var i: usize = 0;
    while (i < s.len) : (n += 1) {
        i += 1;
        while (i < s.len and (s[i] & 0xc0) == 0x80) i += 1;
    }
    return n;
}

test "renderUpdates groups, columns and width" {
    const width = 60;
    var out: Out = .{ .gpa = std.testing.allocator, .colorize = false };
    defer out.buf.deinit(std.testing.allocator);
    const long = "a-package-name-that-is-far-too-long-to-fit";
    renderUpdates(&out, &.{
        .{ .name = "vim", .from = "9.0-1", .to = "9.1-1", .source = "extra" },
        .{ .name = long, .from = "1:1.0-1", .to = "1:1.0-2", .source = "core" },
        .{ .name = "paru-bin", .from = "2.0.3", .to = "2.0.4", .source = "aur" },
    }, &.{ .{ .id = "org.gimp.GIMP" }, .{ .id = "com.spotify.Client" } }, width, true);
    var it = std.mem.splitScalar(u8, out.buf.items, '\n');
    try std.testing.expectEqualStrings("  5 updates", it.next().?);
    try std.testing.expectEqualStrings("", it.next().?);
    try std.testing.expectEqualStrings("  pacman 2", it.next().?);
    var arrow: ?usize = null;
    var rows: usize = 0;
    while (it.next()) |line| {
        if (std.mem.find(u8, line, "→")) |at| {
            const col = columns(line[0..at]);
            if (arrow) |a| try std.testing.expectEqual(a, col) else arrow = col;
            try std.testing.expectEqual(width, columns(line));
            rows += 1;
        }
    }
    try std.testing.expectEqual(@as(usize, 3), rows);
    const namew = width - 2 - 5 - 7 - 7;
    try std.testing.expect(std.mem.find(u8, out.buf.items, long[0 .. namew - 1]) != null);
    try std.testing.expect(std.mem.find(u8, out.buf.items, "a-package-name-that-is-far-too-long-to-fit") == null);
    try std.testing.expect(std.mem.find(u8, out.buf.items, "1:1.0-1  →  1:1.0-2") != null);
    try std.testing.expect(std.mem.find(u8, out.buf.items, "  aur 1\n  paru-bin") != null);
    try std.testing.expect(std.mem.find(u8, out.buf.items, "  flatpak 2\n  org.gimp.GIMP\n  com.spotify.Client\n") != null);
}

test "renderUpdates bolds the total and skips empty groups" {
    var out: Out = .{ .gpa = std.testing.allocator, .colorize = true };
    defer out.buf.deinit(std.testing.allocator);
    renderUpdates(&out, &.{}, &.{}, 80, true);
    try std.testing.expectEqualStrings("  \x1b[1m0 updates\x1b[0m\n", out.buf.items);
}

test "renderUpdates can omit the total line" {
    var out: Out = .{ .gpa = std.testing.allocator, .colorize = false };
    defer out.buf.deinit(std.testing.allocator);
    renderUpdates(&out, &.{.{ .name = "vim", .from = "9.0-1", .to = "9.1-1", .source = "extra" }}, &.{}, 80, false);
    try std.testing.expect(std.mem.find(u8, out.buf.items, "update") == null);
    try std.testing.expect(std.mem.find(u8, out.buf.items, "\n  pacman 1\n  vim") != null);
}
