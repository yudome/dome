const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const World = @import("world.zig").World;
const alpmdb = @import("../core/alpmdb.zig");
const aur = @import("../core/aur.zig");
const vercmp = @import("../core/vercmp.zig").vercmp;
const flatpak = @import("../core/flatpak.zig");
const ui = @import("../ui.zig");
const tui = @import("../tui.zig");

const Upgrade = struct { name: []const u8, from: []const u8, to: []const u8, source: []const u8 };

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    var check = false;
    var do_repo = true;
    var do_aur = true;
    var do_fp = true;
    var only = false;
    var skip_review = false;
    for (args) |a| {
        if (std.mem.eql(u8, a, "--check") or std.mem.eql(u8, a, "-c")) {
            check = true;
        } else if (std.mem.eql(u8, a, "--skip-review")) {
            skip_review = true;
        } else if (std.mem.eql(u8, a, "--repo") or std.mem.eql(u8, a, "--aur") or std.mem.eql(u8, a, "--flatpak")) {
            if (!only) {
                do_repo = false;
                do_aur = false;
                do_fp = false;
                only = true;
            }
            if (std.mem.eql(u8, a, "--repo")) do_repo = true;
            if (std.mem.eql(u8, a, "--aur")) do_aur = true;
            if (std.mem.eql(u8, a, "--flatpak")) do_fp = true;
        } else {
            ui.err("unknown option for update: {s}", .{a});
            return error.BadArgs;
        }
    }
    if (ctx.env.get("MALTA_NO_FLATPAK") != null or !flatpak.available(ctx)) do_fp = false;

    var w = try World.load(ctx);

    if (check) {
        var ups: std.ArrayList(Upgrade) = .empty;
        if (do_repo) try repoUpgrades(&w, &ups);
        if (do_aur) try aurUpgrades(ctx, &w, &ups, null);
        var out = Out.init(ctx.arena);
        for (ups.items) |u| {
            out.styled(.bold, u.name);
            out.print(" {s} -> ", .{u.from});
            out.styled(.green, u.to);
            out.print("  ", .{});
            out.styled(if (std.mem.eql(u8, u.source, "aur")) .yellow else .cyan, u.source);
            out.print("\n", .{});
        }
        out.flush();
        if (ups.items.len == 0) return ui.success("everything is up to date (as of your last sync)", .{});
        ui.dim("{d} updates. Run: malta update", .{ups.items.len});
        return;
    }

    var skipped: usize = 0;
    if (tui.available(ctx) and (do_repo or do_aur)) {
        skipped = try withMenu(ctx, &w, do_repo, do_aur, skip_review);
    } else if (do_repo) {
        ui.info("updating repo packages", .{});
        var argv: std.ArrayList([]const u8) = .empty;
        try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-Syu" });
        if (ctx.yes) try argv.append(ctx.arena, "--noconfirm");
        try ctx.runRoot(argv.items);
        try w.reloadSync();
        try w.reloadLocal();
    }

    if (do_aur and !tui.available(ctx)) {
        var ups: std.ArrayList(Upgrade) = .empty;
        var targets: std.ArrayList(aur.Pkg) = .empty;
        try aurUpgrades(ctx, &w, &ups, &targets);
        if (targets.items.len == 0) {
            ui.skip("AUR packages are up to date", .{});
        } else {
            for (ups.items) |u| ui.info("{s}  {s} -> {s}", .{ u.name, u.from, u.to });
            if (ctx.confirm("Update {d} AUR package{s}?", .{ targets.items.len, if (targets.items.len == 1) "" else "s" }, true)) {
                var installed: aur.Provided = .{};
                try installed.addIndex(ctx.arena, w.local);
                var repo: aur.Provided = .{};
                try repo.addIndex(ctx.arena, w.sync);
                const plan = try aur.resolve(ctx, targets.items, &installed, &repo);
                try aur.fetchSnapshots(ctx, plan.order);
                try aur.buildAll(ctx, &w, plan.order, skip_review);
            }
        }
    }

    if (do_fp) {
        ui.info("updating Flatpak apps", .{});
        try flatpak.update(ctx);
    }
    if (ctx.dry_run) return;
    if (skipped > 0) ui.success("done, {d} update{s} skipped", .{ skipped, if (skipped == 1) "" else "s" }) else ui.success("system is up to date", .{});
}

fn withMenu(ctx: *const Ctx, w: *World, do_repo: bool, do_aur: bool, skip_review: bool) !usize {
    if (do_repo) {
        ui.info("syncing package lists", .{});
        try ctx.runRoot(&.{ ctx.pacman, "-Sy" });
        try w.reloadSync();
    }
    var ups: std.ArrayList(Upgrade) = .empty;
    var targets: std.ArrayList(aur.Pkg) = .empty;
    if (do_repo) try repoUpgrades(w, &ups);
    const n_repo = ups.items.len;
    if (do_aur) try aurUpgrades(ctx, w, &ups, &targets);
    if (ups.items.len == 0) {
        ui.skip("repo and AUR packages are up to date", .{});
        return 0;
    }

    const items = try ctx.arena.alloc(tui.Item, ups.items.len);
    for (ups.items, items) |u, *it| it.* = .{
        .label = u.name,
        .tag = u.source,
        .tag_color = if (std.mem.eql(u8, u.source, "aur")) 3 else 6,
        .detail = try std.fmt.allocPrint(ctx.arena, "{s} -> {s}", .{ u.from, u.to }),
        .on = true,
    };
    if (try tui.pick(ctx, "malta · updates", "update", items) == .cancelled) return items.len;
    var skipped: usize = 0;
    for (items) |it| skipped += @intFromBool(!it.on);

    var held: std.ArrayList([]const u8) = .empty;
    var any_repo = false;
    for (items[0..n_repo]) |it| {
        if (it.on) any_repo = true else try held.append(ctx.arena, it.label);
    }
    if (any_repo) {
        var argv: std.ArrayList([]const u8) = .empty;
        try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-Su", "--noconfirm" });
        if (held.items.len > 0) try argv.appendSlice(ctx.arena, &.{ "--ignore", try std.mem.join(ctx.arena, ",", held.items) });
        try ctx.runRoot(argv.items);
        try w.reloadLocal();
    }

    var chosen: std.ArrayList(aur.Pkg) = .empty;
    for (items[n_repo..], targets.items) |it, t| if (it.on) try chosen.append(ctx.arena, t);
    if (chosen.items.len == 0) return skipped;
    var installed: aur.Provided = .{};
    try installed.addIndex(ctx.arena, w.local);
    var repo: aur.Provided = .{};
    try repo.addIndex(ctx.arena, w.sync);
    const plan = try aur.resolve(ctx, chosen.items, &installed, &repo);
    try aur.fetchSnapshots(ctx, plan.order);
    try aur.buildAll(ctx, w, plan.order, skip_review);
    return skipped;
}

fn repoUpgrades(w: *World, ups: *std.ArrayList(Upgrade)) !void {
    var it = w.local.lines();
    while (it.next()) |line| {
        const p = alpmdb.parseLine(line) orelse continue;
        const s = w.sync_names.get(p.name) orelse continue;
        if (vercmp(s.version, p.version) > 0) try ups.append(w.ctx.arena, .{ .name = p.name, .from = p.version, .to = s.version, .source = s.repo });
    }
}

fn aurUpgrades(ctx: *const Ctx, w: *World, ups: *std.ArrayList(Upgrade), targets: ?*std.ArrayList(aur.Pkg)) !void {
    var foreign: std.ArrayList([]const u8) = .empty;
    var it = w.local.lines();
    while (it.next()) |line| {
        const p = alpmdb.parseLine(line) orelse continue;
        if (w.sync_names.contains(p.name)) continue;
        if (w.origins.get(p.name)) |e| if (e.source != .aur) continue;
        try foreign.append(ctx.arena, p.name);
    }
    if (foreign.items.len == 0) return;
    const found = aur.info(ctx, foreign.items) catch {
        ui.warn("couldn't reach the AUR, skipping AUR updates", .{});
        return;
    };
    for (found) |a| {
        const l = w.local_names.get(a.Name) orelse continue;
        if (vercmp(a.Version, l.version) <= 0) continue;
        try ups.append(ctx.arena, .{ .name = a.Name, .from = l.version, .to = a.Version, .source = "aur" });
        if (targets) |t| try t.append(ctx.arena, a);
    }
}
