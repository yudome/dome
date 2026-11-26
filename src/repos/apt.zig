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
        var end = it.pos;
        while (mem.findScalarPos(u8, it.text, end, '\n')) |nl| {
            end = nl;
            if (nl + 1 >= it.text.len or it.text[nl + 1] == '\n') break;
            end = nl + 1;
        } else end = it.text.len;
        const s: Stanza = .{ .text = it.text[it.pos..end] };
        it.pos = end;
        return s;
    }
};

pub const Index = struct { path: []const u8, size: u64, sha256: []const u8 = "", sha512: []const u8 = "" };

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
    var files = try parseSums(gpa, s, "SHA256", 64);
    if (files.items.len == 0) files = try parseSums(gpa, s, "SHA512", 128);
    if (files.items.len == 0) return error.BadRelease;
    return .{ .suite = s.get("Suite"), .codename = s.get("Codename"), .valid_until = s.get("Valid-Until"), .date = s.get("Date"), .files = files.items };
}

fn parseSums(gpa: Allocator, s: Stanza, field: []const u8, sum_len: usize) !std.ArrayList(Index) {
    var files: std.ArrayList(Index) = .empty;
    var lines = mem.tokenizeScalar(u8, s.multi(field), '\n');
    while (lines.next()) |l| {
        var f = mem.tokenizeAny(u8, l, " \t\r");
        const sum = f.next() orelse continue;
        const size = std.fmt.parseInt(u64, f.next() orelse continue, 10) catch continue;
        const path = f.next() orelse continue;
        if (sum.len != sum_len or mem.find(u8, path, "..") != null) continue;
        const idx: Index = if (sum_len == 128)
            .{ .path = path, .size = size, .sha512 = sum }
        else
            .{ .path = path, .size = size, .sha256 = sum };
        try files.append(gpa, idx);
    }
    return files;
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

const pkg_fields = [_][]const u8{ "Package", "Version", "Architecture", "Filename", "SHA256", "Size", "Description", "Depends", "Pre-Depends", "Provides", "SHA512" };

pub fn pkg(s: Stanza) ?Pkg {
    var v: [pkg_fields.len][]const u8 = @splat("");
    var lines = mem.splitScalar(u8, s.text, '\n');
    while (lines.next()) |l| {
        if (l.len == 0 or l[0] == ' ' or l[0] == '\t') continue;
        const colon = mem.findScalar(u8, l, ':') orelse continue;
        for (pkg_fields, &v) |f, *slot| if (slot.len == 0 and std.ascii.eqlIgnoreCase(l[0..colon], f)) {
            slot.* = mem.trim(u8, l[colon + 1 ..], " \t\r");
            break;
        };
    }
    const sum = if (v[4].len == 64) v[4] else v[10];
    if (v[0].len == 0 or v[3].len == 0 or (sum.len != 64 and sum.len != 128) or mem.find(u8, v[3], "..") != null) return null;
    return .{
        .name = v[0],
        .version = v[1],
        .arch = v[2],
        .filename = v[3],
        .sha256 = sum,
        .size = std.fmt.parseInt(u64, v[5], 10) catch 0,
        .desc = v[6],
        .depends = v[7],
        .pre_depends = v[8],
        .provides = v[9],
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

    const s512 = try parseRelease(a,
        \\Suite: stonking
        \\SHA512:
        \\ aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa 1234 main/binary-amd64/Packages
    );
    const idx512 = s512.find("main/binary-amd64/Packages").?;
    try std.testing.expectEqual(@as(usize, 128), idx512.sha512.len);
    try std.testing.expectEqual(@as(usize, 0), idx512.sha256.len);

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
