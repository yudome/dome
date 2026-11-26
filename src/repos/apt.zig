const std = @import("std");
const mem = std.mem;
const Allocator = mem.Allocator;

pub const Stanza = struct {
    text: []const u8,

    pub fn get(s: Stanza, field: []const u8) []const u8 {
        var it = mem.splitScalar(u8, s.text, '\n');
        while (it.next()) |l| {
            if (l.len <= field.len or l[field.len] != ':' or !std.ascii.eqlIgnoreCase(l[0..field.len], field)) continue;
            return mem.trim(u8, l[field.len + 1 ..], " \t\r");
        }
        return "";
    }

    pub fn multi(s: Stanza, field: []const u8) []const u8 {
        var pos: usize = 0;
        while (pos < s.text.len) {
            const end = mem.findScalarPos(u8, s.text, pos, '\n') orelse s.text.len;
            const l = s.text[pos..end];
            if (l.len > field.len and l[field.len] == ':' and std.ascii.eqlIgnoreCase(l[0..field.len], field)) {
                var stop = end;
                while (stop + 1 < s.text.len and (s.text[stop + 1] == ' ' or s.text[stop + 1] == '\t')) stop = mem.findScalarPos(u8, s.text, stop + 1, '\n') orelse s.text.len;
                return s.text[pos + field.len + 1 .. stop];
            }
            pos = end + 1;
        }
        return "";
    }
};

pub const Stanzas = struct {
    text: []const u8,
    pos: usize = 0,

    pub fn next(it: *Stanzas) ?Stanza {
        while (it.pos < it.text.len and (it.text[it.pos] == '\n' or it.text[it.pos] == '\r')) it.pos += 1;
        if (it.pos >= it.text.len) return null;
        const end = mem.findPos(u8, it.text, it.pos, "\n\n") orelse it.text.len;
        const s: Stanza = .{ .text = it.text[it.pos..end] };
        it.pos = end;
        return s;
    }
};

pub const Index = struct { path: []const u8, size: u64, sha256: []const u8 };

pub const Release = struct {
    suite: []const u8,
    codename: []const u8,
    valid_until: []const u8,
    date: []const u8,
    files: []const Index,

    pub fn find(r: Release, path: []const u8) ?Index {
        for (r.files) |f| if (mem.eql(u8, f.path, path)) return f;
        return null;
    }
};

pub fn parseRelease(gpa: Allocator, text: []const u8) !Release {
    const s: Stanza = .{ .text = text };
    var files: std.ArrayList(Index) = .empty;
    var lines = mem.tokenizeScalar(u8, s.multi("SHA256"), '\n');
    while (lines.next()) |l| {
        var f = mem.tokenizeAny(u8, l, " \t\r");
        const sum = f.next() orelse continue;
        const size = std.fmt.parseInt(u64, f.next() orelse continue, 10) catch continue;
        const path = f.next() orelse continue;
        if (sum.len != 64 or mem.find(u8, path, "..") != null) continue;
        try files.append(gpa, .{ .path = path, .size = size, .sha256 = sum });
    }
    if (files.items.len == 0) return error.BadRelease;
    return .{ .suite = s.get("Suite"), .codename = s.get("Codename"), .valid_until = s.get("Valid-Until"), .date = s.get("Date"), .files = files.items };
}

const months = [_][]const u8{ "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec" };

pub fn parseDate(s: []const u8) ?i64 {
    var it = mem.tokenizeAny(u8, s, " ,");
    var tok = it.next() orelse return null;
    if (!std.ascii.isDigit(tok[0])) tok = it.next() orelse return null;
    const day = std.fmt.parseInt(u8, tok, 10) catch return null;
    const mon_s = it.next() orelse return null;
    const mon: u8 = for (months, 1..) |m, i| {
        if (std.ascii.eqlIgnoreCase(m, mon_s)) break @intCast(i);
    } else return null;
    const year = std.fmt.parseInt(i32, it.next() orelse return null, 10) catch return null;
    var hms = mem.tokenizeScalar(u8, it.next() orelse return null, ':');
    const h = std.fmt.parseInt(i64, hms.next() orelse return null, 10) catch return null;
    const mi = std.fmt.parseInt(i64, hms.next() orelse return null, 10) catch return null;
    const sec = std.fmt.parseInt(i64, hms.next() orelse "0", 10) catch return null;
    const y: i64 = if (mon <= 2) year - 1 else year;
    const era = @divFloor(y, 400);
    const yoe = y - era * 400;
    const mp: i64 = @mod(@as(i64, mon) + 9, 12);
    const doy = @divFloor(153 * mp + 2, 5) + day - 1;
    const doe = yoe * 365 + @divFloor(yoe, 4) - @divFloor(yoe, 100) + doy;
    const days = era * 146097 + doe - 719468;
    return days * 86400 + h * 3600 + mi * 60 + sec;
}

pub const Pkg = struct {
    name: []const u8,
    version: []const u8,
    arch: []const u8,
    filename: []const u8,
    sha256: []const u8,
    size: u64,
    desc: []const u8,
    depends: []const u8,
    pre_depends: []const u8,
    provides: []const u8,
};

pub fn pkg(s: Stanza) ?Pkg {
    const name = s.get("Package");
    const file = s.get("Filename");
    const sum = s.get("SHA256");
    if (name.len == 0 or file.len == 0 or sum.len != 64 or mem.find(u8, file, "..") != null) return null;
    return .{
        .name = name,
        .version = s.get("Version"),
        .arch = s.get("Architecture"),
        .filename = file,
        .sha256 = sum,
        .size = std.fmt.parseInt(u64, s.get("Size"), 10) catch 0,
        .desc = s.get("Description"),
        .depends = s.get("Depends"),
        .pre_depends = s.get("Pre-Depends"),
        .provides = s.get("Provides"),
    };
}

pub fn archOf(machine: []const u8) []const u8 {
    if (mem.eql(u8, machine, "x86_64")) return "amd64";
    if (mem.eql(u8, machine, "aarch64")) return "arm64";
    if (mem.eql(u8, machine, "i686")) return "i386";
    return machine;
}

test "release files, dates and package stanzas" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const rel = try parseRelease(a,
        \\Origin: Ubuntu
        \\Suite: noble
        \\Date: Thu, 25 Apr 2024 15:10:33 UTC
        \\Valid-Until: Fri, 02 May 2025 00:00:00 UTC
        \\MD5Sum:
        \\ 0123456789abcdef0123456789abcdef 10 main/binary-amd64/Packages
        \\SHA256:
        \\ 0d3ef95c37b50412d521df6427db2568e834c54900b54350fa09f0ae290376bb          5375642 main/binary-amd64/Packages
        \\ c4e666499d8e86e97da42990fa2a975b1dfc5bbd339ddad356322efed1258e86           879751 main/binary-amd64/Packages.gz
        \\ c4e666499d8e86e97da42990fa2a975b1dfc5bbd339ddad356322efed1258e86           879751 ../../etc/passwd
    );
    try std.testing.expectEqual(@as(usize, 2), rel.files.len);
    try std.testing.expectEqual(@as(u64, 879751), rel.find("main/binary-amd64/Packages.gz").?.size);
    try std.testing.expectEqualStrings("noble", rel.suite);
    try std.testing.expectEqual(@as(i64, 1714057833), parseDate(rel.date).?);
    try std.testing.expectEqual(@as(i64, 1746144000), parseDate(rel.valid_until).?);
    try std.testing.expect(parseDate("someday") == null);

    var it: Stanzas = .{ .text = "Package: dotnet-sdk-8.0\nVersion: 8.0.404-1\nArchitecture: amd64\nDepends: dotnet-runtime-8.0 (>= 8.0.11), dotnet-targeting-pack-8.0\nFilename: pool/main/d/dotnet-sdk-8.0/dotnet-sdk-8.0_8.0.404-1_amd64.deb\nSize: 1234\nSHA256: 0d3ef95c37b50412d521df6427db2568e834c54900b54350fa09f0ae290376bb\nDescription: Microsoft .NET SDK\n more text\n\nPackage: broken\nFilename: ../x.deb\nSHA256: 0d3ef95c37b50412d521df6427db2568e834c54900b54350fa09f0ae290376bb\n" };
    const p = pkg(it.next().?).?;
    try std.testing.expectEqualStrings("dotnet-sdk-8.0", p.name);
    try std.testing.expectEqualStrings("dotnet-runtime-8.0 (>= 8.0.11), dotnet-targeting-pack-8.0", p.depends);
    try std.testing.expectEqual(@as(u64, 1234), p.size);
    try std.testing.expectEqualStrings("Microsoft .NET SDK", p.desc);
    try std.testing.expect(pkg(it.next().?) == null);
    try std.testing.expect(it.next() == null);
    try std.testing.expectEqualStrings("amd64", archOf("x86_64"));
}
