const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const writeJson = @import("../ctx.zig").writeJson;
const mf = @import("../core/manifest.zig");
const catalog = @import("../core/catalog.zig");
const apply = @import("../core/apply.zig");
const system = @import("../core/system.zig");
const ui = @import("../ui/mod.zig");
const packages = @import("packages.zig");
const bad = packages.bad;

const gaming = "features.gaming";

const Row = struct {
    key: []const u8,
    title: []const u8,
    description: []const u8,
    type: []const u8,
    values: []const []const u8,
    default: mf.FeatureValue,
    value: mf.FeatureValue,
    wanted: mf.FeatureValue,
    pending: bool,
    requires: []const []const u8,
    restart: []const u8,
    blocked: ?[]const u8,
    overridden: bool,
};

const Mode = enum { on, off, set };

const modes = std.StaticStringMap(Mode).initComptime(.{ .{ "on", .on }, .{ "enable", .on }, .{ "off", .off }, .{ "disable", .off }, .{ "set", .set } });

fn loadCatalog(ctx: *const Ctx) !catalog.Catalog {
    return (try catalog.load(ctx)) orelse {
        ui.err("{s}/catalog.json is missing; this machine has no Dome feature catalog", .{ctx.etc});
        return error.Failed;
    };
}

fn desired(ctx: *const Ctx) !mf.Manifest {
    return try system.staged(ctx) orelse apply.load(ctx, try system.manifestPath(ctx));
}

fn list(ctx: *const Ctx, prefix: []const u8) !void {
    const cat = try loadCatalog(ctx);
    const active = try system.active(ctx);
    const wanted = try desired(ctx);
    const changed = try mf.diff(ctx.arena, active, wanted);
    var rows: std.ArrayList(Row) = .empty;
    for (cat.features) |e| if (std.mem.startsWith(u8, e.key, prefix)) try rows.append(ctx.arena, .{
        .key = e.key,
        .title = e.title,
        .description = e.description,
        .type = e.type,
        .values = e.values,
        .default = e.default,
        .value = e.value,
        .wanted = e.effective(wanted),
        .pending = changed.add.feature(e.key) != null or changed.remove.feature(e.key) != null,
        .requires = e.requires,
        .restart = e.restart,
        .blocked = e.blocked,
        .overridden = e.overridden,
    });
    if (ctx.json) return writeJson(ctx, rows.items);
    var out: Out = .init(ctx);
    var pending = false;
    for (rows.items) |r| {
        pending = pending or r.pending;
        try out.styled(.bold, r.key, @min(r.key.len + 2, 46));
        if (r.blocked != null) try out.styled(.yellow, "blocked", 10) else try out.styled(if (r.wanted.enabled()) .green else .dim, r.wanted.string(), 10);
        if (r.pending) try out.styled(.yellow, "pending", 10);
        if (r.overridden) try out.styled(.yellow, "overridden", 11);
        if (r.requires.len > 0) try out.print("needs {s}  ", .{try std.mem.join(ctx.arena, ", ", r.requires)});
        if (std.mem.eql(u8, r.restart, "reboot")) try out.print("reboot  ", .{});
        if (std.mem.eql(u8, r.restart, "session")) try out.print("relogin  ", .{});
        try out.print("{s}  {s}\n", .{ r.title, r.description });
    }
    try out.flush();
    if (pending) ui.dim("there are staged changes; apply them with: mt apply --system", .{});
}

fn isList(verb: []const u8) bool {
    return std.mem.eql(u8, verb, "list") or std.mem.eql(u8, verb, "ls");
}

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len == 0 or args.len == 1 and isList(args[0])) return list(ctx, "");
    const mode = modes.get(args[0]) orelse return bad("use: mt feature list | on KEY... | off KEY... | set KEY VALUE", .{});
    if (mode != .set) {
        if (args.len < 2) return bad("which feature?  e.g.  mt feature {s} gaming", .{args[0]});
        return change(ctx, args[1..], mode, "");
    }
    if (args.len == 3) return change(ctx, args[1..2], mode, args[2]);
    if (args.len == 2) if (std.mem.cutScalar(u8, args[1], '=')) |pair| return change(ctx, &.{pair[0]}, mode, pair[1]);
    return bad("use: mt feature set KEY VALUE", .{});
}

pub fn change(ctx: *const Ctx, names: []const []const u8, mode: Mode, text: []const u8) !void {
    const cat = try loadCatalog(ctx);
    const old = try desired(ctx);
    var next = old;
    for (names) |name| {
        const e = cat.named(name) orelse return bad("there is no feature called '{s}'; see: mt feature list", .{name});
        const value = try parseValue(ctx, e, mode, text);
        next = try with(ctx, next, e.key, value);
        if (value.enabled()) next = try withNeeds(ctx, cat, next, e);
    }
    try catalog.validate(ctx, next);
    if (next.eql(old)) return ui.success("nothing to do, it is already that way", .{});
    const e = try mf.diff(ctx.arena, old, next);
    packages.printEdit(e, "system", "");
    if (ctx.dry_run) return ui.info("dry run, nothing changed", .{});
    if (ctx.stage) {
        try system.setStage(ctx, next);
        return ui.success("staged; apply with: mt apply --system", .{});
    }
    if (!ctx.confirm("Apply the feature change?", .{})) return;
    try system.edit(ctx, e);
    ui.success("applied", .{});
}

fn with(ctx: *const Ctx, m: mf.Manifest, key: []const u8, value: mf.FeatureValue) !mf.Manifest {
    const e: mf.Edit = .{ .add = .{ .features = &.{.{ .key = key, .value = value }} } };
    return e.apply(ctx.arena, m);
}

fn withNeeds(ctx: *const Ctx, cat: catalog.Catalog, m: mf.Manifest, e: catalog.Entry) !mf.Manifest {
    var next = m;
    for (e.requires) |key| {
        const need = cat.find(key) orelse continue;
        if (need.effective(next).enabled()) continue;
        if (!need.isBool()) return bad("dome.{s} needs dome.{s}; set it with: mt feature set {s} VALUE", .{ e.key, key, key });
        next = try withNeeds(ctx, cat, try with(ctx, next, key, .{ .flag = true }), need);
    }
    return next;
}

fn parseValue(ctx: *const Ctx, e: catalog.Entry, mode: Mode, text: []const u8) !mf.FeatureValue {
    if (e.isBool()) {
        if (mode != .set) return .{ .flag = mode == .on };
        if (mf.contains(&.{ "true", "on", "yes" }, text)) return .{ .flag = true };
        if (mf.contains(&.{ "false", "off", "no" }, text)) return .{ .flag = false };
        return bad("dome.{s} is on or off, not '{s}'", .{ e.key, text });
    }
    if (mode == .set and mf.contains(e.values, text)) return .{ .text = text };
    return bad("dome.{s} takes one of: {s}; use: mt feature set {s} VALUE", .{ e.key, try std.mem.join(ctx.arena, ", ", e.values), e.key });
}

pub fn addon(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len == 0 or isList(args[0])) return list(ctx, gaming);
    const on = std.mem.eql(u8, args[0], "add");
    if (!on and !std.mem.eql(u8, args[0], "remove") and !std.mem.eql(u8, args[0], "rm")) return bad("use: mt addon list | add NAME | remove NAME", .{});
    if (args.len < 2) return bad("which addon?  e.g.  mt addon {s} gaming", .{args[0]});
    const cat = try loadCatalog(ctx);
    for (args[1..]) |name| {
        const e = cat.named(name) orelse return bad("there is no addon called '{s}'; see: mt addon list", .{name});
        if (!std.mem.startsWith(u8, e.key, gaming)) return bad("'{s}' isn't an addon; use: mt feature on {s}", .{ name, name });
    }
    return change(ctx, args[1..], if (on) .on else .off, "");
}
