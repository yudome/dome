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

const Row = struct {
    key: []const u8,
    title: []const u8,
    description: []const u8,
    type: []const u8,
    values: []const []const u8,
    default: []const u8,
    value: []const u8,
    wanted: []const u8,
    pending: bool,
    requires: []const []const u8,
    restart: []const u8,
    blocked: ?[]const u8,
    overridden: bool,
};

const Mode = enum { on, off, set };

fn rows(ctx: *const Ctx, cat: catalog.Catalog, desired_in: mf.Manifest) ![]Row {
    const active = try system.active(ctx);
    const wanted = (try system.staged(ctx)) orelse desired_in;
    var out: std.ArrayList(Row) = .empty;
    for (cat.features) |e| {
        const actual = try rawText(ctx.arena, e.value);
        const wanted_text = if (wanted.feature(e.key)) |fv| try mf.featureText(ctx.arena, fv) else if (wanted.features.len == 0 and e.chosen) try rawText(ctx.arena, e.default) else actual;
        const pending = blk: {
            const a = active.feature(e.key);
            const b = wanted.feature(e.key);
            if (a == null and b == null) break :blk false;
            if (a == null or b == null) break :blk true;
            break :blk !a.?.eql(b.?);
        };
        try out.append(ctx.arena, .{
            .key = e.key,
            .title = e.title,
            .description = e.description,
            .type = e.kind,
            .values = e.values,
            .default = try rawText(ctx.arena, e.default),
            .value = actual,
            .wanted = wanted_text,
            .pending = pending,
            .requires = e.requires,
            .restart = e.restart,
            .blocked = e.blocked,
            .overridden = e.overridden,
        });
    }
    return out.items;
}

fn rawText(_: std.mem.Allocator, v: std.json.Value) ![]const u8 {
    return switch (v) {
        .bool => |b| if (b) "true" else "false",
        .string => |s| s,
        else => "",
    };
}

fn loadCatalog(ctx: *const Ctx) !catalog.Catalog {
    return (try catalog.load(ctx)) orelse {
        ui.err("{s}/catalog.json is missing; this machine has no Dome feature catalog", .{ctx.etc});
        return error.Failed;
    };
}

fn desired(ctx: *const Ctx) !mf.Manifest {
    return apply.load(ctx, try system.manifestPath(ctx));
}

pub fn list(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len > 0) return bad("use: mt feature list [--json]", .{});
    const cat = try loadCatalog(ctx);
    const list_rows = try rows(ctx, cat, try desired(ctx));
    if (ctx.json) return writeJson(ctx, list_rows);
    var out: Out = .init(ctx);
    var pending = false;
    for (list_rows) |r| {
        try out.styled(.bold, r.key, @min(r.key.len + 2, 46));
        const state = if (r.blocked != null) "blocked" else r.wanted;
        try out.styled(if (r.blocked != null) .yellow else if (r.wanted.len > 0 and !std.mem.eql(u8, r.wanted, "false") and !std.mem.eql(u8, r.wanted, "off")) .green else .dim, state, 10);
        if (r.pending) {
            pending = true;
            try out.styled(.yellow, "pending", 10);
        }
        if (r.overridden) try out.styled(.yellow, "overridden", 11);
        if (r.requires.len > 0) try out.print("needs {s}  ", .{try std.mem.join(ctx.arena, ", ", r.requires)});
        if (std.mem.eql(u8, r.restart, "reboot")) try out.print("reboot  ", .{});
        if (std.mem.eql(u8, r.restart, "session")) try out.print("relogin  ", .{});
        try out.print("{s}", .{r.title});
        if (r.description.len > 0) try out.print("  {s}", .{r.description});
        try out.print("\n", .{});
    }
    try out.flush();
    if (pending) ui.dim("there are staged changes; apply them with: mt apply", .{});
}

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len == 0) return list(ctx, &.{});
    const first = args[0];
    if (std.mem.eql(u8, first, "list") or std.mem.eql(u8, first, "ls")) return list(ctx, args[1..]);
    const mode: Mode = if (std.mem.eql(u8, first, "on") or std.mem.eql(u8, first, "enable"))
        .on
    else if (std.mem.eql(u8, first, "off") or std.mem.eql(u8, first, "disable"))
        .off
    else if (std.mem.eql(u8, first, "set"))
        .set
    else
        return bad("use: mt feature list | on KEY... | off KEY... | set KEY VALUE", .{});
    if (mode == .set) {
        if (args.len == 2) {
            if (std.mem.findScalar(u8, args[1], '=')) |at| {
                if (at == 0 or at + 1 >= args[1].len) return bad("use: mt feature set KEY VALUE", .{});
                return changeKeys(ctx, &.{args[1][0..at]}, mode, args[1][at + 1 ..]);
            }
        }
        if (args.len != 3) return bad("use: mt feature set KEY VALUE", .{});
        return changeKeys(ctx, &.{args[1]}, mode, args[2]);
    }
    if (args.len < 2) return bad("which feature?  e.g.  mt feature {s} gaming", .{first});
    return changeKeys(ctx, args[1..], mode, null);
}

fn changeKeys(ctx: *const Ctx, keys: []const []const u8, mode: Mode, only_value: ?[]const u8) !void {
    const cat = try loadCatalog(ctx);
    const old = (try system.staged(ctx)) orelse try desired(ctx);
    var features: std.ArrayList(mf.Feature) = .empty;
    for (old.features) |f| try features.append(ctx.arena, f);
    for (keys) |input| {
        const key = cat.canonical(input) orelse return bad("there is no feature called '{s}'; see: mt feature list", .{input});
        const e = cat.find(key).?;
        try assign(ctx.arena, &features, key, try parseValue(ctx, e, mode, only_value));
    }
    if (mode != .off) {
        var changed = true;
        while (changed) {
            changed = false;
            const snapshot = try ctx.arena.dupe(mf.Feature, features.items);
            const temp: mf.Manifest = .{ .features = snapshot };
            for (snapshot) |f| {
                if (!f.value.enabled()) continue;
                const entry = cat.find(f.key) orelse continue;
                for (entry.requires) |need| {
                    const ne = cat.find(need) orelse continue;
                    const nv = cat.effective(ne, temp) orelse continue;
                    if (nv.enabled()) continue;
                    if (ne.blocked) |why| {
                        ui.err("dome.{s} cannot be on here: {s}", .{ ne.key, why });
                        return error.Failed;
                    }
                    if (!std.mem.eql(u8, ne.kind, "bool")) {
                        ui.err("dome.{s} needs dome.{s}; set it with: mt feature set {s} VALUE", .{ f.key, need, need });
                        return error.Failed;
                    }
                    try assign(ctx.arena, &features, need, .{ .flag = true });
                    changed = true;
                }
            }
        }
    }
    std.mem.sort(mf.Feature, features.items, {}, struct {
        fn lt(_: void, a: mf.Feature, b: mf.Feature) bool {
            return std.mem.order(u8, a.key, b.key) == .lt;
        }
    }.lt);
    var next = old;
    next.features = features.items;
    if (try catalog.problem(ctx.arena, cat, next)) |msg| {
        ui.err("{s}", .{msg});
        return error.Failed;
    }
    if (next.eql(old)) return ui.success("nothing to do, it is already that way", .{});
    const e = try mf.diff(ctx.arena, old, next);
    printFeatureDiff(ctx, e);
    if (ctx.dry_run) return ui.info("dry run, nothing changed", .{});
    if (ctx.stage) {
        try system.setStage(ctx, next);
        ui.success("staged; apply with: mt apply", .{});
        return;
    }
    if (!ctx.confirm("Apply the feature change?", .{})) return;
    try system.edit(ctx, e);
    ui.success("applied", .{});
}

fn parseValue(ctx: *const Ctx, e: catalog.Entry, mode: Mode, only_value: ?[]const u8) !mf.FeatureValue {
    if (std.mem.eql(u8, e.kind, "bool")) {
        return switch (mode) {
            .on => .{ .flag = true },
            .off => .{ .flag = false },
            .set => blk: {
                const text = only_value orelse return bad("dome.{s} needs a value", .{e.key});
                if (std.mem.eql(u8, text, "true") or std.mem.eql(u8, text, "on") or std.mem.eql(u8, text, "yes")) break :blk .{ .flag = true };
                if (std.mem.eql(u8, text, "false") or std.mem.eql(u8, text, "off") or std.mem.eql(u8, text, "no")) break :blk .{ .flag = false };
                return bad("dome.{s} is on or off, not '{s}'", .{ e.key, text });
            },
        };
    }
    const value = switch (mode) {
        .set => only_value orelse return bad("dome.{s} needs a value", .{e.key}),
        else => return bad("dome.{s} takes one of: {s}; use: mt feature set {s} VALUE", .{ e.key, try std.mem.join(ctx.arena, ", ", e.values), e.key }),
    };
    for (e.values) |allowed| if (std.mem.eql(u8, allowed, value)) return .{ .text = allowed };
    return bad("dome.{s} takes one of: {s}", .{ e.key, try std.mem.join(ctx.arena, ", ", e.values) });
}

pub fn change(ctx: *const Ctx, keys: []const []const u8, on: bool) !void {
    return changeKeys(ctx, keys, if (on) .on else .off, null);
}

pub fn assign(arena: std.mem.Allocator, items: *std.ArrayList(mf.Feature), key: []const u8, value: mf.FeatureValue) !void {
    for (items.items) |*f| if (std.mem.eql(u8, f.key, key)) {
        f.value = value;
        return;
    };
    try items.append(arena, .{ .key = key, .value = value });
}

pub fn printFeatureDiff(ctx: *const Ctx, e: mf.Edit) void {
    for (e.remove.features) |f| ui.plain("  - {s}  {s}", .{ f.key, mf.featureText(ctx.arena, f.value) catch "" });
    for (e.add.features) |f| ui.plain("  + {s}  {s}", .{ f.key, mf.featureText(ctx.arena, f.value) catch "" });
}

pub fn addon(ctx: *const Ctx, args: []const []const u8) !void {
    const cat = try loadCatalog(ctx);
    const verb = if (args.len == 0) "list" else args[0];
    if (std.mem.eql(u8, verb, "list") or std.mem.eql(u8, verb, "ls")) {
        const all = try rows(ctx, cat, try desired(ctx));
        var out_rows: std.ArrayList(Row) = .empty;
        for (all) |r| if (std.mem.startsWith(u8, r.key, "features.gaming")) try out_rows.append(ctx.arena, r);
        if (ctx.json) return writeJson(ctx, out_rows.items);
        var out: Out = .init(ctx);
        for (out_rows.items) |r| {
            const name = r.key["features.".len..];
            try out.styled(.bold, name, 28);
            const state = if (r.blocked != null) "blocked" else r.wanted;
            try out.styled(if (r.blocked != null) .yellow else if (std.mem.eql(u8, r.wanted, "true")) .green else .dim, state, 10);
            if (r.pending) try out.styled(.yellow, "pending", 10);
            if (r.overridden) try out.styled(.yellow, "overridden", 11);
            try out.print("{s}\n", .{r.description});
        }
        return out.flush();
    }
    if (!std.mem.eql(u8, verb, "add") and !std.mem.eql(u8, verb, "remove") and !std.mem.eql(u8, verb, "rm")) return bad("use: mt addon list | add NAME | remove NAME", .{});
    if (args.len < 2) return bad("which addon?  e.g.  mt addon {s} gaming", .{verb});
    var keys: std.ArrayList([]const u8) = .empty;
    for (args[1..]) |name| {
        const key = if (cat.find(name) != null) name else try ctx.path("features.{s}", .{name});
        if (cat.find(key) == null) return bad("there is no addon called '{s}'; see: mt addon list", .{name});
        if (!std.mem.startsWith(u8, key, "features.gaming")) return bad("'{s}' isn't an addon; use: mt feature {s} {s}", .{ name, if (std.mem.eql(u8, verb, "add")) "on" else "off", key });
        try keys.append(ctx.arena, key);
    }
    return changeKeys(ctx, keys.items, if (std.mem.eql(u8, verb, "add")) .on else .off, null);
}
