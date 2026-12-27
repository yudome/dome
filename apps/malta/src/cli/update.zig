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

pub const Pending = struct {
    ups: []Upgrade = &.{},
    n_repo: usize = 0,
    targets: []aur.Pkg = &.{},
    fp: []const flatpak.App = &.{},
};

pub const Applied = struct {
    repo: usize = 0,
    flatpak: usize = 0,
    aur: usize = 0,
    skipped_repo: usize = 0,
    skipped_flatpak: usize = 0,
    skipped_aur: usize = 0,
};

const Opts = struct {
    sel: Sources = .{},
    with_aur: bool = false,
    check: bool = false,
    skip_review: bool = false,
    names: []const []const u8 = &.{},
    bad: ?[]const u8 = null,
};

fn parse(arena: std.mem.Allocator, args: []const []const u8) !Opts {
    var o: Opts = .{};
    var names: std.ArrayList([]const u8) = .empty;
    for (args) |a| {
        if (std.mem.eql(u8, a, "--check") or std.mem.eql(u8, a, "-c")) {
            o.check = true;
        } else if (std.mem.eql(u8, a, "--skip-review")) {
            o.skip_review = true;
        } else if (std.mem.eql(u8, a, "--with-aur")) {
            o.with_aur = true;
        } else if (o.sel.parse(a)) {} else if (a.len > 0 and a[0] == '-') {
            if (o.bad == null) o.bad = a;
        } else {
            try names.append(arena, a);
        }
    }
    o.names = names.items;
    return o;
}

fn baseWant(o: Opts, for_check: bool) Sources {
    if (o.sel.only) {
        var w = o.sel;
        if (o.with_aur) w.aur = true;
        return w;
    }
    return .{
        .repo = true,
        .flatpak = true,
        .aur = o.with_aur or (!for_check and o.names.len > 0),
    };
}

fn flatpakOn(ctx: *const Ctx) bool {
    return ctx.env.get("MALTA_NO_FLATPAK") == null and flatpak.available(ctx);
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
    const fp: []const flatpak.App = if (want.flatpak and flatpakOn(ctx))
        flatpak.updates(ctx) catch &.{}
    else
        &.{};
    return .{ .ups = ups.items, .n_repo = n_repo, .targets = targets.items, .fp = fp };
}

pub fn only(ctx: *const Ctx, names: []const []const u8) !void {
    const want: Sources = .{
        .repo = true,
        .aur = true,
        .flatpak = flatpakOn(ctx),
    };
    var w = try World.load(ctx);
    const syncing = try startSync(ctx);
    defer if (syncing) |s| {
        _ = s.finish();
    };
    var none: [0]Job = .{};
    try syncUp(ctx, &w, &none);
    const p = try pending(ctx, &w, want);
    if (p.ups.len == 0 and p.fp.len == 0) {
        if (syncing) |s| _ = s.finish();
        if (ctx.dry_run) return;
        return ui.success("everything is up to date", .{});
    }
    const items = try toItems(ctx, p);
    try selectNames(ctx, items, names);
    var applied: Applied = .{};
    const result = apply(ctx, &w, p, items, want, false, names.len > 0, &applied);
    if (syncing) |s| _ = s.finish();
    result catch |e| {
        if (!ctx.dry_run) report(ctx, applied);
        return e;
    };
    if (ctx.dry_run) return;
    report(ctx, applied);
}

pub fn toItems(ctx: *const Ctx, p: Pending) ![]tui.Item {
    const items = try ctx.arena.alloc(tui.Item, p.ups.len + p.fp.len);
    for (p.ups, items[0..p.ups.len]) |u, *it| it.* = .{
        .label = u.name,
        .tag = u.source,
        .detail = try std.fmt.allocPrint(ctx.arena, "{s} -> {s}", .{ u.from, u.to }),
        .on = true,
    };
    for (p.fp, items[p.ups.len..]) |a, *it| it.* = .{
        .label = a.id,
        .tag = "flatpak",
        .detail = "",
        .on = true,
    };
    return items;
}

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    const o = try parse(ctx.arena, args);
    if (o.bad) |a| {
        ui.err("unknown option for update: {s}", .{a});
        return error.BadArgs;
    }
    if (o.check) {
        if (o.names.len > 0) {
            ui.err("update --check takes no package names", .{});
            return error.BadArgs;
        }
        var want = baseWant(o, true);
        if (!flatpakOn(ctx)) want.flatpak = false;
        return check(ctx, o, want);
    }
    var want = baseWant(o, false);
    if (!o.sel.only and !o.with_aur and o.names.len == 0) want.aur = true;
    if (!flatpakOn(ctx)) want.flatpak = false;
    const ask_aur = !o.sel.only and !o.with_aur and o.names.len == 0;

    var w = try World.loadInstant(ctx);
    try w.reloadLocal();
    const refresh: ?*AurRefresh = if (want.aur and !ctx.dry_run) AurRefresh.start(ctx) else null;
    defer if (refresh) |j| {
        _ = j.join();
    };

    const foreign: []const []const u8 = if (want.aur) try foreignNames(ctx, &w) else &.{};
    const syncing: ?*repocli.Sync = if (want.repo) try startSync(ctx) else null;
    defer if (syncing) |s| {
        _ = s.finish();
    };

    var scans: [2]Job = .{
        .{ .arena = .init(ctx.gpa), .ctx = ctx.*, .kind = .flatpak },
        .{ .arena = .init(ctx.gpa), .ctx = ctx.*, .kind = .aur, .foreign = foreign },
    };
    defer for (&scans) |*j| j.arena.deinit();
    for (&scans) |*j| j.ctx.arena = j.arena.allocator();
    if (want.flatpak) scans[0].start();
    if (foreign.len > 0) scans[1].start();

    if (want.repo) {
        try syncUp(ctx, &w, &scans);
    } else {
        try joinScans(&scans);
        try w.reloadLocal();
    }
    if (refresh) |j| {
        if (j.join()) w.aur = aur.loadIndex(ctx);
    }

    const p = try listStep(ctx, &w, want, &scans, foreign);
    if (p.ups.len == 0 and p.fp.len == 0 and !(ctx.dry_run and want.flatpak)) {
        if (syncing) |s| _ = s.finish();
        return ui.success("everything is up to date", .{});
    }
    listUpdates(ctx, p, true);

    const items = try toItems(ctx, p);
    if (o.names.len > 0) {
        try selectNames(ctx, items, o.names);
    } else if (ask_aur and p.targets.len > 0) {
        if (!askAur(ctx, p.targets.len)) {
            for (items[p.n_repo .. p.n_repo + p.targets.len]) |*it| it.on = false;
        }
    }

    var applied: Applied = .{};
    const result = apply(ctx, &w, p, items, want, o.skip_review, o.names.len == 0, &applied);
    if (syncing) |s| _ = s.finish();
    result catch |e| {
        if (!ctx.dry_run) report(ctx, applied);
        return e;
    };
    if (ctx.dry_run) return;
    report(ctx, applied);
}

const AurRefresh = struct {
    arena: std.heap.ArenaAllocator,
    ctx: Ctx,
    thread: ?std.Thread = null,
    failed: bool = false,
    joined: bool = false,

    fn start(ctx: *const Ctx) ?*AurRefresh {
        const self = ctx.arena.create(AurRefresh) catch return null;
        self.* = .{ .arena = .init(ctx.gpa), .ctx = ctx.* };
        self.ctx.arena = self.arena.allocator();
        self.thread = std.Thread.spawn(.{}, AurRefresh.work, .{self}) catch {
            self.arena.deinit();
            return null;
        };
        return self;
    }

    fn work(self: *AurRefresh) void {
        aur.refreshIndex(&self.ctx) catch {
            self.failed = true;
        };
    }

    fn join(self: *AurRefresh) bool {
        if (!self.joined) {
            self.joined = true;
            if (self.thread) |t| t.join();
            self.thread = null;
            self.arena.deinit();
        }
        return !self.failed;
    }
};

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

fn listStep(ctx: *const Ctx, w: *World, want: Sources, scans: []Job, foreign: []const []const u8) !Pending {
    var ups: std.ArrayList(Upgrade) = .empty;
    var targets: std.ArrayList(aur.Pkg) = .empty;
    if (want.repo) try repoUpgrades(w, &ups);
    const n_repo = ups.items.len;
    if (foreign.len > 0) {
        if (scans[1].failed) ui.warn("couldn't reach the AUR, skipping AUR updates", .{}) else try aurAppend(ctx, w, scans[1].found, &ups, &targets);
    }
    return .{ .ups = ups.items, .n_repo = n_repo, .targets = targets.items, .fp = scans[0].fp };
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

fn selectNames(ctx: *const Ctx, items: []tui.Item, names: []const []const u8) !void {
    const found = try ctx.arena.alloc(bool, names.len);
    @memset(found, false);
    for (items) |*it| {
        it.on = false;
        for (names, 0..) |n, i| {
            if (std.mem.eql(u8, n, it.label)) {
                it.on = true;
                found[i] = true;
            }
        }
    }
    for (names, found) |n, f| if (!f) ui.warn("{s} has no update", .{n});
}

fn askAur(ctx: *const Ctx, n: usize) bool {
    const build = if (ctx.yes)
        true
    else if (ui.stdinIsInteractive())
        ctx.confirm("Update {d} AUR package{s}?", .{ n, plural(n) }, true)
    else
        false;
    if (!build) ui.dim("{d} AUR update{s} skipped (mt update --aur)", .{ n, plural(n) });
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

fn listUpdates(ctx: *const Ctx, p: Pending, show_total: bool) void {
    var out = Out.init(ctx.arena);
    renderUpdates(&out, p.ups, p.fp, ui.termWidth(), show_total);
    out.flush();
}

fn check(ctx: *const Ctx, o: Opts, want: Sources) !void {
    const refresh: ?*AurRefresh = if (want.aur and !ctx.dry_run) AurRefresh.start(ctx) else null;
    defer if (refresh) |j| {
        _ = j.join();
    };
    var w = try World.loadInstant(ctx);
    try w.reloadLocal();
    var ups: std.ArrayList(Upgrade) = .empty;
    if (want.repo) try repoUpgrades(&w, &ups);
    const n_repo = ups.items.len;
    const fp: []const flatpak.App = if (want.flatpak) flatpak.pendingUpdates(ctx) else &.{};
    if (refresh) |j| {
        if (j.join()) w.aur = aur.loadIndex(ctx);
    }
    if (want.aur) try aurCached(&w, &ups);
    const p: Pending = .{ .ups = ups.items, .n_repo = n_repo, .fp = fp };
    if (p.ups.len + fp.len == 0) return ui.success("everything is up to date (as of your last sync)", .{});
    listUpdates(ctx, p, true);
    if (!want.aur and !o.sel.only) ui.dim("    AUR updates are checked only with --with-aur", .{});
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

fn flatpakPhase(ctx: *const Ctx, ids: []const []const u8) !void {
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ "flatpak", "update", "-y", "--noninteractive" });
    try argv.appendSlice(ctx.arena, ids);
    var p = tui.Progress.begin(ctx, "updating Flatpak apps", 0);
    p.runQuiet(argv.items) catch |e| {
        if (e == error.CommandFailed) p.fail();
        return e;
    };
    p.end();
    if (!ctx.dry_run) {
        if (ids.len == 0) flatpak.clearPending(ctx) else flatpak.removePending(ctx, ids);
        flatpak.gcIfNeeded(ctx);
    }
}

fn aurPhase(ctx: *const Ctx, w: *World, chosen: []const aur.Pkg, skip_review: bool) !void {
    if (chosen.len == 0) return;
    try aur.buildAll(ctx, w, try aur.resolve(ctx, w, chosen), skip_review);
    try w.reloadLocal();
}

fn apply(ctx: *const Ctx, w: *World, p: Pending, items: []const tui.Item, want: Sources, skip_review: bool, empty_flatpak: bool, out: *Applied) !void {
    out.* = .{};
    const n_repo = p.n_repo;
    const n_aur = p.targets.len;
    std.debug.assert(p.ups.len == n_repo + n_aur);
    std.debug.assert(items.len == p.ups.len + p.fp.len);

    var held: std.ArrayList([]const u8) = .empty;
    var on_repo: usize = 0;
    for (items[0..n_repo]) |it| {
        if (it.on) {
            on_repo += 1;
        } else {
            out.skipped_repo += 1;
            try held.append(ctx.arena, it.label);
        }
    }
    for (items[n_repo..p.ups.len]) |it| if (!it.on) {
        out.skipped_aur += 1;
    };
    for (items[p.ups.len..]) |it| if (!it.on) {
        out.skipped_flatpak += 1;
    };

    if (want.repo and on_repo > 0) {
        if (tui.screenAvailable(ctx)) try ctx.cacheSudo();
        try upgradeStep(ctx, w, held.items);
        out.repo = on_repo;
    }

    if (want.flatpak) {
        if (p.fp.len == 0) {
            if (empty_flatpak) try flatpakPhase(ctx, &.{});
        } else {
            var chosen: std.ArrayList([]const u8) = .empty;
            for (items[p.ups.len..]) |it| if (it.on) try chosen.append(ctx.arena, it.label);
            if (chosen.items.len > 0) {
                try flatpakPhase(ctx, if (chosen.items.len == p.fp.len) &.{} else chosen.items);
                out.flatpak = chosen.items.len;
            }
        }
    }

    var chosen: std.ArrayList(aur.Pkg) = .empty;
    for (p.targets, 0..) |t, j| if (items[n_repo + j].on) try chosen.append(ctx.arena, t);
    if (chosen.items.len > 0) {
        try aurPhase(ctx, w, chosen.items, skip_review);
        out.aur = chosen.items.len;
    }
}

fn addCounts(out: *std.ArrayList(u8), gpa: std.mem.Allocator, repo: usize, flatpak_n: usize, aur_n: usize) !void {
    const entries = [_]struct { n: usize, name: []const u8 }{
        .{ .n = repo, .name = "pacman" },
        .{ .n = flatpak_n, .name = "flatpak" },
        .{ .n = aur_n, .name = "aur" },
    };
    for (entries) |e| if (e.n > 0) {
        if (out.items.len > 0) try out.appendSlice(gpa, ", ");
        try out.print(gpa, "{d} {s}", .{ e.n, e.name });
    };
}

fn summary(gpa: std.mem.Allocator, a: Applied) ![]u8 {
    var out: std.ArrayList(u8) = .empty;
    var upd: std.ArrayList(u8) = .empty;
    var sk: std.ArrayList(u8) = .empty;
    try addCounts(&upd, gpa, a.repo, a.flatpak, a.aur);
    try addCounts(&sk, gpa, a.skipped_repo, a.skipped_flatpak, a.skipped_aur);
    if (upd.items.len > 0) try out.print(gpa, "updated {s}", .{upd.items}) else try out.appendSlice(gpa, "nothing updated");
    if (sk.items.len > 0) try out.print(gpa, "; skipped {s}", .{sk.items});
    return out.items;
}

fn report(ctx: *const Ctx, a: Applied) void {
    const text = summary(ctx.arena, a) catch return;
    ui.success("{s}", .{text});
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
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const gpa = arena_state.allocator();
    const d = try parse(gpa, &.{});
    try std.testing.expect(!d.check and !d.with_aur and d.names.len == 0 and d.bad == null and !d.sel.only);
    const r = try parse(gpa, &.{"--repo"});
    try std.testing.expect(r.sel.only and r.sel.repo and !r.sel.flatpak and !r.sel.aur);
    const f = try parse(gpa, &.{"--flatpak"});
    try std.testing.expect(f.sel.only and f.sel.flatpak and !f.sel.repo and !f.sel.aur);
    const au = try parse(gpa, &.{"--aur"});
    try std.testing.expect(au.sel.only and au.sel.aur and !au.sel.repo and !au.sel.flatpak);
    const rf = try parse(gpa, &.{ "--repo", "--flatpak" });
    try std.testing.expect(rf.sel.only and rf.sel.repo and rf.sel.flatpak and !rf.sel.aur);
    const names = try parse(gpa, &.{ "vim", "paru-bin", "--with-aur" });
    try std.testing.expect(names.names.len == 2 and names.with_aur and !names.sel.only);
    const bad = try parse(gpa, &.{"--nope"});
    try std.testing.expectEqualStrings("--nope", bad.bad.?);
}

test "update sources default and selectors" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const gpa = arena_state.allocator();
    const d = try parse(gpa, &.{});
    const w = baseWant(d, false);
    try std.testing.expect(w.repo and w.flatpak and !w.aur);
    const c = baseWant(d, true);
    try std.testing.expect(c.repo and c.flatpak and !c.aur);
    const wa = try parse(gpa, &.{"--with-aur"});
    try std.testing.expect(baseWant(wa, true).aur and baseWant(wa, false).aur);
    const a = try parse(gpa, &.{"--aur"});
    const aw = baseWant(a, false);
    try std.testing.expect(aw.aur and !aw.repo and !aw.flatpak);
    const named = try parse(gpa, &.{"vim"});
    try std.testing.expect(baseWant(named, false).aur and baseWant(named, false).repo);
}

test "update summaries name each source" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const gpa = arena_state.allocator();
    try std.testing.expectEqualStrings("updated 2 pacman, 1 flatpak, 1 aur", try summary(gpa, .{ .repo = 2, .flatpak = 1, .aur = 1 }));
    try std.testing.expectEqualStrings("updated 1 pacman; skipped 1 aur", try summary(gpa, .{ .repo = 1, .skipped_aur = 1 }));
    try std.testing.expectEqualStrings("nothing updated", try summary(gpa, .{}));
    try std.testing.expectEqualStrings("nothing updated; skipped 2 flatpak", try summary(gpa, .{ .skipped_flatpak = 2 }));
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
