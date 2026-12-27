const std = @import("std");

pub fn vercmp(a: []const u8, b: []const u8) i8 {
    if (std.mem.eql(u8, a, b)) return 0;
    const x = split(a);
    const y = split(b);
    var r = cmp(x.epoch, y.epoch);
    if (r == 0) r = cmp(x.version, y.version);
    if (r == 0 and x.release != null and y.release != null) r = cmp(x.release.?, y.release.?);
    return r;
}

const Evr = struct { epoch: []const u8, version: []const u8, release: ?[]const u8 };

fn split(s: []const u8) Evr {
    const digits = span(s, 0, .digit);
    const colon = digits < s.len and s[digits] == ':';
    const dash = std.mem.findScalarLast(u8, s, '-');
    return .{
        .epoch = if (colon and digits > 0) s[0..digits] else "0",
        .version = s[if (colon) digits + 1 else 0 .. dash orelse s.len],
        .release = if (dash) |d| s[d + 1 ..] else null,
    };
}

const Kind = enum { sep, digit, alpha };

const kinds = blk: {
    var t: [256]Kind = @splat(.sep);
    for (0..256) |c| t[c] = if (std.ascii.isDigit(c)) .digit else if (std.ascii.isAlphabetic(c)) .alpha else .sep;
    break :blk t;
};

fn span(s: []const u8, from: usize, k: Kind) usize {
    var i = from;
    while (i < s.len and kinds[s[i]] == k) i += 1;
    return i;
}

fn cmp(a: []const u8, b: []const u8) i8 {
    var i = std.mem.findDiff(u8, a, b) orelse return 0;
    const back: Kind = if (i > 0) kinds[a[i - 1]] else .sep;
    while (i > 0 and kinds[a[i - 1]] == back) i -= 1;
    var j = i;
    while (i < a.len and j < b.len) {
        const si = span(a, i, .sep);
        const sj = span(b, j, .sep);
        if (si == a.len or sj == b.len) {
            i = si;
            j = sj;
            break;
        }
        if (si - i != sj - j) return if (si - i > sj - j) 1 else -1;
        const k = kinds[a[si]];
        i = span(a, si, k);
        j = span(b, sj, k);
        if (j == sj) return if (k == .digit) 1 else -1;
        var x = a[si..i];
        var y = b[sj..j];
        if (k == .digit) {
            x = std.mem.trimStart(u8, x, "0");
            y = std.mem.trimStart(u8, y, "0");
            if (x.len != y.len) return if (x.len > y.len) 1 else -1;
        }
        switch (std.mem.order(u8, x, y)) {
            .lt => return -1,
            .gt => return 1,
            .eq => {},
        }
    }
    if (i == a.len and j == b.len) return 0;
    const win: i8 = if (std.ascii.isAlphabetic(if (i < a.len) a[i] else b[j])) -1 else 1;
    return if (i < a.len) win else -win;
}

pub const vectors = [_]struct { a: []const u8, b: []const u8, want: i8 }{
    .{ .a = "1.5.0", .b = "1.5.0", .want = 0 },
    .{ .a = "1.5.1", .b = "1.5.0", .want = 1 },
    .{ .a = "1.5.1", .b = "1.5", .want = 1 },
    .{ .a = "1.5.0-1", .b = "1.5.0-1", .want = 0 },
    .{ .a = "1.5.0-1", .b = "1.5.0-2", .want = -1 },
    .{ .a = "1.5.0-1", .b = "1.5.1-1", .want = -1 },
    .{ .a = "1.5.0-2", .b = "1.5.1-1", .want = -1 },
    .{ .a = "1.5-1", .b = "1.5", .want = 0 },
    .{ .a = "1.1-1", .b = "1.1", .want = 0 },
    .{ .a = "1.0-1", .b = "1.1", .want = -1 },
    .{ .a = "1.1-1", .b = "1.0", .want = 1 },
    .{ .a = "1.5b-1", .b = "1.5-1", .want = -1 },
    .{ .a = "1.5b", .b = "1.5", .want = -1 },
    .{ .a = "1.5b-1", .b = "1.5", .want = -1 },
    .{ .a = "1.5b", .b = "1.5.1", .want = -1 },
    .{ .a = "1.0a", .b = "1.0alpha", .want = -1 },
    .{ .a = "1.0alpha", .b = "1.0b", .want = -1 },
    .{ .a = "1.0b", .b = "1.0beta", .want = -1 },
    .{ .a = "1.0beta", .b = "1.0rc", .want = -1 },
    .{ .a = "1.0rc", .b = "1.0", .want = -1 },
    .{ .a = "1.5.a", .b = "1.5", .want = 1 },
    .{ .a = "1.5.b", .b = "1.5.a", .want = 1 },
    .{ .a = "1.5.1", .b = "1.5.b", .want = 1 },
    .{ .a = "1.5.b-1", .b = "1.5.b", .want = 0 },
    .{ .a = "1.5-1", .b = "1.5.b", .want = -1 },
    .{ .a = "2.0", .b = "2_0", .want = 0 },
    .{ .a = "2.0_a", .b = "2_0.a", .want = 0 },
    .{ .a = "2.0a", .b = "2.0.a", .want = -1 },
    .{ .a = "2___a", .b = "2_a", .want = 1 },
    .{ .a = "0:1.0", .b = "0:1.0", .want = 0 },
    .{ .a = "0:1.0", .b = "0:1.1", .want = -1 },
    .{ .a = "1:1.0", .b = "0:1.0", .want = 1 },
    .{ .a = "1:1.0", .b = "0:1.1", .want = 1 },
    .{ .a = "1:1.0", .b = "2:1.1", .want = -1 },
    .{ .a = "0:1.0", .b = "1.0", .want = 0 },
    .{ .a = "0:1.0", .b = "1.1", .want = -1 },
    .{ .a = "0:1.1", .b = "1.0", .want = 1 },
    .{ .a = "1:1.0", .b = "1.0", .want = 1 },
    .{ .a = "1.0-1", .b = "1:1.0-1", .want = -1 },
    .{ .a = "1.5", .b = "1.5", .want = 0 },
    .{ .a = "1.5", .b = "1.5.0", .want = -1 },
    .{ .a = "1.0.0-2", .b = "1.0.0-1", .want = 1 },
    .{ .a = "25.0.1-1", .b = "25.1.0-1", .want = -1 },
};

test "vercmp matches pacman's vercmp on its own test vectors" {
    for (vectors) |c| {
        try std.testing.expectEqual(c.want, vercmp(c.a, c.b));
        try std.testing.expectEqual(-c.want, vercmp(c.b, c.a));
    }
}
