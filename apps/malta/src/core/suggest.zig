const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const ui = @import("../ui/mod.zig");

pub const Kind = enum { repo, aur, flatpak, extra, local, appimage };

pub const Candidate = struct {
    name: []const u8,
    source: []const u8 = "",
    kind: Kind = .repo,
};

pub const Match = struct {
    name: []const u8,
    source: []const u8,
    kind: Kind,
    distance: usize,
};

pub fn closest(query: []const u8, candidates: []const Candidate) ?Match {
    const limit = limitFor(query.len);
    var best: ?Match = null;
    for (candidates) |c| {
        const d = distanceOf(query, c, limit) orelse continue;
        if (best) |b| {
            if (d > b.distance) continue;
            if (d == b.distance and c.name.len >= b.name.len) continue;
        }
        best = .{ .name = c.name, .source = c.source, .kind = c.kind, .distance = d };
    }
    return best;
}

pub fn offer(ctx: *const Ctx, m: Match) bool {
    if (ctx.yes or !ui.stdinIsInteractive()) {
        ui.plain("    did you mean {s} ({s})?", .{ m.name, m.source });
        return false;
    }
    return ctx.confirm("Did you mean {s} ({s})?", .{ m.name, m.source }, false);
}

fn limitFor(len: usize) usize {
    if (len < 3) return 0;
    return @min(3, len / 3);
}

fn distanceOf(query: []const u8, c: Candidate, limit: usize) ?usize {
    var best = distance(query, c.name, limit);
    if (c.kind == .flatpak) {
        if (std.mem.findScalarLast(u8, c.name, '.')) |dot| {
            if (distance(query, c.name[dot + 1 ..], limit)) |d| {
                if (best == null or d < best.?) best = d;
            }
        }
    }
    return best;
}

fn distance(a: []const u8, b: []const u8, limit: usize) ?usize {
    if (a.len > 255 or b.len > 255) return null;
    const diff = if (a.len > b.len) a.len - b.len else b.len - a.len;
    if (diff > limit) return null;
    if (a.len == 0) return if (b.len <= limit) b.len else null;

    var table: [3][256]usize = undefined;
    for (0..b.len + 1) |j| table[0][j] = j;
    var prev: usize = 0;
    var prev2: usize = 0;
    var i: usize = 0;
    while (i < a.len) : (i += 1) {
        const cur = (i + 1) % 3;
        table[cur][0] = i + 1;
        var j: usize = 0;
        while (j < b.len) : (j += 1) {
            const same = std.ascii.toLower(a[i]) == std.ascii.toLower(b[j]);
            var v = @min(table[prev][j + 1] + 1, @min(table[cur][j] + 1, table[prev][j] + @intFromBool(!same)));
            if (i > 0 and j > 0 and
                std.ascii.toLower(a[i]) == std.ascii.toLower(b[j - 1]) and
                std.ascii.toLower(a[i - 1]) == std.ascii.toLower(b[j]))
            {
                v = @min(v, table[prev2][j - 1] + 1);
            }
            table[cur][j + 1] = v;
        }
        prev2 = prev;
        prev = cur;
    }
    const d = table[prev][b.len];
    return if (d <= limit) d else null;
}

test closest {
    const cands = [_]Candidate{
        .{ .name = "firefox", .source = "extra" },
        .{ .name = "firejail", .source = "extra" },
        .{ .name = "gimp", .source = "extra" },
    };
    try std.testing.expectEqualStrings("firefox", closest("firefix", &cands).?.name);
    try std.testing.expectEqualStrings("firefox", closest("FIREFOX", &cands).?.name);
    try std.testing.expectEqualStrings("gimp", closest("gmip", &cands).?.name);
    try std.testing.expect(closest("nothing similar at all", &cands) == null);
    try std.testing.expect(closest("g", &cands) == null);
}

test "flatpak ids match their app segment" {
    const cands = [_]Candidate{
        .{ .name = "org.gimp.GIMP", .source = "Flathub", .kind = .flatpak },
        .{ .name = "org.mozilla.firefox", .source = "Flathub", .kind = .flatpak },
    };
    try std.testing.expectEqualStrings("org.gimp.GIMP", closest("gimp", &cands).?.name);
    try std.testing.expectEqualStrings("org.gimp.GIMP", closest("org.gimp.GIM", &cands).?.name);
    try std.testing.expectEqualStrings("org.mozilla.firefox", closest("Firefox", &cands).?.name);
}

test "closest prefers the shortest of equally distant candidates" {
    const cands = [_]Candidate{
        .{ .name = "librewolf-bin", .source = "AUR", .kind = .aur },
        .{ .name = "librewolf", .source = "extra" },
    };
    try std.testing.expectEqualStrings("librewolf", closest("librewolf", &cands).?.name);
    try std.testing.expectEqualStrings("librewolf", closest("librewol", &cands).?.name);
}
