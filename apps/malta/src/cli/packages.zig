const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const writeJson = @import("../ctx.zig").writeJson;
const mf = @import("../core/manifest.zig");
const apply = @import("../core/apply.zig");
const system = @import("../core/system.zig");
const files = @import("../core/files.zig");
const index = @import("../core/index.zig");
const catalog = @import("../core/catalog.zig");
const ui = @import("../ui/mod.zig");
const screen = @import("../tui/screen.zig");
const show = @import("show.zig");
const plan = @import("propose.zig");

const Names = std.ArrayList([]const u8);

pub fn install(ctx: *const Ctx, args: []const []const u8) !void {
    var pkgs: Names = .empty;
    var apps: Names = .empty;
    if (args.len == 0) return bad("what should I install?  e.g.  mt install ripgrep", .{});
    for (args) |a| {
        const kind, const name = try classify(a);
        try (if (kind == .flatpaks) &apps else &pkgs).append(ctx.arena, name);
    }
    const nix: mf.Edit = .{ .add = .{ .packages = pkgs.items } };
    const flat: mf.Edit = .{ .add = .{ .flatpaks = apps.items } };
    if (ctx.system) return change(ctx, .{}, .{ .add = .{ .packages = pkgs.items, .flatpaks = apps.items } });
    return change(ctx, nix, flat);
}

pub fn uninstall(ctx: *const Ctx, args: []const []const u8) !void {
    var names: Names = .empty;
    for (args) |a| {
        if (a.len > 0 and a[0] == '-') return bad("unknown option for uninstall: {s}", .{a});
        try names.append(ctx.arena, a);
    }
    if (names.items.len == 0) {
        if (!screen.available(ctx)) return bad("what should I uninstall?  e.g.  mt uninstall ripgrep", .{});
        const items = try show.items(ctx);
        if (try screen.pick(ctx, "Uninstall", "uninstall", items) == .cancelled) return;
        for (items) |it| if (it.on) try names.append(ctx.arena, it.label);
        if (names.items.len == 0) return ui.info("nothing removed", .{});
    }
    const mine = try apply.load(ctx, (try apply.Target.user(ctx)).manifest);
    const ours = try apply.load(ctx, try system.manifestPath(ctx));
    var user: Names = .empty;
    var pkgs: Names = .empty;
    var apps: Names = .empty;
    var missing = false;
    for (names.items) |given| {
        _, const name = classify(given) catch return error.BadArgs;
        if (!ctx.system and mf.contains(mine.packages, name)) {
            try user.append(ctx.arena, name);
        } else if (mf.contains(ours.packages, name)) {
            try pkgs.append(ctx.arena, name);
        } else if (mf.contains(ours.flatpaks, name)) {
            try apps.append(ctx.arena, name);
        } else {
            missing = true;
            if (ours.feature(name) != null or ours.feature(try ctx.path("features.{s}", .{name})) != null) {
                ui.err("'{s}' is a feature; change it with: mt feature off {s}", .{ name, name });
            } else ui.err("'{s}' isn't in malta's {s}; see: mt list", .{ name, if (ctx.system) "system manifest" else "manifests" });
        }
    }
    if (missing) return error.Failed;
    return change(ctx, .{ .remove = .{ .packages = user.items } }, .{ .remove = .{ .packages = pkgs.items, .flatpaks = apps.items } });
}

pub fn applyAll(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len == 1) return plan.activate(ctx, args[0]);
    if (args.len > 0) return bad("use: mt apply [plan]; without a plan it applies the whole manifest", .{});
    try ctx.needEtc();
    var e: mf.Edit = .{};
    if (ctx.system) {
        if (try system.staged(ctx)) |m| {
            const base = apply.load(ctx, try system.manifestPath(ctx)) catch mf.Manifest{};
            e = try mf.diff(ctx.arena, base, m);
        }
    }
    _ = if (ctx.system) try preview(ctx, .system, e) else try preview(ctx, .user, e);
    if (ctx.dry_run) return dry();
    if (!ctx.confirm("Apply the {s} manifest?", .{if (ctx.system) "system" else "user"})) return;
    if (ctx.system) {
        try system.edit(ctx, e);
        try system.setStage(ctx, null);
    } else try userEdit(ctx, e);
    ui.success("applied", .{});
    if (!ctx.system) try hintPending(ctx);
}

fn hintPending(ctx: *const Ctx) !void {
    const path = try system.manifestPath(ctx);
    if (!files.exists(ctx, path)) return;
    const waiting = try mf.diff(ctx.arena, try system.active(ctx), try apply.load(ctx, path));
    if (!waiting.isEmpty()) ui.info("the system manifest has changes that aren't active; apply them with: mt apply --system", .{});
}

fn change(ctx: *const Ctx, user: mf.Edit, sys: mf.Edit) !void {
    try ctx.needEtc();
    const for_user = !user.isEmpty() and try preview(ctx, .user, user);
    const for_system = !sys.isEmpty() and try preview(ctx, .system, sys);
    if (!for_user and !for_system) return ui.success("nothing to do, it is already that way", .{});
    if (ctx.dry_run) return dry();
    if (ctx.stage) {
        if (for_user) try stageUser(ctx, user);
        if (for_system) try stageSystem(ctx, sys);
        ui.success("staged; apply with: mt apply", .{});
        return;
    }
    if (!ctx.confirm("Go ahead?", .{})) return;
    if (for_user) try userEdit(ctx, user);
    if (for_system) try system.edit(ctx, sys);
    ui.success("done", .{});
}

fn dry() void {
    ui.info("dry run, nothing changed", .{});
}

fn preview(ctx: *const Ctx, scope: enum { user, system }, e: mf.Edit) !bool {
    const wanted, const now = if (scope == .user) blk: {
        const t: apply.Target = try .user(ctx);
        break :blk .{ try apply.load(ctx, t.manifest), try t.active(ctx) };
    } else .{ try apply.load(ctx, try system.manifestPath(ctx)), try system.active(ctx) };
    const next = try e.apply(ctx.arena, wanted);
    const asked = try mf.diff(ctx.arena, wanted, next);
    const all = try mf.diff(ctx.arena, now, next);
    printEdit(asked, @tagName(scope), "");
    printEdit(.{ .add = try mf.minus(ctx.arena, all.add, asked.add), .remove = try mf.minus(ctx.arena, all.remove, asked.remove) }, @tagName(scope), "pending from before, ");
    return !asked.isEmpty() or !all.isEmpty();
}

pub fn printEdit(e: mf.Edit, scope: []const u8, note: []const u8) void {
    for ([_]struct { []const u8, mf.Manifest }{ .{ "-", e.remove }, .{ "+", e.add } }) |side| {
        for (side[1].packages) |n| ui.plain("  {s} {s}  ({s}nixpkgs, {s})", .{ side[0], n, note, scope });
        for (side[1].flatpaks) |n| ui.plain("  {s} {s}  ({s}flathub, {s})", .{ side[0], n, note, scope });
        for (side[1].features) |f| ui.plain("  {s} {s}  {s}  ({s}{s})", .{ side[0], f.key, f.value.string(), note, scope });
    }
}

pub fn userEdit(ctx: *const Ctx, e: mf.Edit) !void {
    const t: apply.Target = try .user(ctx);
    try std.Io.Dir.cwd().createDirPath(ctx.io, t.dir);
    apply.edit(ctx, t, e) catch |err| {
        if (err != error.BuildFailed) return err;
        try suggest(ctx, e.add.packages);
        return error.Failed;
    };
}

pub fn suggest(ctx: *const Ctx, names: []const []const u8) !void {
    const idx = try index.cached(ctx);
    if (idx.nix.len == 0) return;
    for (names) |n| {
        if (idx.find(.nixpkgs, n) != null) continue;
        if (idx.closest(.nixpkgs, n)) |other| ui.plain("    '{s}' isn't a package; did you mean {s}?", .{ n, other }) else ui.plain("    '{s}' isn't a package; try: mt search {s}", .{ n, n });
    }
}

fn stageUser(ctx: *const Ctx, e: mf.Edit) !void {
    const t: apply.Target = try .user(ctx);
    try std.Io.Dir.cwd().createDirPath(ctx.io, t.dir);
    try apply.stage(ctx, t, e);
}

fn stageSystem(ctx: *const Ctx, e: mf.Edit) !void {
    const base = try system.staged(ctx) orelse try apply.load(ctx, try system.manifestPath(ctx));
    try system.setStage(ctx, try e.apply(ctx.arena, base));
}

pub fn diff(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len > 0) return bad("mt diff takes no names; it compares the desired manifests with active", .{});
    try ctx.needEtc();
    var changed = false;
    if (!ctx.system) {
        const t: apply.Target = try .user(ctx);
        changed = try printDiff(ctx, "user", try apply.load(ctx, t.manifest), try t.active(ctx));
    }
    changed = (try printDiff(ctx, "system", try apply.load(ctx, try system.manifestPath(ctx)), try system.active(ctx))) or changed;
    if (!changed) ui.success("desired and active are the same", .{});
}

fn printDiff(ctx: *const Ctx, scope: []const u8, want: mf.Manifest, now: mf.Manifest) !bool {
    const d = try mf.diff(ctx.arena, now, want);
    if (d.isEmpty()) return false;
    if (ctx.json) {
        try writeJson(ctx, .{ .scope = scope, .add = d.add, .remove = d.remove });
    } else printEdit(d, scope, "");
    return true;
}

pub fn doctor(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len > 0) return bad("mt doctor takes no arguments", .{});
    const cat = catalog.load(ctx) catch null;
    const waiting: ?bool = isPending(ctx) catch null;
    const flake = if (ctx.flakeDir()) |dir| files.exists(ctx, try ctx.path("{s}/flake.nix", .{dir})) else |_| false;
    const checks = [_]Check{
        .of("catalog", cat != null, "feature catalog present", "no /etc/dome/malta/catalog.json; not a Dome NixOS system"),
        .of("manifest", waiting != null, "manifests parse", "a manifest is invalid"),
        .of("flake", flake, "machine flake found", "machine flake is missing"),
        .of("nixpkgs", files.exists(ctx, try ctx.path("{s}/nixpkgs", .{ctx.etc})), "pinned nixpkgs linked", "pinned nixpkgs is missing"),
        .of("pending", waiting != true, "desired and active match", "desired manifest differs from active; run: mt diff"),
        .of("nix", ctx.which("nix") != null, "nix is on PATH", "nix is not on PATH"),
    };
    if (ctx.json) return writeJson(ctx, checks);
    var all_ok = true;
    for (checks) |c| {
        all_ok = all_ok and c.ok;
        ui.plain("  {s}  {s}: {s}", .{ if (c.ok) "ok" else "!!", c.check, c.detail });
    }
    if (!all_ok) return error.Failed;
}

const Check = struct {
    check: []const u8,
    ok: bool,
    detail: []const u8,

    fn of(name: []const u8, ok: bool, good: []const u8, wrong: []const u8) Check {
        return .{ .check = name, .ok = ok, .detail = if (ok) good else wrong };
    }
};

fn isPending(ctx: *const Ctx) !bool {
    const t: apply.Target = try .user(ctx);
    const user = try mf.diff(ctx.arena, try t.active(ctx), try apply.load(ctx, t.manifest));
    const sys = try mf.diff(ctx.arena, try system.active(ctx), try apply.load(ctx, try system.manifestPath(ctx)));
    return !user.isEmpty() or !sys.isEmpty();
}

pub fn classify(arg: []const u8) !struct { mf.Kind, []const u8 } {
    if (arg.len > 0 and arg[0] == '-') return bad("unknown option: {s}", .{arg});
    const prefixes = [_]struct { []const u8, mf.Kind }{
        .{ "nixpkgs/", .packages },
        .{ "nix/", .packages },
        .{ "flathub/", .flatpaks },
        .{ "flatpak/", .flatpaks },
    };
    for (prefixes) |p| if (std.mem.cutPrefix(u8, arg, p[0])) |name| {
        if (!mf.valid(p[1], name)) return badName(arg);
        return .{ p[1], name };
    };
    if (looksLikeApp(arg)) return .{ .flatpaks, arg };
    if (!mf.validPackage(arg)) return badName(arg);
    return .{ .packages, arg };
}

fn badName(name: []const u8) error{BadArgs} {
    return bad("'{s}' isn't a package name or a Flathub id; malta installs nixpkgs packages and Flathub apps, not files", .{name});
}

pub fn looksLikeApp(id: []const u8) bool {
    if (!mf.validFlatpak(id)) return false;
    const first = id[0..std.mem.findScalar(u8, id, '.').?];
    for (first) |c| if (!std.ascii.isLower(c)) return false;
    for ([_][]const u8{ "haskell", "beam", "darwin", "emacs", "xorg" }) |set| if (std.mem.eql(u8, first, set)) return false;
    return true;
}

pub fn bad(comptime fmt: []const u8, args: anytype) error{BadArgs} {
    ui.err(fmt, args);
    return error.BadArgs;
}

test classify {
    try std.testing.expectEqual(mf.Kind.flatpaks, (try classify("org.gimp.GIMP"))[0]);
    try std.testing.expectEqual(mf.Kind.packages, (try classify("nerd-fonts.meslo-lg"))[0]);
    try std.testing.expectEqual(mf.Kind.packages, (try classify("linuxKernel.packages.linux_6_6.zfs"))[0]);
    try std.testing.expectEqual(mf.Kind.packages, (try classify("nix/org.a.b"))[0]);
    try std.testing.expectEqualStrings("org.a.b", (try classify("flatpak/org.a.b"))[1]);
}
