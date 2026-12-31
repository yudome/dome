const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const files = @import("files.zig");
const mf = @import("manifest.zig");
const ui = @import("../ui/mod.zig");

pub const Entry = struct {
    key: []const u8,
    title: []const u8 = "",
    description: []const u8 = "",
    type: []const u8 = "bool",
    values: []const []const u8 = &.{},
    default: mf.FeatureValue = .{ .flag = false },
    value: mf.FeatureValue = .{ .flag = false },
    requires: []const []const u8 = &.{},
    restart: []const u8 = "none",
    blocked: ?[]const u8 = null,
    chosen: bool = false,
    overridden: bool = false,

    pub fn effective(self: Entry, m: mf.Manifest) mf.FeatureValue {
        return m.feature(self.key) orelse if (self.chosen) self.default else self.value;
    }

    pub fn isBool(self: Entry) bool {
        return std.mem.eql(u8, self.type, "bool");
    }
};

pub const Catalog = struct {
    features: []const Entry,

    pub fn find(self: Catalog, key: []const u8) ?Entry {
        for (self.features) |e| if (std.mem.eql(u8, e.key, key)) return e;
        return null;
    }

    pub fn named(self: Catalog, input: []const u8) ?Entry {
        if (self.find(input)) |e| return e;
        for (self.features) |e| if (std.mem.cutPrefix(u8, e.key, "features.")) |short| if (std.mem.eql(u8, short, input)) return e;
        return null;
    }

    pub fn enabled(self: Catalog, key: []const u8, m: mf.Manifest) bool {
        const e = self.find(key) orelse return false;
        return e.effective(m).enabled();
    }
};

fn parse(arena: std.mem.Allocator, text: []const u8) !Catalog {
    return std.json.parseFromSliceLeaky(Catalog, arena, text, .{ .ignore_unknown_fields = true, .allocate = .alloc_always });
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
    if (e.isBool()) return if (value == .flag) null else try std.fmt.allocPrint(arena, "dome.{s} is on or off, not a value", .{e.key});
    if (value == .text and (e.values.len == 0 or mf.contains(e.values, value.text))) return null;
    return try std.fmt.allocPrint(arena, "dome.{s} takes one of: {s}", .{ e.key, try std.mem.join(arena, ", ", e.values) });
}

fn problem(arena: std.mem.Allocator, cat: Catalog, m: mf.Manifest) !?[]const u8 {
    for (m.features) |f| {
        const e = cat.find(f.key) orelse return try std.fmt.allocPrint(arena, "malta: unknown feature '{s}'; run: mt feature list", .{f.key});
        if (try typeProblem(arena, e, f.value)) |msg| return msg;
        if (e.blocked) |why| if (f.value.enabled()) return try std.fmt.allocPrint(arena, "dome.{s} cannot be on here: {s}", .{ e.key, why });
    }
    for (cat.features) |e| if (e.effective(m).enabled()) for (e.requires) |need| {
        if (!cat.enabled(need, m)) return try std.fmt.allocPrint(arena, "dome.{s} needs dome.{s}", .{ e.key, need });
    };
    return null;
}

pub fn validate(ctx: *const Ctx, m: mf.Manifest) !void {
    const cat = try load(ctx) orelse return;
    if (try problem(ctx.arena, cat, m)) |msg| {
        ui.err("{s}", .{msg});
        return error.Failed;
    }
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
        \\{"key":"performance.kernel","title":"Kernel","type":"choice","values":["zen","stock"],"default":"zen","value":"zen","requires":[],"restart":"reboot","blocked":null,"chosen":false}
        \\]}
    );
    try std.testing.expectEqualStrings("features.gaming", cat.named("gaming").?.key);
    try std.testing.expectEqualStrings("desktop", cat.named("desktop").?.key);
    try std.testing.expect(cat.named("nope") == null);
    try std.testing.expect((try problem(a, cat, .{})) == null);
    try std.testing.expect((try problem(a, cat, .{ .features = &.{.{ .key = "nope", .value = .{ .flag = true } }} })) != null);
    try std.testing.expect((try problem(a, cat, .{ .features = &.{.{ .key = "features.gaming", .value = .{ .text = "x" } }} })) != null);
    try std.testing.expect((try problem(a, cat, .{ .features = &.{ .{ .key = "features.gaming", .value = .{ .flag = true } }, .{ .key = "desktop", .value = .{ .flag = true } } } })) == null);
    try std.testing.expect((try problem(a, cat, .{ .features = &.{.{ .key = "features.gaming", .value = .{ .flag = true } }} })) != null);
    try std.testing.expect((try problem(a, cat, .{ .features = &.{.{ .key = "performance.kernel", .value = .{ .text = "v9" } }} })) != null);
}
