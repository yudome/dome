const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const World = @import("world.zig").World;
const alpmdb = @import("../core/alpmdb.zig");
const flatpak = @import("../core/flatpak.zig");
const local = @import("../core/local.zig");
const suggest = @import("../core/suggest.zig");
const ui = @import("../ui/mod.zig");
const tui = @import("../tui/mod.zig");
const list = @import("list.zig");
const install = @import("install.zig");

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    var names: std.ArrayList([]const u8) = .empty;
    var keep_deps = false;
    for (args) |a| {
        if (std.mem.eql(u8, a, "--keep-deps")) {
            keep_deps = true;
        } else if (a.len > 0 and a[0] == '-') {
            ui.err("unknown option for remove: {s}", .{a});
            return error.BadArgs;
        } else try names.append(ctx.arena, a);
    }
    var w = if (ctx.yes and names.items.len > 0) try World.loadLocal(ctx) else try World.load(ctx);
    if (names.items.len == 0) {
        if (!tui.available(ctx)) {
            ui.err("what should I uninstall?  e.g.  mt uninstall firefox", .{});
            return error.BadArgs;
        }
        const rows = try list.collect(ctx, &w, false, true);
        const items = try ctx.arena.alloc(tui.Item, rows.len);
        for (rows, items) |r, *it| it.* = .{ .label = r.name, .tag = r.source, .detail = r.version };
        if (try tui.pick(ctx, "malta · remove", "remove", items) == .cancelled) return;
        for (items) |it| if (it.on) try names.append(ctx.arena, it.label);
        if (names.items.len == 0) {
            ui.skip("nothing removed", .{});
            return;
        }
    }
    var pac: std.ArrayList([]const u8) = .empty;
    var fps: std.ArrayList([]const u8) = .empty;
    var apps: std.ArrayList([]const u8) = .empty;
    var installed_fp: ?[]const flatpak.App = null;

    var missing = false;
    var unsuggested = false;
    var i: usize = 0;
    while (i < names.items.len) {
        const n = names.items[i];
        i += 1;
        if (w.origins.get(n)) |e| if (e.source == .appimage) {
            try apps.append(ctx.arena, n);
            continue;
        };
        if (w.local.get(n) != null) {
            try pac.append(ctx.arena, n);
            continue;
        }
        var is_fp = false;
        if (ctx.yes) {
            is_fp = flatpak.installed(ctx, n);
        } else {
            if (installed_fp == null) installed_fp = if (flatpak.available(ctx)) try flatpak.list(ctx) else &.{};
            for (installed_fp.?) |a| if (std.mem.eql(u8, a.id, n)) {
                is_fp = true;
            };
        }
        if (is_fp) {
            try fps.append(ctx.arena, n);
            continue;
        }
        if (installed_fp == null) installed_fp = if (flatpak.available(ctx)) flatpak.list(ctx) catch &.{} else &.{};
        var suggested = false;
        if (suggest.closest(n, try installedCandidates(ctx, &w, installed_fp))) |m| {
            suggested = true;
            if (suggest.offer(ctx, m)) {
                names.items[i - 1] = m.name;
                i -= 1;
                continue;
            }
        }
        if (!suggested) {
            ui.err("'{s}' isn't installed", .{n});
            unsuggested = true;
        }
        missing = true;
    }
    if (missing) {
        if (unsuggested) ui.plain("    see what is installed with:  mt list", .{});
        return error.NotInstalled;
    }

    var rows: std.ArrayList(install.Planned) = .empty;
    if (pac.items.len > 0 and !ctx.yes) {
        var argv: std.ArrayList([]const u8) = .empty;
        try argv.appendSlice(ctx.arena, &.{ ctx.pacman, if (keep_deps) "-Rp" else "-Rsp", "--print-format", "%n %v %s" });
        try argv.appendSlice(ctx.arena, pac.items);
        const pac_rows = install.resolve(ctx, argv.items, pac.items) catch &[_]install.Planned{};
        if (pac_rows.len > 0) {
            for (pac_rows) |r| try rows.append(ctx.arena, .{ .name = r.name, .version = r.version, .size = r.size, .repo = r.repo, .file = r.file, .dep = r.dep, .provider = w.providerOf(r.name) });
        } else for (pac.items) |n| try rows.append(ctx.arena, .{ .name = n, .version = "", .size = 0, .dep = false, .provider = w.providerOf(n) });
    }
    for (fps.items) |n| {
        var ver: []const u8 = "";
        for (installed_fp orelse &.{}) |a| if (std.mem.eql(u8, a.id, n)) {
            ver = a.version;
        };
        try rows.append(ctx.arena, .{ .name = n, .version = ver, .size = 0, .dep = false, .provider = .flatpak });
    }
    for (apps.items) |n| {
        const ver = if (w.origins.get(n)) |e| e.version else "";
        try rows.append(ctx.arena, .{ .name = n, .version = ver, .size = 0, .dep = false, .provider = .appimage });
    }
    if (!ctx.yes and rows.items.len > 0) try install.showPlan(ctx, "Removing", rows.items);
    if (!ctx.confirm("Uninstall {s}?", .{try std.mem.join(ctx.arena, ", ", names.items)}, true)) return;

    if (pac.items.len > 0) {
        if (tui.screenAvailable(ctx)) try ctx.cacheSudo();
        var argv: std.ArrayList([]const u8) = .empty;
        try argv.appendSlice(ctx.arena, &.{ ctx.pacman, if (keep_deps) "-R" else "-Rns", "--noconfirm" });
        try argv.appendSlice(ctx.arena, pac.items);
        var p = tui.Progress.begin(ctx, "malta · removing packages", pac.items.len);
        defer p.end();
        p.runPacman(argv.items) catch |e| {
            if (e == error.CommandFailed) p.fail();
            return e;
        };
        for (pac.items) |n| w.origins.remove(n);
    }
    if (fps.items.len > 0) try flatpak.remove(ctx, fps.items);
    for (apps.items) |n| try local.removeAppImage(ctx, &w.origins, n);
    w.saveOrigins();
}

fn installedCandidates(ctx: *const Ctx, w: *const World, fps: ?[]const flatpak.App) ![]suggest.Candidate {
    var out: std.ArrayList(suggest.Candidate) = .empty;
    var it = w.local.lines();
    while (it.next()) |line| {
        const p = alpmdb.parseLine(line) orelse continue;
        try out.append(ctx.arena, .{ .name = p.name, .source = w.sourceOf(p.name), .kind = .local });
    }
    for (w.origins.entries.items) |e| try out.append(ctx.arena, .{ .name = e.name, .source = e.source.label(), .kind = .appimage });
    if (fps) |apps| for (apps) |a| try out.append(ctx.arena, .{ .name = a.id, .source = "Flathub", .kind = .flatpak });
    return out.items;
}
