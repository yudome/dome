const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const files = @import("files.zig");
const mf = @import("manifest.zig");
const ui = @import("../ui/mod.zig");

pub const Entry = struct {
    key: []const u8,
    title: []const u8 = "",
    description: []const u8 = "",
    kind: []const u8 = "bool",
    values: []const []const u8 = &.{},
    default: std.json.Value = .null,
    value: std.json.Value = .null,
    requires: []const []const u8 = &.{},
    restart: []const u8 = "none",
    blocked: ?[]const u8 = null,
    chosen: bool = false,
    overridden: bool = false,
};

pub const Catalog = struct {
    edition: []const u8 = "",
    features: []const Entry = &.{},

    pub fn find(self: Catalog, key: []const u8) ?Entry {
        for (self.features) |e| if (std.mem.eql(u8, e.key, key)) return e;
        return null;
    }

    pub fn canonical(self: Catalog, input: []const u8) ?[]const u8 {
        if (self.find(input) != null) return self.find(input).?.key;
        const prefixed = std.fmt.allocPrint(std.heap.page_allocator, "features.{s}", .{input}) catch return null;
        defer std.heap.page_allocator.free(prefixed);
        if (self.find(prefixed)) |e| return e.key;
        if (std.mem.startsWith(u8, input, "features.")) {
            const rest = input["features.".len..];
            if (self.find(rest)) |e| return e.key;
        }
        return null;
    }

    pub fn effective(self: Catalog, e: Entry, m: mf.Manifest) ?mf.FeatureValue {
        _ = self;
        if (m.feature(e.key)) |v| return v;
        const raw = if (e.chosen) e.default else e.value;
        return fromJson(raw);
    }

    pub fn enabled(self: Catalog, key: []const u8, m: mf.Manifest) bool {
        const e = self.find(key) orelse return false;
        const v = self.effective(e, m) orelse return false;
        return v.enabled();
    }
};

fn fromJson(v: std.json.Value) ?mf.FeatureValue {
    return switch (v) {
        .bool => |b| .{ .flag = b },
        .string => |s| .{ .text = s },
        else => null,
    };
}

fn field(obj: std.json.ObjectMap, key: []const u8) ?std.json.Value {
    return obj.get(key);
}

fn textOf(v: ?std.json.Value) ?[]const u8 {
    const x = v orelse return null;
    return switch (x) {
        .string => |s| s,
        else => null,
    };
}

fn boolOf(v: ?std.json.Value) bool {
    const x = v orelse return false;
    return switch (x) {
        .bool => |b| b,
        else => false,
    };
}

fn strList(arena: std.mem.Allocator, v: ?std.json.Value) ![]const []const u8 {
    const x = v orelse return &.{};
    const arr = switch (x) {
        .array => |a| a.items,
        else => return &.{},
    };
    var out: std.ArrayList([]const u8) = .empty;
    for (arr) |item| switch (item) {
        .string => |s| try out.append(arena, s),
        else => {},
    };
    return out.items;
}

pub fn parse(arena: std.mem.Allocator, text: []const u8) !Catalog {
    const root = try std.json.parseFromSliceLeaky(std.json.Value, arena, text, .{ .allocate = .alloc_always });
    const obj = switch (root) {
        .object => |o| o,
        else => return error.BadCatalog,
    };
    const arr = switch (field(obj, "features") orelse return error.BadCatalog) {
        .array => |a| a.items,
        else => return error.BadCatalog,
    };
    var features: std.ArrayList(Entry) = .empty;
    for (arr) |item| {
        const o = switch (item) {
            .object => |m| m,
            else => return error.BadCatalog,
        };
        const key = textOf(field(o, "key")) orelse return error.BadCatalog;
        try features.append(arena, .{
            .key = key,
            .title = textOf(field(o, "title")) orelse "",
            .description = textOf(field(o, "description")) orelse "",
            .kind = textOf(field(o, "type")) orelse "bool",
            .values = try strList(arena, field(o, "values")),
            .default = field(o, "default") orelse .null,
            .value = field(o, "value") orelse .null,
            .requires = try strList(arena, field(o, "requires")),
            .restart = textOf(field(o, "restart")) orelse "none",
            .blocked = textOf(field(o, "blocked")),
            .chosen = boolOf(field(o, "chosen")),
            .overridden = boolOf(field(o, "overridden")),
        });
    }
    return .{ .edition = textOf(field(obj, "edition")) orelse "", .features = features.items };
}

pub fn load(ctx: *const Ctx) !?Catalog {
    const path = try ctx.path("{s}/catalog.json", .{ctx.etc});
    const text = try files.read(ctx, path) orelse return null;
    return parse(ctx.arena, text) catch {
        ui.err("{s} isn't a valid feature catalog; the Dome module writes it", .{path});
        return error.Failed;
    };
}

fn typeProblem(arena: std.mem.Allocator, e: Entry, value: mf.FeatureValue) !?[]const u8 {
    if (std.mem.eql(u8, e.kind, "bool")) {
        if (value != .flag) return try std.fmt.allocPrint(arena, "dome.{s} is on or off, not a value", .{e.key});
        return null;
    }
    if (value != .text) return try std.fmt.allocPrint(arena, "dome.{s} takes one of: {s}", .{ e.key, try std.mem.join(arena, ", ", e.values) });
    if (e.values.len > 0) {
        for (e.values) |allowed| if (std.mem.eql(u8, allowed, value.text)) return null;
        return try std.fmt.allocPrint(arena, "dome.{s} takes one of: {s}", .{ e.key, try std.mem.join(arena, ", ", e.values) });
    }
    return null;
}

pub fn problem(arena: std.mem.Allocator, cat: Catalog, m: mf.Manifest) !?[]const u8 {
    for (m.features) |f| {
        const e = cat.find(f.key) orelse return try std.fmt.allocPrint(arena, "malta: unknown feature '{s}'; run: mt feature list", .{f.key});
        if (try typeProblem(arena, e, f.value)) |msg| return msg;
        if (e.blocked) |why| {
            if (f.value.enabled()) return try std.fmt.allocPrint(arena, "dome.{s} cannot be on here: {s}", .{ e.key, why });
        }
    }
    for (cat.features) |e| {
        const value = cat.effective(e, m) orelse continue;
        if (!value.enabled()) continue;
        if (e.blocked) |why| if (m.feature(e.key) != null) return try std.fmt.allocPrint(arena, "dome.{s} cannot be on here: {s}", .{ e.key, why });
        for (e.requires) |need| {
            if (!cat.enabled(need, m)) return try std.fmt.allocPrint(arena, "dome.{s} needs dome.{s}", .{ e.key, need });
        }
    }
    return null;
}

pub fn problemFor(ctx: *const Ctx, m: mf.Manifest) !?[]const u8 {
    const cat = try load(ctx) orelse return null;
    return problem(ctx.arena, cat, m);
}

pub fn validate(ctx: *const Ctx, m: mf.Manifest) !void {
    const cat = try load(ctx) orelse return;
    if (try problem(ctx.arena, cat, m)) |msg| {
        ui.err("{s}", .{msg});
        return error.Failed;
    }
}

pub fn describeValue(arena: std.mem.Allocator, v: mf.FeatureValue) ![]const u8 {
    return mf.featureText(arena, v);
}

test "a catalog reads and checks values and requirements" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const cat = try parse(a,
        \\{"version":1,"edition":"agent","features":[
        \\{"key":"desktop","title":"Desktop","description":"gui","type":"bool","values":[],"default":false,"value":false,"requires":[],"restart":"reboot","blocked":null,"chosen":false},
        \\{"key":"features.gaming","title":"Gaming","type":"bool","values":[],"default":false,"value":false,"requires":["desktop"],"restart":"none","blocked":null,"chosen":false},
        \\{"key":"features.gaming.steam","title":"Steam","type":"bool","values":[],"default":false,"value":false,"requires":["features.gaming"],"restart":"none","blocked":null,"chosen":false},
        \\{"key":"performance.kernel","title":"Kernel","type":"choice","values":["cachyos","stock"],"default":"cachyos","value":"cachyos","requires":[],"restart":"reboot","blocked":null,"chosen":false}
        \\]}
    );
    try std.testing.expectEqualStrings("features.gaming", cat.canonical("gaming").?);
    try std.testing.expectEqualStrings("desktop", cat.canonical("desktop").?);
    try std.testing.expect(cat.canonical("nope") == null);
    try std.testing.expect((try problem(a, cat, .{})).len == 0);
    try std.testing.expect((try problem(a, cat, .{ .features = &.{.{ .key = "nope", .value = .{ .flag = true } }} })) != null);
    try std.testing.expect((try problem(a, cat, .{ .features = &.{.{ .key = "features.gaming", .value = .{ .text = "x" } }} })) != null);
    try std.testing.expect((try problem(a, cat, .{ .features = &.{ .{ .key = "features.gaming", .value = .{ .flag = true } }, .{ .key = "desktop", .value = .{ .flag = true } } } })) == null);
    try std.testing.expect((try problem(a, cat, .{ .features = &.{.{ .key = "features.gaming", .value = .{ .flag = true } }} })) != null);
    try std.testing.expect((try problem(a, cat, .{ .features = &.{.{ .key = "performance.kernel", .value = .{ .text = "v9" } }} })) != null);
}
