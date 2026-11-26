const std = @import("std");
const mem = std.mem;
const Allocator = mem.Allocator;

fn attr(tag: []const u8, name: []const u8) ?[]const u8 {
    var pos: usize = 0;
    while (mem.findPos(u8, tag, pos, name)) |at| {
        pos = at + name.len;
        if (at == 0 or (tag[at - 1] != ' ' and tag[at - 1] != '\t' and tag[at - 1] != '\n')) continue;
        var i = at + name.len;
        while (i < tag.len and tag[i] == ' ') i += 1;
        if (i >= tag.len or tag[i] != '=') continue;
        i += 1;
        while (i < tag.len and tag[i] == ' ') i += 1;
        if (i >= tag.len or (tag[i] != '"' and tag[i] != '\'')) continue;
        const end = mem.findScalarPos(u8, tag, i + 1, tag[i]) orelse return null;
        return tag[i + 1 .. end];
    }
    return null;
}

fn element(xml: []const u8, from: usize, name: []const u8) ?struct { tag: []const u8, body: []const u8, end: usize } {
    var pos = from;
    while (mem.findPos(u8, xml, pos, name)) |at| {
        pos = at + 1;
        if (at == 0 or xml[at - 1] != '<') continue;
        const after = at + name.len;
        if (after >= xml.len or (xml[after] != ' ' and xml[after] != '>' and xml[after] != '/' and xml[after] != '\n' and xml[after] != '\t')) continue;
        const close = mem.findScalarPos(u8, xml, after, '>') orelse return null;
        const tag = xml[at - 1 .. close + 1];
        if (xml[close - 1] == '/') return .{ .tag = tag, .body = "", .end = close + 1 };
        var end_buf: [64]u8 = undefined;
        const end_tag = std.fmt.bufPrint(&end_buf, "</{s}>", .{name}) catch return null;
        const end = mem.findPos(u8, xml, close + 1, end_tag) orelse return null;
        return .{ .tag = tag, .body = xml[close + 1 .. end], .end = end + end_tag.len };
    }
    return null;
}

fn text(xml: []const u8, name: []const u8) []const u8 {
    const e = element(xml, 0, name) orelse return "";
    return mem.trim(u8, e.body, " \t\r\n");
}

pub fn unescape(gpa: Allocator, s: []const u8) ![]const u8 {
    if (mem.findScalar(u8, s, '&') == null) return s;
    var out: std.ArrayList(u8) = .empty;
    var i: usize = 0;
    while (i < s.len) {
        if (s[i] == '&') if (mem.findScalarPos(u8, s, i, ';')) |semi| {
            const ent = s[i + 1 .. semi];
            const ch: ?u8 = if (mem.eql(u8, ent, "amp")) '&' else if (mem.eql(u8, ent, "lt")) '<' else if (mem.eql(u8, ent, "gt")) '>' else if (mem.eql(u8, ent, "quot")) '"' else if (mem.eql(u8, ent, "apos")) '\'' else null;
            if (ch) |c| {
                try out.append(gpa, c);
                i = semi + 1;
                continue;
            }
        };
        try out.append(gpa, s[i]);
        i += 1;
    }
    return out.items;
}

pub const Data = struct { href: []const u8, sha256: []const u8, size: u64 };

pub fn parseRepomd(xml: []const u8, kind: []const u8) !Data {
    var pos: usize = 0;
    while (element(xml, pos, "data")) |d| {
        pos = d.end;
        if (!mem.eql(u8, attr(d.tag, "type") orelse "", kind)) continue;
        const sum = element(d.body, 0, "checksum") orelse return error.BadRepomd;
        if (!mem.eql(u8, attr(sum.tag, "type") orelse "", "sha256")) return error.BadRepomd;
        const loc = element(d.body, 0, "location") orelse return error.BadRepomd;
        const href = attr(loc.tag, "href") orelse return error.BadRepomd;
        const hex = mem.trim(u8, sum.body, " \t\r\n");
        if (hex.len != 64 or mem.find(u8, href, "..") != null) return error.BadRepomd;
        return .{ .href = href, .sha256 = hex, .size = std.fmt.parseInt(u64, text(d.body, "size"), 10) catch 0 };
    }
    return error.BadRepomd;
}

pub const Pkg = struct {
    name: []const u8,
    arch: []const u8,
    epoch: []const u8,
    ver: []const u8,
    rel: []const u8,
    href: []const u8,
    sha256: []const u8,
    size: u64,
    summary: []const u8,
    provides: []const []const u8,
    requires: []const []const u8,
    files: []const []const u8,
};

pub const Packages = struct {
    xml: []const u8,
    pos: usize = 0,

    pub fn next(it: *Packages, gpa: Allocator) !?Pkg {
        while (element(it.xml, it.pos, "package")) |p| {
            it.pos = p.end;
            if (!mem.eql(u8, attr(p.tag, "type") orelse "rpm", "rpm")) continue;
            const b = p.body;
            const sum = element(b, 0, "checksum") orelse continue;
            const loc = element(b, 0, "location") orelse continue;
            const href = attr(loc.tag, "href") orelse continue;
            const hex = mem.trim(u8, sum.body, " \t\r\n");
            if (!mem.eql(u8, attr(sum.tag, "type") orelse "", "sha256") or hex.len != 64 or mem.find(u8, href, "..") != null) continue;
            const v = element(b, 0, "version") orelse continue;
            const size = element(b, 0, "size");
            return .{
                .name = try unescape(gpa, text(b, "name")),
                .arch = text(b, "arch"),
                .epoch = attr(v.tag, "epoch") orelse "0",
                .ver = try unescape(gpa, attr(v.tag, "ver") orelse ""),
                .rel = try unescape(gpa, attr(v.tag, "rel") orelse ""),
                .href = try unescape(gpa, href),
                .sha256 = hex,
                .size = if (size) |s| std.fmt.parseInt(u64, attr(s.tag, "package") orelse "0", 10) catch 0 else 0,
                .summary = try unescape(gpa, text(b, "summary")),
                .provides = try entries(gpa, b, "rpm:provides"),
                .requires = try entries(gpa, b, "rpm:requires"),
                .files = try files(gpa, b),
            };
        }
        return null;
    }
};

fn entries(gpa: Allocator, b: []const u8, list: []const u8) ![]const []const u8 {
    const l = element(b, 0, list) orelse return &.{};
    var out: std.ArrayList([]const u8) = .empty;
    var pos: usize = 0;
    while (element(l.body, pos, "rpm:entry")) |e| {
        pos = e.end;
        const n = attr(e.tag, "name") orelse continue;
        try out.append(gpa, try unescape(gpa, n));
    }
    return out.items;
}

fn files(gpa: Allocator, b: []const u8) ![]const []const u8 {
    var out: std.ArrayList([]const u8) = .empty;
    var pos: usize = 0;
    while (element(b, pos, "file")) |e| {
        pos = e.end;
        try out.append(gpa, try unescape(gpa, mem.trim(u8, e.body, " \t\r\n")));
    }
    return out.items;
}

pub fn archOk(machine: []const u8, a: []const u8) bool {
    return mem.eql(u8, a, machine) or mem.eql(u8, a, "noarch");
}

test "repomd and primary packages" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const md = try parseRepomd(
        \\<repomd><data type="filelists"><checksum type="sha256">eafd3163f30ff6c23a4d7ee49ba54fa0333bc225fabcb182e70d71fe4039691c</checksum><location href="repodata/f.xml.gz"/></data>
        \\<data type="primary">
        \\  <checksum type="sha256">18a3dd5a45dc663540728e60d2ab8f0d691cbc7794281c5a2ce82cd8d11374f5</checksum>
        \\  <location href="repodata/18a3-primary.xml.zst"/>
        \\  <size>13936</size>
        \\</data></repomd>
    , "primary");
    try std.testing.expectEqualStrings("repodata/18a3-primary.xml.zst", md.href);
    try std.testing.expectEqual(@as(u64, 13936), md.size);
    try std.testing.expectError(error.BadRepomd, parseRepomd("<repomd></repomd>", "primary"));

    var it: Packages = .{ .xml =
        \\<metadata packages="2">
        \\<package type="rpm">
        \\  <name>htop</name><arch>x86_64</arch>
        \\  <version epoch="0" ver="3.3.0" rel="5.fc43"/>
        \\  <checksum type="sha256" pkgid="YES">0d3ef95c37b50412d521df6427db2568e834c54900b54350fa09f0ae290376bb</checksum>
        \\  <summary>Interactive process viewer &amp; more</summary>
        \\  <size package="181234" installed="400000" archive="401000"/>
        \\  <location href="Packages/h/htop-3.3.0-5.fc43.x86_64.rpm"/>
        \\  <format>
        \\    <rpm:provides><rpm:entry name="htop" flags="EQ" epoch="0" ver="3.3.0" rel="5.fc43"/><rpm:entry name="htop(x86-64)"/></rpm:provides>
        \\    <rpm:requires><rpm:entry name="libncursesw.so.6()(64bit)"/><rpm:entry name="libc.so.6(GLIBC_2.34)(64bit)"/></rpm:requires>
        \\    <file>/usr/bin/htop</file>
        \\  </format>
        \\</package>
        \\<package type="rpm"><name>bad</name><arch>x86_64</arch><version ver="1" rel="1"/><checksum type="md5">00</checksum><location href="x.rpm"/></package>
        \\</metadata>
    };
    const p = (try it.next(a)).?;
    try std.testing.expectEqualStrings("htop", p.name);
    try std.testing.expectEqualStrings("3.3.0", p.ver);
    try std.testing.expectEqualStrings("Interactive process viewer & more", p.summary);
    try std.testing.expectEqual(@as(u64, 181234), p.size);
    try std.testing.expectEqual(@as(usize, 2), p.provides.len);
    try std.testing.expectEqualStrings("libncursesw.so.6()(64bit)", p.requires[0]);
    try std.testing.expectEqualStrings("/usr/bin/htop", p.files[0]);
    try std.testing.expect(try it.next(a) == null);
    try std.testing.expect(archOk("x86_64", "noarch") and !archOk("x86_64", "aarch64"));
}
