const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const World = @import("world.zig").World;
const Sources = @import("world.zig").Sources;
const alpmdb = @import("../core/alpmdb.zig");
const aur = @import("../core/aur.zig");
const vercmp = @import("../core/vercmp.zig").vercmp;
const flatpak = @import("../core/flatpak.zig");
const ui = @import("../ui/mod.zig");
const tui = @import("../tui/mod.zig");
const repocli = @import("repo.zig");

pub const Upgrade = struct { name: []const u8, from: []const u8, to: []const u8, source: []const u8 };

pub const Pending = struct { ups: []Upgrade, n_repo: usize, targets: []aur.Pkg };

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
    if (tui.screenAvailable(ctx)) try ctx.cacheSudo();
    var sp = tui.Progress.begin(ctx, "malta · syncing package lists", 1);
    defer sp.end();
    sp.runPacman(&.{ ctx.pacman, "-Sy" }) catch |e| {
        if (e == error.CommandFailed) sp.fail();
        return e;
    };
    sp.end();
    try w.reloadSync();
    const p = try pending(ctx, &w, want);
    const items = try toItems(ctx, p.ups);
    for (items) |*it| it.on = for (names) |n| {
        if (std.mem.eql(u8, n, it.label)) break true;
    } else false;
    try apply(ctx, &w, want, p, items, false);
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
    var check = false;
    var skip_review = false;
    var want: Sources = .{};
    for (args) |a| {
        if (want.parse(a)) {} else if (std.mem.eql(u8, a, "--check") or std.mem.eql(u8, a, "-c")) {
            check = true;
        } else if (std.mem.eql(u8, a, "--skip-review")) {
            skip_review = true;
        } else {
            ui.err("unknown option for update: {s}", .{a});
            return error.BadArgs;
        }
    }
    if (ctx.env.get("MALTA_NO_FLATPAK") != null or !flatpak.available(ctx)) want.flatpak = false;

    var w = try World.load(ctx);
    if (want.aur) aur.refreshInBackground(ctx);
    if (want.repo and !check) {
        repocli.refreshLatest(ctx);
        repocli.syncQuiet(ctx);
    }

    if (check) {
        const p = try pending(ctx, &w, want);
        var out = Out.init(ctx.arena);
        for (p.ups) |u| {
            out.styled(.bold, u.name);
            out.print(" {s} -> ", .{u.from});
            out.styled(.green, u.to);
            out.print("  ", .{});
            out.styled(ui.sourceStyle(u.source), u.source);
            out.print("\n", .{});
        }
        out.flush();
        if (p.ups.len == 0) return ui.success("everything is up to date (as of your last sync)", .{});
        ui.dim("    {d} updates. Run: mt update", .{p.ups.len});
        return;
    }

    if (want.repo) {
        if (tui.screenAvailable(ctx)) try ctx.cacheSudo();
        var up = tui.Progress.begin(ctx, "malta · updating packages", 1);
        up.runPacman(&.{ ctx.pacman, "-Syu", "--noconfirm" }) catch |e| {
            if (e == error.CommandFailed) up.fail();
            return e;
        };
        up.end();
        try w.reloadLocal();
        try w.reloadSync();
    }

    if (want.aur) {
        var ups: std.ArrayList(Upgrade) = .empty;
        var targets: std.ArrayList(aur.Pkg) = .empty;
        try aurUpgrades(ctx, &w, &ups, &targets);
        if (targets.items.len > 0) try aur.buildAll(ctx, &w, try aur.resolve(ctx, &w, targets.items), skip_review);
    }

    if (want.flatpak) {
        ui.info("updating Flatpak apps", .{});
        try flatpak.update(ctx);
    }
    if (ctx.dry_run) return;
    ui.success("system is up to date", .{});
}

fn apply(ctx: *const Ctx, w: *World, want: Sources, p: Pending, items: []const tui.Item, skip_review: bool) !void {
    const n_repo = p.n_repo;
    var skipped: usize = 0;
    for (items) |it| skipped += @intFromBool(!it.on);

    var held: std.ArrayList([]const u8) = .empty;
    for (items[0..n_repo]) |it| if (!it.on) try held.append(ctx.arena, it.label);
    if (want.repo and held.items.len < n_repo) {
        var argv: std.ArrayList([]const u8) = .empty;
        try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-Su", "--noconfirm" });
        if (held.items.len > 0) try argv.appendSlice(ctx.arena, &.{ "--ignore", try std.mem.join(ctx.arena, ",", held.items) });
        if (tui.screenAvailable(ctx)) try ctx.cacheSudo();
        var up = tui.Progress.begin(ctx, "malta · updating packages", n_repo - held.items.len);
        up.runPacman(argv.items) catch |e| {
            if (e == error.CommandFailed) up.fail();
            return e;
        };
        up.end();
        try w.reloadLocal();
    }

    var chosen: std.ArrayList(aur.Pkg) = .empty;
    for (items[n_repo..], p.targets) |it, t| if (it.on) try chosen.append(ctx.arena, t);
    if (chosen.items.len > 0) try aur.buildAll(ctx, w, try aur.resolve(ctx, w, chosen.items), skip_review);

    if (want.flatpak) {
        ui.info("updating Flatpak apps", .{});
        try flatpak.update(ctx);
    }
    if (ctx.dry_run) return;
    if (skipped > 0) ui.success("done, {d} update{s} skipped", .{ skipped, if (skipped == 1) "" else "s" }) else ui.success("system is up to date", .{});
}

fn repoUpgrades(w: *World, ups: *std.ArrayList(Upgrade)) !void {
    var it = w.local.lines();
    while (it.next()) |line| {
        const p = alpmdb.parseLine(line) orelse continue;
        const s = w.sync.get(p.name) orelse continue;
        if (vercmp(s.version, p.version) > 0) try ups.append(w.ctx.arena, .{ .name = p.name, .from = p.version, .to = s.version, .source = s.repo });
    }
}

fn aurUpgrades(ctx: *const Ctx, w: *World, ups: *std.ArrayList(Upgrade), targets: *std.ArrayList(aur.Pkg)) !void {
    var foreign: std.ArrayList([]const u8) = .empty;
    var it = w.local.lines();
    while (it.next()) |line| {
        const p = alpmdb.parseLine(line) orelse continue;
        if (w.sync.get(p.name) != null) continue;
        if (w.origins.get(p.name)) |e| if (e.source != .aur) continue;
        try foreign.append(ctx.arena, p.name);
    }
    if (foreign.items.len == 0) return;
    const found = aur.info(ctx, foreign.items) catch {
        ui.warn("couldn't reach the AUR, skipping AUR updates", .{});
        return;
    };
    for (found) |a| {
        const l = w.local.get(a.Name) orelse continue;
        if (vercmp(a.Version, l.version) <= 0) continue;
        try ups.append(ctx.arena, .{ .name = a.Name, .from = l.version, .to = a.Version, .source = "aur" });
        try targets.append(ctx.arena, a);
    }
}
