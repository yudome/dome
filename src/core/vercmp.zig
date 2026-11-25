const std = @import("std");

const Evr = struct {
    epoch: []const u8,
    version: []const u8,
    release: ?[]const u8,
};

fn parseEvr(evr: []const u8) Evr {
    var i: usize = 0;
    while (i < evr.len and std.ascii.isDigit(evr[i])) i += 1;
    const rest = evr[i..];
    const dash = std.mem.findScalarLast(u8, rest, '-');
    var out: Evr = .{ .epoch = "0", .version = evr, .release = null };
    var ver_start: usize = 0;
    if (i < evr.len and evr[i] == ':') {
        out.epoch = if (i == 0) "0" else evr[0..i];
        ver_start = i + 1;
    }
    if (dash) |d| {
        const abs = i + d;
        out.version = evr[ver_start..abs];
        out.release = evr[abs + 1 ..];
    } else {
        out.version = evr[ver_start..];
    }
    return out;
}

pub fn rpmvercmp(a: []const u8, b: []const u8) i8 {
    if (std.mem.eql(u8, a, b)) return 0;
    var one: usize = 0;
    var two: usize = 0;
    var ptr1: usize = 0;
    var ptr2: usize = 0;

    while (one < a.len and two < b.len) {
        while (one < a.len and !std.ascii.isAlphanumeric(a[one])) one += 1;
        while (two < b.len and !std.ascii.isAlphanumeric(b[two])) two += 1;
        if (!(one < a.len and two < b.len)) break;

        if (one - ptr1 != two - ptr2) return if (one - ptr1 < two - ptr2) -1 else 1;

        ptr1 = one;
        ptr2 = two;
        var isnum = false;
        if (std.ascii.isDigit(a[ptr1])) {
            while (ptr1 < a.len and std.ascii.isDigit(a[ptr1])) ptr1 += 1;
            while (ptr2 < b.len and std.ascii.isDigit(b[ptr2])) ptr2 += 1;
            isnum = true;
        } else {
            while (ptr1 < a.len and std.ascii.isAlphabetic(a[ptr1])) ptr1 += 1;
            while (ptr2 < b.len and std.ascii.isAlphabetic(b[ptr2])) ptr2 += 1;
        }

        if (one == ptr1) return -1;
        if (two == ptr2) return if (isnum) 1 else -1;

        var s1 = a[one..ptr1];
        var s2 = b[two..ptr2];
        if (isnum) {
            s1 = std.mem.trimStart(u8, s1, "0");
            s2 = std.mem.trimStart(u8, s2, "0");
            if (s1.len > s2.len) return 1;
            if (s2.len > s1.len) return -1;
        }
        switch (std.mem.order(u8, s1, s2)) {
            .lt => return -1,
            .gt => return 1,
            .eq => {},
        }
        one = ptr1;
        two = ptr2;
    }

    if (one >= a.len and two >= b.len) return 0;
    const one_alpha = one < a.len and std.ascii.isAlphabetic(a[one]);
    const two_alpha = two < b.len and std.ascii.isAlphabetic(b[two]);
    if ((one >= a.len and !two_alpha) or one_alpha) return -1;
    return 1;
}

pub fn vercmp(a: []const u8, b: []const u8) i8 {
    if (std.mem.eql(u8, a, b)) return 0;
    const ea = parseEvr(a);
    const eb = parseEvr(b);
    var r = rpmvercmp(ea.epoch, eb.epoch);
    if (r == 0) {
        r = rpmvercmp(ea.version, eb.version);
        if (r == 0) if (ea.release) |ra| if (eb.release) |rb| {
            r = rpmvercmp(ra, rb);
        };
    }
    return r;
}

test "vercmp matches pacman's vercmp on its own test vectors" {
    const T = struct { a: []const u8, b: []const u8, want: i8 };
    const cases = [_]T{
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
    for (cases) |c| {
        try std.testing.expectEqual(c.want, vercmp(c.a, c.b));
        try std.testing.expectEqual(-c.want, vercmp(c.b, c.a));
    }
}
