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
            switch (f.value) {
                .flag => |b| try jw.write(b),
                .text => |text| try jw.write(text),
            }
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
    var out: Manifest = .{};
    const version_value = obj.get("version") orelse return error.BadManifest;
    const version_number = switch (version_value) {
        .integer => |n| n,
        else => return error.BadManifest,
    };
    if (version_number < 0) return error.BadManifest;
    out.version = @intCast(version_number);
    if (out.version > version) return error.NewerManifest;
    var it = obj.iterator();
    while (it.next()) |entry| {
        const key = entry.key_ptr.*;
        const value = entry.value_ptr.*;
        if (std.mem.eql(u8, key, "version")) continue else if (std.mem.eql(u8, key, "packages")) {
            out.packages = try strings(arena, value, null);
        } else if (std.mem.eql(u8, key, "flatpaks")) {
            out.flatpaks = try strings(arena, value, null);
        } else if (std.mem.eql(u8, key, "features")) {
            out.features = try features(arena, value);
        } else return error.BadManifest;
    }
    if (out.version != version) return error.BadManifest;
    try check(out);
    return out;
}

fn strings(arena: Allocator, value: std.json.Value, check_kind: ?Kind) Error![]const []const u8 {
    const list = switch (value) {
        .array => |a| a.items,
        else => return error.BadManifest,
    };
    const out = try arena.alloc([]const u8, list.len);
    for (list, out) |item, *dest| {
        const s = switch (item) {
            .string => |s| s,
            else => return error.BadManifest,
        };
        if (check_kind) |k| if (!valid(k, s)) return error.BadManifest;
        dest.* = s;
    }
    return out;
}

fn features(arena: Allocator, value: std.json.Value) Error![]const Feature {
    const map = switch (value) {
        .object => |o| o,
        else => return error.BadManifest,
    };
    var list: std.ArrayList(Feature) = .empty;
    var it = map.iterator();
    while (it.next()) |entry| {
        const key = entry.key_ptr.*;
        if (!validFeatureKey(key)) return error.BadManifest;
        const fv: FeatureValue = switch (entry.value_ptr.*) {
            .bool => |b| .{ .flag = b },
            .string => |s| blk: {
                if (!validFeatureText(s)) return error.BadManifest;
                break :blk .{ .text = s };
            },
            else => return error.BadManifest,
        };
        try list.append(arena, .{ .key = key, .value = fv });
    }
    sort(list.items);
    return list.items;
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

pub fn check(m: Manifest) error{ NewerManifest, BadManifest }!void {
    if (m.version > version) return error.NewerManifest;
    if (m.version != version) return error.BadManifest;
    for (std.enums.values(Kind)) |k| for (m.get(k)) |n| if (!valid(k, n)) return error.BadManifest;
    for (m.features) |f| {
        if (!validFeatureKey(f.key)) return error.BadManifest;
        switch (f.value) {
            .flag => {},
            .text => |s| if (!validFeatureText(s)) return error.BadManifest,
        }
    }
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
    if (m.features.len == 0) {
        try w.writeAll("{}");
    } else {
        try w.writeAll("{\n");
        for (m.features, 0..) |f, i| {
            try w.writeAll("    ");
            try std.json.Stringify.encodeJsonString(f.key, .{}, w);
            try w.writeAll(": ");
            try writeValue(w, f.value);
            try w.print("{s}\n", .{if (i + 1 < m.features.len) "," else ""});
        }
        try w.writeAll("  }");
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

fn writeValue(w: *Io.Writer, value: FeatureValue) !void {
    switch (value) {
        .flag => |b| try w.writeAll(if (b) "true" else "false"),
        .text => |s| try std.json.Stringify.encodeJsonString(s, .{}, w),
    }
}

pub fn featureText(arena: Allocator, value: FeatureValue) ![]const u8 {
    return switch (value) {
        .flag => |b| if (b) "true" else "false",
        .text => |s| try std.fmt.allocPrint(arena, "{s}", .{s}),
    };
}

pub fn contains(list: []const []const u8, name: []const u8) bool {
    for (list) |n| if (std.mem.eql(u8, n, name)) return true;
    return false;
}

pub const Edit = struct {
    add: Manifest = .{},
    remove: Manifest = .{},
    set: []const Feature = &.{},
    unset: []const []const u8 = &.{},

    pub fn isEmpty(self: Edit) bool {
        return self.add.isEmpty() and self.remove.isEmpty() and self.set.len == 0 and self.unset.len == 0;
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
        for (m.features) |f| {
            if (self.find(f.key)) |next| {
                try out.append(arena, next);
                continue;
            }
            if (self.gone(f.key)) continue;
            try out.append(arena, f);
        }
        for (self.set) |f| if (m.feature(f.key) == null) try out.append(arena, f);
        for (self.add.features) |f| if (m.feature(f.key) == null) {
            var known = false;
            for (self.set) |x| if (std.mem.eql(u8, x.key, f.key)) {
                known = true;
            };
            for (out.items) |x| if (std.mem.eql(u8, x.key, f.key)) {
                known = true;
            };
            if (!known) try out.append(arena, f);
        };
        sort(out.items);
        return out.items;
    }

    fn find(self: Edit, key: []const u8) ?Feature {
        for (self.set) |f| if (std.mem.eql(u8, f.key, key)) return f;
        for (self.add.features) |f| if (std.mem.eql(u8, f.key, key)) return f;
        return null;
    }

    fn gone(self: Edit, key: []const u8) bool {
        if (contains(self.unset, key)) return true;
        for (self.remove.features) |f| if (std.mem.eql(u8, f.key, key)) return true;
        return false;
    }
};

pub fn diff(arena: Allocator, from: Manifest, to: Manifest) !Edit {
    var add = try minus(arena, to, from);
    var remove = try minus(arena, from, to);
    var added: std.ArrayList(Feature) = .empty;
    var gone: std.ArrayList(Feature) = .empty;
    for (to.features) |f| {
        const old = from.feature(f.key);
        if (old == null or !old.?.eql(f.value)) try added.append(arena, f);
    }
    for (from.features) |f| {
        const now = to.feature(f.key);
        if (now == null or !now.?.eql(f.value)) try gone.append(arena, f);
    }
    sort(added.items);
    sort(gone.items);
    add.features = added.items;
    remove.features = gone.items;
    return .{ .add = add, .remove = remove };
}

fn minus(arena: Allocator, a: Manifest, b: Manifest) !Manifest {
    var out: Manifest = .{};
    inline for (comptime std.enums.values(Kind)) |k| {
        var left: std.ArrayList([]const u8) = .empty;
        for (a.get(k)) |n| if (!contains(b.get(k), n)) try left.append(arena, n);
        @field(out, @tagName(k)) = left.items;
    }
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
    const e: Edit = .{ .add = .{ .packages = &.{ "c", "b" } }, .remove = .{ .packages = &.{"a"} }, .set = &.{.{ .key = "features.gaming.steam", .value = .{ .flag = true } }} };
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
    try check(m);
}

test "parse never accepts an invalid manifest" {
    try t.fuzz({}, fuzzParse, .{ .corpus = &.{"{\"version\":1,\"packages\":[\"a\"]}"} });
}
