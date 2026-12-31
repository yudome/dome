const std = @import("std");
const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const version = 1;
pub const max_bytes = 1 << 20;

pub const Kind = enum { packages, flatpaks };

pub const FeatureValue = union(enum) {
    flag: bool,
    text: []const u8,

    pub fn eql(a: FeatureValue, b: FeatureValue) bool {
        return switch (a) {
            .flag => |x| b == .flag and b.flag == x,
            .text => |x| b == .text and std.mem.eql(u8, b.text, x),
        };
    }

    pub fn enabled(self: FeatureValue) bool {
        return switch (self) {
            .flag => |x| x,
            .text => |x| x.len > 0 and !std.mem.eql(u8, x, "off") and !std.mem.eql(u8, x, "none"),
        };
    }

    pub fn string(self: FeatureValue) []const u8 {
        return switch (self) {
            .flag => |x| if (x) "true" else "false",
            .text => |x| x,
        };
    }

    pub fn jsonStringify(self: FeatureValue, jw: anytype) !void {
        switch (self) {
            inline else => |x| try jw.write(x),
        }
    }

    pub fn jsonParse(arena: Allocator, source: anytype, options: std.json.ParseOptions) !FeatureValue {
        return fromJson(try std.json.innerParse(std.json.Value, arena, source, options)) orelse error.UnexpectedToken;
    }

    fn fromJson(value: std.json.Value) ?FeatureValue {
        return switch (value) {
            .bool => |x| .{ .flag = x },
            .string => |x| .{ .text = x },
            else => null,
        };
    }
};

pub const Feature = struct {
    key: []const u8,
    value: FeatureValue,
};

pub const Manifest = struct {
    version: u32 = version,
    packages: []const []const u8 = &.{},
    flatpaks: []const []const u8 = &.{},
    features: []const Feature = &.{},

    pub fn get(self: Manifest, kind: Kind) []const []const u8 {
        return switch (kind) {
            inline else => |k| @field(self, @tagName(k)),
        };
    }

    pub fn feature(self: Manifest, key: []const u8) ?FeatureValue {
        for (self.features) |f| if (std.mem.eql(u8, f.key, key)) return f.value;
        return null;
    }

    pub fn jsonStringify(self: Manifest, jw: anytype) !void {
        try jw.beginObject();
        try jw.objectField("version");
        try jw.write(self.version);
        try jw.objectField("packages");
        try jw.write(self.packages);
        try jw.objectField("flatpaks");
        try jw.write(self.flatpaks);
        try jw.objectField("features");
        try jw.beginObject();
        for (self.features) |f| {
            try jw.objectField(f.key);
            try jw.write(f.value);
        }
        try jw.endObject();
        try jw.endObject();
    }

    pub fn eql(a: Manifest, b: Manifest) bool {
        if (a.version != b.version or a.features.len != b.features.len) return false;
        for (std.enums.values(Kind)) |k| {
            if (a.get(k).len != b.get(k).len) return false;
            for (a.get(k), b.get(k)) |x, y| if (!std.mem.eql(u8, x, y)) return false;
        }
        for (a.features) |f| {
            const other = b.feature(f.key) orelse return false;
            if (!f.value.eql(other)) return false;
        }
        return true;
    }

    pub fn isEmpty(self: Manifest) bool {
        return self.packages.len + self.flatpaks.len + self.features.len == 0;
    }
};

pub const Error = error{ NewerManifest, BadManifest, OutOfMemory };

pub fn parse(arena: Allocator, text: []const u8) Error!Manifest {
    if (text.len > max_bytes) return error.BadManifest;
    const root = std.json.parseFromSliceLeaky(std.json.Value, arena, text, .{ .allocate = .alloc_always }) catch |e| return only(e);
    return fromValue(arena, root);
}

pub fn fromValue(arena: Allocator, root: std.json.Value) Error!Manifest {
    const obj = switch (root) {
        .object => |o| o,
        else => return error.BadManifest,
    };
    const number = switch (obj.get("version") orelse return error.BadManifest) {
        .integer => |n| n,
        else => return error.BadManifest,
    };
    if (number > version) return error.NewerManifest;
    if (number != version) return error.BadManifest;
    var out: Manifest = .{};
    var it = obj.iterator();
    while (it.next()) |entry| {
        const key = entry.key_ptr.*;
        const value = entry.value_ptr.*;
        if (std.mem.eql(u8, key, "version")) continue;
        if (std.mem.eql(u8, key, "packages")) {
            out.packages = try strings(arena, value);
        } else if (std.mem.eql(u8, key, "flatpaks")) {
            out.flatpaks = try strings(arena, value);
        } else if (std.mem.eql(u8, key, "features")) {
            out.features = try features(arena, value);
        } else return error.BadManifest;
    }
    if (!sound(out)) return error.BadManifest;
    return out;
}

fn strings(arena: Allocator, value: std.json.Value) Error![]const []const u8 {
    return std.json.parseFromValueLeaky([]const []const u8, arena, value, .{}) catch |e| return only(e);
}

fn features(arena: Allocator, value: std.json.Value) Error![]const Feature {
    const map = switch (value) {
        .object => |o| o,
        else => return error.BadManifest,
    };
    const list = try arena.alloc(Feature, map.count());
    for (map.keys(), map.values(), list) |key, v, *f| f.* = .{ .key = key, .value = FeatureValue.fromJson(v) orelse return error.BadManifest };
    sort(list);
    return list;
}

fn sort(list: []Feature) void {
    std.mem.sort(Feature, list, {}, struct {
        fn lt(_: void, a: Feature, b: Feature) bool {
            return std.mem.order(u8, a.key, b.key) == .lt;
        }
    }.lt);
}

fn only(e: anyerror) Error {
    return if (e == error.OutOfMemory) error.OutOfMemory else error.BadManifest;
}

fn sound(m: Manifest) bool {
    for (std.enums.values(Kind)) |k| for (m.get(k)) |n| if (!valid(k, n)) return false;
    for (m.features) |f| if (!validFeatureKey(f.key) or f.value == .text and !validFeatureText(f.value.text)) return false;
    return true;
}

pub fn valid(kind: Kind, name: []const u8) bool {
    return switch (kind) {
        .packages => validPackage(name),
        .flatpaks => validFlatpak(name),
    };
}

pub fn validPackage(name: []const u8) bool {
    if (name.len > 200) return false;
    var parts = std.mem.splitScalar(u8, name, '.');
    var first = true;
    while (parts.next()) |p| : (first = false) {
        if (p.len == 0 or !(std.ascii.isAlphabetic(p[0]) or p[0] == '_' or (!first and std.ascii.isDigit(p[0])))) return false;
        for (p[1..]) |c| if (!(std.ascii.isAlphanumeric(c) or c == '_' or c == '+' or c == '-')) return false;
    }
    return true;
}

pub fn validFlatpak(id: []const u8) bool {
    if (id.len > 255) return false;
    var parts = std.mem.splitScalar(u8, id, '.');
    var n: usize = 0;
    while (parts.next()) |p| : (n += 1) {
        if (p.len == 0 or !(std.ascii.isAlphabetic(p[0]) or p[0] == '_')) return false;
        for (p[1..]) |c| if (!(std.ascii.isAlphanumeric(c) or c == '_' or c == '-')) return false;
    }
    return n >= 3;
}

pub fn validFeatureKey(key: []const u8) bool {
    if (key.len == 0 or key.len > 120) return false;
    var parts = std.mem.splitScalar(u8, key, '.');
    var n: usize = 0;
    while (parts.next()) |p| : (n += 1) {
        if (p.len == 0 or p.len > 63 or !(std.ascii.isAlphabetic(p[0]) or p[0] == '_')) return false;
        for (p[1..]) |c| if (!(std.ascii.isAlphanumeric(c) or c == '_' or c == '-')) return false;
    }
    return n >= 1;
}

fn validFeatureText(s: []const u8) bool {
    if (s.len == 0 or s.len > 120) return false;
    for (s) |c| if (c < 0x20 or c == 0x7f) return false;
    return true;
}

pub fn format(arena: Allocator, m: Manifest) ![]const u8 {
    var out: Io.Writer.Allocating = try .initCapacity(arena, 256);
    const w = &out.writer;
    try w.writeAll("{\n  \"version\": ");
    try w.print("{d}", .{m.version});
    try w.writeAll(",\n  \"packages\": ");
    try writeList(w, m.packages);
    try w.writeAll(",\n  \"flatpaks\": ");
    try writeList(w, m.flatpaks);
    try w.writeAll(",\n  \"features\": ");
    if (m.features.len == 0) try w.writeAll("{}") else {
        for (m.features, 0..) |f, i| {
            try w.print("{s}\n    {f}: {f}", .{ if (i == 0) "{" else ",", std.json.fmt(f.key, .{}), std.json.fmt(f.value, .{}) });
        }
        try w.writeAll("\n  }");
    }
    try w.writeAll("\n}\n");
    return out.written();
}

fn writeList(w: *Io.Writer, list: []const []const u8) !void {
    try w.writeByte('[');
    for (list, 0..) |s, i| {
        if (i > 0) try w.writeAll(", ");
        try std.json.Stringify.encodeJsonString(s, .{}, w);
    }
    try w.writeByte(']');
}

pub fn contains(list: []const []const u8, name: []const u8) bool {
    for (list) |n| if (std.mem.eql(u8, n, name)) return true;
    return false;
}

pub const Edit = struct {
    add: Manifest = .{},
    remove: Manifest = .{},

    pub fn isEmpty(self: Edit) bool {
        return self.add.isEmpty() and self.remove.isEmpty();
    }

    pub fn apply(self: Edit, arena: Allocator, m: Manifest) !Manifest {
        return .{
            .packages = try self.one(arena, m, .packages),
            .flatpaks = try self.one(arena, m, .flatpaks),
            .features = try self.features(arena, m),
        };
    }

    fn one(self: Edit, arena: Allocator, m: Manifest, kind: Kind) ![]const []const u8 {
        var out: std.ArrayList([]const u8) = .empty;
        for (m.get(kind)) |n| if (!contains(self.remove.get(kind), n) and !contains(out.items, n)) try out.append(arena, n);
        for (self.add.get(kind)) |n| if (!contains(out.items, n)) try out.append(arena, n);
        return out.items;
    }

    fn features(self: Edit, arena: Allocator, m: Manifest) ![]const Feature {
        var out: std.ArrayList(Feature) = .empty;
        for (m.features) |f| if (self.add.feature(f.key) == null and self.remove.feature(f.key) == null) try out.append(arena, f);
        try out.appendSlice(arena, self.add.features);
        sort(out.items);
        return out.items;
    }
};

pub fn diff(arena: Allocator, from: Manifest, to: Manifest) !Edit {
    return .{ .add = try minus(arena, to, from), .remove = try minus(arena, from, to) };
}

pub fn minus(arena: Allocator, a: Manifest, b: Manifest) !Manifest {
    var out: Manifest = .{};
    inline for (comptime std.enums.values(Kind)) |k| {
        var left: std.ArrayList([]const u8) = .empty;
        for (a.get(k)) |n| if (!contains(b.get(k), n)) try left.append(arena, n);
        @field(out, @tagName(k)) = left.items;
    }
    var left: std.ArrayList(Feature) = .empty;
    for (a.features) |f| if (b.feature(f.key)) |v| {
        if (!v.eql(f.value)) try left.append(arena, f);
    } else try left.append(arena, f);
    out.features = left.items;
    return out;
}

const t = std.testing;

test validPackage {
    for ([_][]const u8{ "ripgrep", "nerd-fonts.meslo-lg", "_7zz", "libstdc++5", "nodePackages.3x", "gtk_4" }) |n| try t.expect(validPackage(n));
    for ([_][]const u8{ "", ".", "a.", ".a", "a..b", "7zip", "hello; rm", "a b", "a\nb", "${x}", "a\"", "-y", "a/b", "é", "a^out" }) |n| try t.expect(!validPackage(n));
}

test validFlatpak {
    for ([_][]const u8{ "org.gimp.GIMP", "io.github._0xzer0x.qurancompanion", "com.a-b.C" }) |n| try t.expect(validFlatpak(n));
    for ([_][]const u8{ "gimp", "org.gimp", "org..gimp", "org.gimp.GIMP//stable", "org.gimp.7", "--user.a.b", "org.gimp.GIMP " }) |n| try t.expect(!validFlatpak(n));
}

test "feature keys and values are checked as data" {
    for ([_][]const u8{ "features.gaming.steam", "desktop", "performance.scheduler", "features.harnesses.claude" }) |n| try t.expect(validFeatureKey(n));
    for ([_][]const u8{ "", "a..b", ".a", "a.", "a b", "a;b", "$x", "a\n" }) |n| try t.expect(!validFeatureKey(n));
    try t.expect(validFeatureKey("x") and !validFeatureText("a\nb"));
}

test parse {
    var arena: std.heap.ArenaAllocator = .init(t.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const m = try parse(a, "{\"version\":1,\"packages\":[\"hello\"],\"features\":{\"features.gaming\":true,\"performance.scheduler\":\"scx_lavd\"}}");
    try t.expectEqualStrings("hello", m.packages[0]);
    try t.expect(m.features.len == 2);
    const again = try parse(a, try format(a, m));
    try t.expect(again.eql(m));
    try t.expectError(error.NewerManifest, parse(a, "{\"version\":2,\"services\":[]}"));
    for ([_][]const u8{ "", "[]", "{}", "{\"version\":0}", "{\"version\":1,\"extra\":[]}", "{\"version\":1,\"packages\":[\"a;b\"]}", "{\"version\":1,\"packages\":[1]}", "{\"version\":1,\"features\":{\"bad key\":true}}", "{\"version\":1,\"features\":{\"features.gaming\":1}}", "{\"version\":1,\"addons\":[\"gaming\"]}", "{\"version\":1}x" }) |bad|
        try t.expectError(error.BadManifest, parse(a, bad));
}

test Edit {
    var arena: std.heap.ArenaAllocator = .init(t.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const from: Manifest = .{ .packages = &.{ "a", "b" }, .features = &.{.{ .key = "features.gaming", .value = .{ .flag = true } }} };
    const e: Edit = .{ .add = .{ .packages = &.{ "c", "b" }, .features = &.{.{ .key = "features.gaming.steam", .value = .{ .flag = true } }} }, .remove = .{ .packages = &.{"a"} } };
    const to = try e.apply(a, from);
    try t.expect(to.eql(.{ .packages = &.{ "b", "c" }, .features = &.{ .{ .key = "features.gaming", .value = .{ .flag = true } }, .{ .key = "features.gaming.steam", .value = .{ .flag = true } } } }));
    const d = try diff(a, from, to);
    try t.expect(d.add.eql(.{ .packages = &.{"c"}, .features = &.{.{ .key = "features.gaming.steam", .value = .{ .flag = true } }} }));
    try t.expect(d.remove.eql(.{ .packages = &.{"a"} }));
    try t.expect((try diff(a, to, to)).isEmpty());
    try t.expect((try d.apply(a, from)).eql(to));
}

fn fuzzParse(_: void, smith: *t.Smith) anyerror!void {
    var buf: [512]u8 = undefined;
    const len = smith.slice(&buf);
    var arena: std.heap.ArenaAllocator = .init(t.allocator);
    defer arena.deinit();
    const m = parse(arena.allocator(), buf[0..len]) catch return;
    try t.expect(sound(m));
}

test "parse never accepts an invalid manifest" {
    try t.fuzz({}, fuzzParse, .{ .corpus = &.{"{\"version\":1,\"packages\":[\"a\"]}"} });
}
