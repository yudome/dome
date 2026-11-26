const std = @import("std");
const Allocator = std.mem.Allocator;
const eql = std.mem.eql;

pub const Error = error{ InvalidType, Malformed, TypeMismatch, OutOfRange };

pub const Value = struct {
    type: []const u8,
    data: []const u8,

    pub fn len(v: Value) Error!usize {
        try v.check();
        const d = v.data;
        switch (v.type[0]) {
            'a' => {
                if ((try scan(v.type[1..], 0)).fixed) |f| return if (d.len % f != 0) error.Malformed else d.len / f;
                const fr = try table(d);
                return (d.len - fr.start) / fr.size;
            },
            'm' => return @intFromBool(d.len > 0),
            'v' => return 1,
            '(', '{' => {
                var n: usize = 0;
                var p: usize = 1;
                while (!closes(v.type[p])) : (n += 1) p += (try scan(v.type[p..], 0)).len;
                return n;
            },
            else => return error.TypeMismatch,
        }
    }

    pub fn child(v: Value, i: usize) Error!Value {
        try v.check();
        const d = v.data;
        switch (v.type[0]) {
            'a' => {
                const et = v.type[1..];
                const e = try scan(et, 0);
                if (e.fixed) |f| {
                    if (d.len % f != 0) return error.Malformed;
                    if (i >= d.len / f) return error.OutOfRange;
                    return .{ .type = et, .data = d[i * f ..][0..f] };
                }
                const fr = try table(d);
                if (i >= (d.len - fr.start) / fr.size) return error.OutOfRange;
                const end = try offset(d, fr.start + i * fr.size, fr.size);
                const start = if (i == 0) 0 else std.mem.alignForward(usize, try offset(d, fr.start + (i - 1) * fr.size, fr.size), e.alignment);
                if (start > end or end > fr.start) return error.Malformed;
                return .{ .type = et, .data = d[start..end] };
            },
            'm' => {
                if (i > 0 or d.len == 0) return error.OutOfRange;
                const et = v.type[1..];
                if ((try scan(et, 0)).fixed != null) return .{ .type = et, .data = d };
                if (d[d.len - 1] != 0) return error.Malformed;
                return .{ .type = et, .data = d[0 .. d.len - 1] };
            },
            'v' => {
                if (i > 0) return error.OutOfRange;
                const z = std.mem.findScalarLast(u8, d, 0) orelse return error.Malformed;
                const inner: Value = .{ .type = d[z + 1 ..], .data = d[0..z] };
                if (inner.type.len == 0 or (try scan(inner.type, 0)).len != inner.type.len) return error.InvalidType;
                return inner;
            },
            '(', '{' => {
                const s = offsetSize(d.len);
                var p: usize = 1;
                var pos: usize = 0;
                var k: usize = 0;
                var j: usize = 0;
                while (!closes(v.type[p])) : (j += 1) {
                    const m = try scan(v.type[p..], 0);
                    const start = std.mem.alignForward(usize, pos, m.alignment);
                    const end = if (m.fixed) |f| start + f else if (closes(v.type[p + m.len])) d.len -| k * s else blk: {
                        k += 1;
                        if (k * s > d.len) return error.Malformed;
                        break :blk try offset(d, d.len - k * s, s);
                    };
                    if (start > end or end > d.len -| k * s) return error.Malformed;
                    if (j == i) return .{ .type = v.type[p..][0..m.len], .data = d[start..end] };
                    pos = end;
                    p += m.len;
                }
                return error.OutOfRange;
            },
            else => return error.TypeMismatch,
        }
    }

    pub fn get(v: Value, comptime T: type) Error!T {
        const letters = switch (T) {
            u8 => "y",
            bool => "b",
            i16 => "n",
            u16 => "q",
            i32 => "ih",
            u32 => "u",
            i64 => "x",
            u64 => "t",
            f64 => "d",
            []const u8 => "sog",
            else => @compileError("no GVariant basic type for " ++ @typeName(T)),
        };
        const bytes = T == []const u8 and eql(u8, v.type, "ay");
        if (!bytes and (v.type.len != 1 or std.mem.findScalar(u8, letters, v.type[0]) == null)) return error.TypeMismatch;
        try v.check();
        const d = v.data;
        switch (T) {
            bool => return if (d[0] > 1) error.Malformed else d[0] == 1,
            []const u8 => {
                if (bytes) return d;
                if (d.len == 0 or d[d.len - 1] != 0) return error.Malformed;
                const s = d[0 .. d.len - 1];
                if (std.mem.findScalar(u8, s, 0) != null or !std.unicode.utf8ValidateSlice(s)) return error.Malformed;
                return s;
            },
            else => return @bitCast(std.mem.readInt(@Int(.unsigned, @bitSizeOf(T)), d[0..@sizeOf(T)], .little)),
        }
    }

    pub fn lookup(v: Value, key: []const u8) Error!?Value {
        if (!std.mem.startsWith(u8, v.type, "a{s")) return error.TypeMismatch;
        for (0..try v.len()) |i| {
            const e = try v.child(i);
            if (!eql(u8, try (try e.child(0)).get([]const u8), key)) continue;
            const x = try e.child(1);
            return if (x.type[0] == 'v') try x.child(0) else x;
        }
        return null;
    }

    fn check(v: Value) Error!void {
        const t = try scan(v.type, 0);
        if (t.len != v.type.len) return error.InvalidType;
        if (t.fixed) |f| if (f != v.data.len) return error.Malformed;
    }
};

pub fn encode(gpa: Allocator, comptime ty: []const u8, value: anytype) (Allocator.Error || Error)!Value {
    comptime if ((scan(ty, 0) catch @compileError("invalid GVariant type " ++ ty)).len != ty.len) @compileError("invalid GVariant type " ++ ty);
    var out: std.ArrayList(u8) = .empty;
    errdefer out.deinit(gpa);
    try put(gpa, &out, ty, value);
    return .{ .type = ty, .data = try out.toOwnedSlice(gpa) };
}

fn put(gpa: Allocator, out: *std.ArrayList(u8), comptime ty: []const u8, value: anytype) (Allocator.Error || Error)!void {
    const V = @TypeOf(value);
    const t = comptime info(ty);
    if (V == Value and ty[0] != 'v') {
        if (!eql(u8, value.type, ty)) return error.TypeMismatch;
        return out.appendSlice(gpa, value.data);
    }
    switch (ty[0]) {
        'b' => try out.append(gpa, @intFromBool(value)),
        's', 'o', 'g' => {
            const s: []const u8 = value;
            if (std.mem.findScalar(u8, s, 0) != null) return error.Malformed;
            try out.appendSlice(gpa, s);
            try out.append(gpa, 0);
        },
        'v' => {
            const x: Value = value;
            try out.appendSlice(gpa, x.data);
            try out.append(gpa, 0);
            try out.appendSlice(gpa, x.type);
        },
        'm' => if (V != @TypeOf(null)) {
            const x = if (@typeInfo(V) == .optional) value orelse return else value;
            try put(gpa, out, ty[1..], x);
            if (comptime info(ty[1..]).fixed == null) try out.append(gpa, 0);
        },
        'a' => if (comptime eql(u8, ty, "ay")) {
            const b: []const u8 = value;
            try out.appendSlice(gpa, b);
        } else {
            const start = out.items.len;
            var ends: std.ArrayList(usize) = .empty;
            defer ends.deinit(gpa);
            if (@typeInfo(V) == .@"struct") {
                inline for (value) |x| try item(gpa, out, ty[1..], x, start, &ends);
            } else for (value) |x| try item(gpa, out, ty[1..], x, start, &ends);
            try frame(gpa, out, start, ends.items, false);
        },
        '(', '{' => {
            const ms = comptime members(ty);
            const start = out.items.len;
            var ends: [ms.len]usize = undefined;
            var n: usize = 0;
            inline for (ms, 0..) |m, i| {
                try pad(gpa, out, comptime info(m).alignment);
                try put(gpa, out, m, value[i]);
                if (comptime info(m).fixed == null and i + 1 < ms.len) {
                    ends[n] = out.items.len - start;
                    n += 1;
                }
            }
            if (t.fixed == null) try frame(gpa, out, start, ends[0..n], true) else if (ms.len == 0) try out.append(gpa, 0) else try pad(gpa, out, t.alignment);
        },
        else => {
            const T = Basic(ty[0]);
            var b: [@sizeOf(T)]u8 = undefined;
            std.mem.writeInt(@Int(.unsigned, @bitSizeOf(T)), &b, @bitCast(@as(T, value)), .little);
            try out.appendSlice(gpa, &b);
        },
    }
}

fn item(gpa: Allocator, out: *std.ArrayList(u8), comptime ty: []const u8, x: anytype, start: usize, ends: *std.ArrayList(usize)) !void {
    try pad(gpa, out, comptime info(ty).alignment);
    try put(gpa, out, ty, x);
    if (comptime info(ty).fixed == null) try ends.append(gpa, out.items.len - start);
}

fn pad(gpa: Allocator, out: *std.ArrayList(u8), alignment: usize) !void {
    try out.appendNTimes(gpa, 0, std.mem.alignForward(usize, out.items.len, alignment) - out.items.len);
}

fn frame(gpa: Allocator, out: *std.ArrayList(u8), start: usize, ends: []const usize, reverse: bool) !void {
    if (ends.len == 0) return;
    const body = out.items.len - start;
    var s: usize = 1;
    while (offsetSize(body + ends.len * s) != s) s *= 2;
    for (0..ends.len) |i| {
        var b: [8]u8 = undefined;
        std.mem.writeInt(u64, &b, ends[if (reverse) ends.len - 1 - i else i], .little);
        try out.appendSlice(gpa, b[0..s]);
    }
}

fn offsetSize(n: usize) usize {
    return if (n <= 0xff) 1 else if (n <= 0xffff) 2 else if (n <= 0xffffffff) 4 else 8;
}

fn offset(d: []const u8, pos: usize, s: usize) Error!usize {
    return std.math.cast(usize, std.mem.readVarInt(u64, d[pos..][0..s], .little)) orelse error.Malformed;
}

fn table(d: []const u8) Error!struct { start: usize, size: usize } {
    if (d.len == 0) return .{ .start = 0, .size = 1 };
    const s = offsetSize(d.len);
    const last = try offset(d, d.len - s, s);
    if (last > d.len - s or (d.len - last) % s != 0) return error.Malformed;
    return .{ .start = last, .size = s };
}

fn closes(c: u8) bool {
    return c == ')' or c == '}';
}

const Info = struct { len: usize, alignment: usize, fixed: ?usize };

fn scan(ty: []const u8, depth: usize) Error!Info {
    if (ty.len == 0 or depth > 128) return error.InvalidType;
    return switch (ty[0]) {
        'y', 'b' => .{ .len = 1, .alignment = 1, .fixed = 1 },
        'n', 'q' => .{ .len = 1, .alignment = 2, .fixed = 2 },
        'i', 'u', 'h' => .{ .len = 1, .alignment = 4, .fixed = 4 },
        'x', 't', 'd' => .{ .len = 1, .alignment = 8, .fixed = 8 },
        's', 'o', 'g' => .{ .len = 1, .alignment = 1, .fixed = null },
        'v' => .{ .len = 1, .alignment = 8, .fixed = null },
        'a', 'm' => blk: {
            const e = try scan(ty[1..], depth + 1);
            break :blk .{ .len = e.len + 1, .alignment = e.alignment, .fixed = null };
        },
        '(', '{' => blk: {
            var p: usize = 1;
            var n: usize = 0;
            var alignment: usize = 1;
            var size: ?usize = 0;
            while (p < ty.len and !closes(ty[p])) : (n += 1) {
                if (ty[0] == '{' and n == 0 and std.mem.findScalar(u8, "ybnqiuxthdsog", ty[p]) == null) return error.InvalidType;
                const m = try scan(ty[p..], depth + 1);
                alignment = @max(alignment, m.alignment);
                size = if (size != null and m.fixed != null) std.mem.alignForward(usize, size.?, m.alignment) + m.fixed.? else null;
                p += m.len;
            }
            if (p == ty.len or ty[p] != @as(u8, if (ty[0] == '(') ')' else '}') or (ty[0] == '{' and n != 2)) return error.InvalidType;
            break :blk .{ .len = p + 1, .alignment = alignment, .fixed = if (size) |f| (if (n == 0) 1 else std.mem.alignForward(usize, f, alignment)) else null };
        },
        else => error.InvalidType,
    };
}

fn info(comptime ty: []const u8) Info {
    return comptime blk: {
        @setEvalBranchQuota(100000);
        break :blk scan(ty, 0) catch unreachable;
    };
}

fn members(comptime ty: []const u8) []const []const u8 {
    return comptime blk: {
        @setEvalBranchQuota(100000);
        var list: []const []const u8 = &.{};
        var p = 1;
        while (!closes(ty[p])) : (p += info(ty[p..]).len) list = list ++ &[_][]const u8{ty[p..][0..info(ty[p..]).len]};
        break :blk list;
    };
}

fn Basic(comptime c: u8) type {
    return switch (c) {
        'y' => u8,
        'b' => bool,
        'n' => i16,
        'q' => u16,
        'i', 'h' => i32,
        'u' => u32,
        'x' => i64,
        't' => u64,
        'd' => f64,
        else => @compileError("not a basic GVariant type"),
    };
}

const testing = std.testing;
const Sha256 = std.crypto.hash.sha2.Sha256;

fn Zig(comptime ty: []const u8) type {
    return switch (ty[0]) {
        's', 'o', 'g' => []const u8,
        'v' => Value,
        'm' => ?Zig(ty[1..]),
        'a' => if (eql(u8, ty, "ay")) []const u8 else []const Zig(ty[1..]),
        '(', '{' => blk: {
            var ts: [members(ty).len]type = undefined;
            for (members(ty), 0..) |m, i| ts[i] = Zig(m);
            break :blk @Tuple(&ts);
        },
        else => Basic(ty[0]),
    };
}

fn decode(arena: Allocator, comptime ty: []const u8, v: Value) !Zig(ty) {
    try testing.expectEqualStrings(ty, v.type);
    switch (ty[0]) {
        's', 'o', 'g' => return v.get([]const u8),
        'v' => return v.child(0),
        'm' => return if (try v.len() == 0) null else try decode(arena, ty[1..], try v.child(0)),
        'a' => {
            if (comptime eql(u8, ty, "ay")) return v.get([]const u8);
            const out = try arena.alloc(Zig(ty[1..]), try v.len());
            for (out, 0..) |*x, i| x.* = try decode(arena, ty[1..], try v.child(i));
            return out;
        },
        '(', '{' => {
            var out: Zig(ty) = undefined;
            try testing.expectEqual(members(ty).len, try v.len());
            inline for (comptime members(ty), 0..) |m, i| out[i] = try decode(arena, m, try v.child(i));
            return out;
        },
        else => return v.get(Basic(ty[0])),
    }
}

fn expectRead(comptime ty: []const u8, want: anytype, v: Value) !void {
    try testing.expectEqualStrings(ty, v.type);
    const W = @TypeOf(want);
    switch (ty[0]) {
        's', 'o', 'g' => try testing.expectEqualStrings(want, try v.get([]const u8)),
        'v' => {
            const c = try v.child(0);
            try testing.expectEqualStrings(want.type, c.type);
            try testing.expectEqualSlices(u8, want.data, c.data);
        },
        'm' => if (W == @TypeOf(null)) try testing.expectEqual(0, try v.len()) else try expectRead(ty[1..], want, try v.child(0)),
        'a' => if (comptime eql(u8, ty, "ay")) try testing.expectEqualSlices(u8, want, try v.get([]const u8)) else {
            try testing.expectEqual(want.len, try v.len());
            inline for (want, 0..) |x, i| try expectRead(ty[1..], x, try v.child(i));
        },
        '(', '{' => {
            try testing.expectEqual(members(ty).len, try v.len());
            inline for (comptime members(ty), 0..) |m, i| try expectRead(m, want[i], try v.child(i));
        },
        else => try testing.expectEqual(@as(Basic(ty[0]), want), try v.get(Basic(ty[0]))),
    }
}

fn roundTrip(comptime ty: []const u8, data: []const u8) !void {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const again = try encode(testing.allocator, ty, try decode(arena.allocator(), ty, .{ .type = ty, .data = data }));
    defer testing.allocator.free(again.data);
    try testing.expectEqualSlices(u8, data, again.data);
}

fn sha(data: []const u8) [32]u8 {
    var out: [32]u8 = undefined;
    Sha256.hash(data, &out, .{});
    return out;
}

fn val(comptime ty: []const u8, comptime bytes: []const u8) Value {
    return .{ .type = ty, .data = bytes };
}

fn rep(comptime c: u8, comptime n: usize) *const [n]u8 {
    return comptime &@as([n]u8, @splat(c));
}

const big = rep('x', 70000);

const cases = .{
    .{ "y", 42 },                  .{ "b", true },                          .{ "b", false },                                    .{ "n", -2 },                                 .{ "q", 65535 },                                                           .{ "i", -100000 },                                                                                               .{ "u", 0xdeadbeef },
    .{ "x", -(1 << 40) },          .{ "t", 18446744073709551615 },          .{ "h", 3 },                                        .{ "d", 3.5 },                                .{ "d", -0.25 },                                                           .{ "s", "hello" },                                                                                               .{ "s", "" },
    .{ "o", "/org/x" },            .{ "g", "a{sv}" },                       .{ "as", .{} },                                     .{ "ay", "" },                                .{ "ay", "\x01\x02\x03" },                                                 .{ "au", .{ 1, 2, 3 } },                                                                                         .{ "at", .{ 1, 2 } },
    .{ "as", .{ "a", "bc", "" } }, .{ "aay", .{ "ab", "", "c" } },          .{ "aad", .{ .{1.0}, .{} } },                       .{ "a(ts)", .{ .{ 1, "a" }, .{ 2, "bb" } } }, .{ "(yqut)", .{ 1, 2, 3, 4 } },                                            .{ "(ty)", .{ 1, 2 } },                                                                                          .{ "(ysay(ii)s)", .{ 1, "ab", "x", .{ 5, -6 }, "end" } },
    .{ "()", .{} },                .{ "a()", .{ .{}, .{} } },               .{ "(sss)", .{ "a", "b", "c" } },                   .{ "my", null },                              .{ "my", 7 },                                                              .{ "ms", null },                                                                                                 .{ "ms", "hi" },
    .{ "m(yu)", .{ 1, 2 } },       .{ "mas", .{"a"} },                      .{ "v", val("u", "\x07\x00\x00\x00") },             .{ "v", val("s", "hi\x00") },                 .{ "v", val("(ss)", "a\x00b\x00\x02") },                                   .{ "a{sv}", .{ .{ "a", val("u", "\x01\x00\x00\x00") }, .{ "bb", val("s", "x\x00") } } },                         .{ "a{ss}", .{ .{ "k", "v" }, .{ "kk", "vv" } } },
    .{ "a{yy}", .{.{ 1, 2 }} },    .{ "{sv}", .{ "k", val("b", "\x01") } }, .{ "a(say)", .{ .{ "a", "\x01" }, .{ "b", "" } } }, .{ "(uuua(ayay))", .{ 0, 0, 0o40755, .{} } }, .{ "(uuua(ayay))", .{ 1000, 1000, 0o100644, .{.{ "user.x\x00", "v" }} } }, .{ "(ssasta{sv})", .{ "origin", "abc", .{"/a"}, 123, .{.{ "deploy-version", val("i", "\x04\x00\x00\x00") }} } }, .{ "as", .{rep('x', 253)} },
    .{ "as", .{rep('x', 254)} },   .{ "as", .{ rep('x', 300), "y" } },      .{ "(ss)", .{ rep('x', 300), "y" } },               .{ "as", .{ big, "y" } },                     .{ "(ss)", .{ big, "y" } },
};

test "encode and read match glib" {
    const gpa = testing.allocator;
    var lines = std.mem.tokenizeScalar(u8, @embedFile("testdata/gvariant/basic.txt"), '\n');
    inline for (cases) |c| {
        const line = lines.next().?;
        try testing.expectEqualStrings(c[0], line[65..]);
        const v = try encode(gpa, c[0], c[1]);
        defer gpa.free(v.data);
        try testing.expectEqualStrings(line[0..64], &std.fmt.bytesToHex(sha(v.data), .lower));
        try expectRead(c[0], c[1], v);
        try roundTrip(c[0], v.data);
    }
    try testing.expectEqual(null, lines.next());
}

test "ostree objects" {
    const commit: Value = .{ .type = "(a{sv}aya(say)sstayay)", .data = @embedFile("testdata/gvariant/commit") };
    const tree: Value = .{ .type = "(a(say)a(sayay))", .data = @embedFile("testdata/gvariant/dirtree") };
    const meta: Value = .{ .type = "(uuua(ayay))", .data = @embedFile("testdata/gvariant/dirmeta") };
    const summary: Value = .{ .type = "(a(s(taya{sv}))a{sv})", .data = @embedFile("testdata/gvariant/summary") };

    try testing.expectEqualSlices(u8, &sha(tree.data), try (try commit.child(6)).get([]const u8));
    try testing.expectEqualSlices(u8, &sha(meta.data), try (try commit.child(7)).get([]const u8));
    try testing.expectEqualStrings("subject", try (try commit.child(3)).get([]const u8));
    try testing.expectEqual(1704067200, @byteSwap(try (try commit.child(5)).get(u64)));
    try testing.expectEqualStrings("1.0", try (try (try commit.child(0)).lookup("version")).?.get([]const u8));
    try testing.expectEqual(null, try (try commit.child(0)).lookup("nope"));

    const files = try tree.child(0);
    try testing.expectEqual(2, try files.len());
    try testing.expectEqualStrings("a.txt", try (try (try files.child(0)).child(0)).get([]const u8));
    try testing.expectEqualStrings("link", try (try (try files.child(1)).child(0)).get([]const u8));
    const sub = try (try tree.child(1)).child(0);
    try testing.expectEqualStrings("sub", try (try sub.child(0)).get([]const u8));
    var want: [32]u8 = undefined;
    try testing.expectEqualSlices(u8, try std.fmt.hexToBytes(&want, "37ffa038f69a56ed44c986e2ba088625d7f3385da37f5aa063fa302bd51f227f"), try (try sub.child(1)).get([]const u8));
    try testing.expectEqualSlices(u8, &sha(meta.data), try (try sub.child(2)).get([]const u8));

    try testing.expectEqual(0o40755, @byteSwap(try (try meta.child(2)).get(u32)));
    try testing.expectEqual(0, try (try meta.child(3)).len());

    const ref = try (try summary.child(0)).child(0);
    try testing.expectEqualStrings("app/test", try (try ref.child(0)).get([]const u8));
    try testing.expectEqualSlices(u8, &sha(commit.data), try (try (try ref.child(1)).child(1)).get([]const u8));
    try testing.expectEqual(commit.data.len, try (try (try ref.child(1)).child(0)).get(u64));
    try testing.expectEqualStrings("archive-z2", try (try (try summary.child(1)).lookup("ostree.summary.mode")).?.get([]const u8));

    try roundTrip(commit.type, commit.data);
    try roundTrip(tree.type, tree.data);
    try roundTrip(meta.type, meta.data);
    try roundTrip(summary.type, summary.data);
}

test "rejects malformed input" {
    const bad = [_]Value{
        .{ .type = "u", .data = "\x01\x02" },
        .{ .type = "b", .data = "\x02" },
        .{ .type = "(yu)", .data = "\x01\x00" },
        .{ .type = "s", .data = "abc" },
        .{ .type = "s", .data = "a\x00b\x00" },
        .{ .type = "as", .data = "a\x00\x09" },
        .{ .type = "as", .data = "a\x00\x05\x02" },
        .{ .type = "au", .data = "\x01\x02\x03" },
        .{ .type = "(su)", .data = "a\x00\x00\x00\x01\x00\x00\x00\x09" },
        .{ .type = "(ss)", .data = "a\x00b\x00\x09" },
        .{ .type = "ms", .data = "a" },
        .{ .type = "v", .data = "abc" },
        .{ .type = "v", .data = "\x00q(" },
        .{ .type = "a{vs}", .data = "" },
        .{ .type = "(s", .data = "" },
        .{ .type = "uu", .data = "" },
        .{ .type = rep('a', 200) ++ "y", .data = "" },
        .{ .type = "", .data = "" },
    };
    for (bad) |v| if (walk(v)) |_| return error.TestExpectedError else |_| {};
    try testing.expectError(error.OutOfRange, (Value{ .type = "(u)", .data = "\x01\x00\x00\x00" }).child(1));
    try testing.expectError(error.TypeMismatch, (Value{ .type = "u", .data = "\x01\x00\x00\x00" }).get(u64));
    try testing.expectError(error.Malformed, encode(testing.allocator, "s", "a\x00b"));
}

fn walk(v: Value) Error!void {
    if (v.type.len == 0) return error.InvalidType;
    switch (v.type[0]) {
        inline 'y', 'b', 'n', 'q', 'i', 'u', 'x', 't', 'h', 'd' => |c| _ = try v.get(Basic(c)),
        's', 'o', 'g' => _ = try v.get([]const u8),
        else => for (0..try v.len()) |i| try walk(try v.child(i)),
    }
}
