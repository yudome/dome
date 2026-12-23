const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const mem = std.mem;

pub const Clause = struct {
    text: []const u8,
    alts: []const []const u8,
};

pub fn soKey(gpa: Allocator, soname: []const u8) ![]const u8 {
    return std.fmt.allocPrint(gpa, "so:{s}", .{soname});
}

pub fn normLib(gpa: Allocator, name: []const u8) ![]const u8 {
    var s = name;
    if (mem.endsWith(u8, s, "t64")) s = s[0 .. s.len - 3];
    var out: std.ArrayList(u8) = .empty;
    try out.appendSlice(gpa, "sn:");
    var i: usize = 0;
    while (i < s.len) : (i += 1) {
        if (mem.startsWith(u8, s[i..], ".so") and (i + 3 == s.len or s[i + 3] == '.')) {
            i += 2;
            continue;
        }
        const c = std.ascii.toLower(s[i]);
        if (c == '-' or c == '.' or c == '_') continue;
        try out.append(gpa, c);
    }
    return out.items;
}

pub fn pyDist(gpa: Allocator, name: []const u8) ![]const u8 {
    var out: std.ArrayList(u8) = .empty;
    try out.appendSlice(gpa, "pyd:");
    var sep = false;
    for (name) |ch| {
        if (ch == '-' or ch == '_' or ch == '.') {
            sep = true;
            continue;
        }
        if (sep and out.items.len > 4) try out.append(gpa, '-');
        sep = false;
        try out.append(gpa, std.ascii.toLower(ch));
    }
    return out.items;
}

pub fn perlKey(gpa: Allocator, module: []const u8) ![]const u8 {
    return std.ascii.allocLowerString(gpa, try std.fmt.allocPrint(gpa, "pl:{s}", .{module}));
}

pub fn binKey(gpa: Allocator, path: []const u8) !?[]const u8 {
    const p = mem.trimStart(u8, path, "/");
    inline for (.{ "usr/local/bin/", "usr/local/sbin/", "usr/bin/", "usr/sbin/", "bin/", "sbin/" }) |d| {
        if (mem.startsWith(u8, p, d) and p.len > d.len and mem.findScalar(u8, p[d.len..], '/') == null)
            return try std.fmt.allocPrint(gpa, "bin:{s}", .{p[d.len..]});
    }
    return null;
}

const debian_tools = std.StaticStringMap(void).initComptime(.{
    .{"debconf"},  .{"debconf-2.0"}, .{"dpkg"},         .{"apt"},                 .{"adduser"},
    .{"lsb-base"}, .{"ucf"},         .{"insserv"},      .{"init-system-helpers"}, .{"sensible-utils"},
    .{"cdebconf"}, .{"libc-bin"},    .{"install-info"}, .{"dpkg-dev"},            .{"systemd-sysv"},
});

pub fn debTool(name: []const u8) bool {
    return debian_tools.has(name) or mem.startsWith(u8, name, "dh-");
}

pub fn debKeys(gpa: Allocator, raw: []const u8) ![]const []const u8 {
    const name = raw[0 .. mem.findScalar(u8, raw, ':') orelse raw.len];
    var out: std.ArrayList([]const u8) = .empty;
    try out.append(gpa, try std.fmt.allocPrint(gpa, "pkg:{s}", .{name}));
    if (mem.startsWith(u8, name, "python3-") and name.len > 8) {
        const mod = name[8..];
        try out.append(gpa, try std.fmt.allocPrint(gpa, "py:{s}", .{try mem.replaceOwned(u8, gpa, mod, "-", "_")}));
        try out.append(gpa, try pyDist(gpa, mod));
        try out.append(gpa, try std.fmt.allocPrint(gpa, "pkg:python-{s}", .{mod}));
    } else if (mem.startsWith(u8, name, "lib") and mem.endsWith(u8, name, "-perl") and name.len > 8) {
        try out.append(gpa, try perlKey(gpa, try mem.replaceOwned(u8, gpa, name[3 .. name.len - 5], "-", "::")));
        try out.append(gpa, try std.fmt.allocPrint(gpa, "pkg:perl-{s}", .{name[3 .. name.len - 5]}));
    } else if (mem.startsWith(u8, name, "lib") and name.len > 3 and !mem.endsWith(u8, name, "-dev") and !mem.endsWith(u8, name, "-common") and !mem.endsWith(u8, name, "-data")) {
        try out.append(gpa, try normLib(gpa, name));
    }
    try out.append(gpa, try std.fmt.allocPrint(gpa, "bin:{s}", .{name}));
    if (mem.endsWith(u8, name, "t64")) try out.append(gpa, try std.fmt.allocPrint(gpa, "pkg:{s}", .{name[0 .. name.len - 3]}));
    return out.items;
}

pub fn parseDebDepends(gpa: Allocator, field: []const u8) ![]Clause {
    var out: std.ArrayList(Clause) = .empty;
    var clauses = mem.splitScalar(u8, field, ',');
    while (clauses.next()) |raw| {
        const text = mem.trim(u8, raw, " \t\r\n");
        if (text.len == 0) continue;
        var alts: std.ArrayList([]const u8) = .empty;
        var it = mem.splitScalar(u8, text, '|');
        var tool = false;
        while (it.next()) |a_raw| {
            var a = mem.trim(u8, a_raw, " \t\r\n");
            if (mem.findAny(u8, a, " (<[")) |i| a = a[0..i];
            if (a.len == 0) continue;
            if (debTool(a) or debTool(a[0 .. mem.findScalar(u8, a, ':') orelse a.len])) tool = true;
            try alts.append(gpa, a);
        }
        if (tool or alts.items.len == 0) continue;
        try out.append(gpa, .{ .text = text, .alts = alts.items });
    }
    return out.items;
}

pub fn rpmKeys(gpa: Allocator, raw: []const u8) !?[]const []const u8 {
    const dep = mem.trim(u8, raw, " \t");
    if (dep.len == 0) return null;
    var out: std.ArrayList([]const u8) = .empty;
    if (dep[0] == '/') {
        if (try binKey(gpa, dep)) |k| {
            try out.append(gpa, k);
        } else try out.append(gpa, try std.fmt.allocPrint(gpa, "path:{s}", .{dep}));
        return out.items;
    }
    const paren = mem.findScalar(u8, dep, '(');
    const head = dep[0 .. paren orelse dep.len];
    const inner = if (paren) |p| dep[p + 1 .. mem.findScalarPos(u8, dep, p, ')') orelse dep.len] else "";
    if (mem.eql(u8, head, "rpmlib") or mem.eql(u8, head, "rtld") or mem.eql(u8, head, "config") or mem.eql(u8, head, "font") or mem.eql(u8, head, "mimehandler") or mem.eql(u8, head, "application") or mem.eql(u8, head, "metainfo") or mem.eql(u8, head, "firmware") or mem.eql(u8, head, "group") or mem.eql(u8, head, "user") or mem.eql(u8, head, "bundled") or mem.eql(u8, head, "debuginfo")) return null;
    if (mem.find(u8, head, ".so") != null) {
        if (!mem.endsWith(u8, dep, "(64bit)") and @sizeOf(usize) == 8) return null;
        try out.append(gpa, try soKey(gpa, head));
        try out.append(gpa, try normLib(gpa, head));
        return out.items;
    }
    if (mem.eql(u8, head, "perl")) {
        if (inner.len == 0 or inner[0] == ':') {
            try out.append(gpa, "bin:perl");
        } else try out.append(gpa, try perlKey(gpa, inner));
        return out.items;
    }
    if (mem.eql(u8, head, "python") and mem.eql(u8, inner, "abi")) {
        try out.append(gpa, "bin:python3");
        return out.items;
    }
    if (mem.startsWith(u8, head, "python3") and mem.endsWith(u8, head, "dist")) {
        try out.append(gpa, try pyDist(gpa, inner));
        try out.append(gpa, try std.fmt.allocPrint(gpa, "py:{s}", .{try std.ascii.allocLowerString(gpa, try mem.replaceOwned(u8, gpa, inner, "-", "_"))}));
        return out.items;
    }
    if (mem.eql(u8, head, "pkgconfig")) {
        try out.append(gpa, try std.fmt.allocPrint(gpa, "pc:{s}", .{inner}));
        return out.items;
    }
    if (paren != null) {
        try out.append(gpa, try std.fmt.allocPrint(gpa, "pkg:{s}", .{dep}));
        try out.append(gpa, try std.fmt.allocPrint(gpa, "pkg:{s}", .{head}));
        return out.items;
    }
    try out.append(gpa, try std.fmt.allocPrint(gpa, "pkg:{s}", .{dep}));
    if (mem.startsWith(u8, dep, "python3-") and dep.len > 8) {
        try out.append(gpa, try std.fmt.allocPrint(gpa, "py:{s}", .{try mem.replaceOwned(u8, gpa, dep[8..], "-", "_")}));
        try out.append(gpa, try pyDist(gpa, dep[8..]));
        try out.append(gpa, try std.fmt.allocPrint(gpa, "pkg:python-{s}", .{dep[8..]}));
    }
    if (mem.startsWith(u8, dep, "lib") and dep.len > 3) try out.append(gpa, try normLib(gpa, dep));
    try out.append(gpa, try std.fmt.allocPrint(gpa, "bin:{s}", .{dep}));
    return out.items;
}

pub fn parseRich(gpa: Allocator, dep: []const u8) ![]const []const u8 {
    var out: std.ArrayList([]const u8) = .empty;
    var t = mem.trim(u8, dep, " ");
    if (t.len > 1 and t[0] == '(' and t[t.len - 1] == ')') t = t[1 .. t.len - 1];
    if (mem.find(u8, t, " if ")) |i| t = t[0..i];
    if (mem.find(u8, t, " unless ")) |i| t = t[0..i];
    if (mem.find(u8, t, " with ")) |i| t = t[0..i];
    var it = mem.splitSequence(u8, t, " or ");
    while (it.next()) |a_raw| {
        var a = mem.trim(u8, a_raw, " ");
        while (a.len > 1 and a[0] == '(' and a[a.len - 1] == ')') a = mem.trim(u8, a[1 .. a.len - 1], " ");
        if (mem.findAny(u8, a, " <>=")) |i| {
            if (mem.findScalar(u8, a, '(') == null or i < mem.findScalar(u8, a, '(').?) a = a[0..i];
        }
        if (a.len > 0) try out.append(gpa, a);
    }
    return out.items;
}

pub fn isElf(head: []const u8) bool {
    return head.len >= 4 and mem.eql(u8, head[0..4], "\x7fELF");
}

pub fn shebang(head: []const u8) ?[]const u8 {
    if (!mem.startsWith(u8, head, "#!")) return null;
    const line = mem.trim(u8, head[2 .. mem.findScalar(u8, head, '\n') orelse return null], " \t\r");
    var it = mem.tokenizeAny(u8, line, " \t");
    const interp = it.next() orelse return null;
    if (mem.eql(u8, std.fs.path.basename(interp), "env")) {
        while (it.next()) |a| if (a.len > 0 and a[0] != '-') return a;
        return null;
    }
    return interp;
}

fn inRange(off: u64, len: u64, max: u64) bool {
    return off <= max and len <= max - off;
}

fn at(base: u64, off: u64) !u64 {
    return std.math.add(u64, base, off) catch error.Malformed;
}

fn sections(io: Io, gpa: Allocator, f: Io.File, base: u64, max: u64) !?[]const std.elf.Elf64_Shdr {
    var eh: [64]u8 = undefined;
    if (try f.readPositionalAll(io, &eh, base) != eh.len or !isElf(&eh) or eh[std.elf.EI.CLASS] != std.elf.ELFCLASS64 or eh[std.elf.EI.DATA] != std.elf.ELFDATA2LSB) return null;
    const shoff = mem.readInt(u64, eh[0x28..0x30], .little);
    const shnum = mem.readInt(u16, eh[0x3c..0x3e], .little);
    if (shnum == 0 or shnum > 4096) return null;
    const size = @as(u64, shnum) * @sizeOf(std.elf.Elf64_Shdr);
    if (!inRange(shoff, size, max)) return null;
    const shdrs = try gpa.alloc(std.elf.Elf64_Shdr, shnum);
    if (try f.readPositionalAll(io, mem.sliceAsBytes(shdrs), try at(base, shoff)) != size) return null;
    return shdrs;
}

const Section = struct { raw: []const u8, strs: []const u8 };

fn section(io: Io, gpa: Allocator, f: Io.File, base: u64, max: u64, sh: std.elf.Elf64_Shdr, shdrs: []const std.elf.Elf64_Shdr) !?Section {
    if (sh.sh_link >= shdrs.len) return null;
    const st = shdrs[sh.sh_link];
    if (sh.sh_size == 0 or sh.sh_size > 1 << 20 or st.sh_size > 1 << 24) return null;
    if (!inRange(sh.sh_offset, sh.sh_size, max) or !inRange(st.sh_offset, st.sh_size, max)) return null;
    const raw = try gpa.alloc(u8, @intCast(sh.sh_size));
    if (try f.readPositionalAll(io, raw, try at(base, sh.sh_offset)) != raw.len) return null;
    const strs = try gpa.alloc(u8, @intCast(st.sh_size));
    if (try f.readPositionalAll(io, strs, try at(base, st.sh_offset)) != strs.len) return null;
    return .{ .raw = raw, .strs = strs };
}

pub fn needed(io: Io, gpa: Allocator, f: Io.File, base: u64, max: u64) ![]const []const u8 {
    const shdrs = (try sections(io, gpa, f, base, max)) orelse return &.{};
    var out: std.ArrayList([]const u8) = .empty;
    for (shdrs) |sh| {
        if (sh.sh_type != std.elf.SHT_DYNAMIC) continue;
        const s = (try section(io, gpa, f, base, max, sh, shdrs)) orelse continue;
        var i: usize = 0;
        while (i + 16 <= s.raw.len) : (i += 16) {
            const tag = mem.readInt(u64, s.raw[i..][0..8], .little);
            const val = mem.readInt(u64, s.raw[i + 8 ..][0..8], .little);
            if (tag == std.elf.DT_NEEDED and val < s.strs.len) try out.append(gpa, mem.sliceTo(s.strs[@intCast(val)..], 0));
        }
    }
    return out.items;
}

pub const LibVersions = struct { lib: []const u8, versions: []const []const u8 };

fn strAt(strs: []const u8, off: u32) ![]const u8 {
    if (off >= strs.len) return error.Malformed;
    return mem.sliceTo(strs[off..], 0);
}

pub fn parseVerneed(gpa: Allocator, raw: []const u8, strs: []const u8) ![]const LibVersions {
    var out: std.ArrayList(LibVersions) = .empty;
    var off: usize = 0;
    while (off < raw.len) {
        if (off + 16 > raw.len) return error.Malformed;
        if (mem.readInt(u16, raw[off..][0..2], .little) != 1) return error.Malformed;
        const cnt = mem.readInt(u16, raw[off + 2 ..][0..2], .little);
        const lib = try strAt(strs, mem.readInt(u32, raw[off + 4 ..][0..4], .little));
        const aux = mem.readInt(u32, raw[off + 8 ..][0..4], .little);
        const next = mem.readInt(u32, raw[off + 12 ..][0..4], .little);
        var aoff = std.math.add(usize, off, aux) catch return error.Malformed;
        var versions: std.ArrayList([]const u8) = .empty;
        var n: u16 = 0;
        while (n < cnt) : (n += 1) {
            if (aoff + 16 > raw.len) return error.Malformed;
            const flags = mem.readInt(u16, raw[aoff + 4 ..][0..2], .little);
            const name = try strAt(strs, mem.readInt(u32, raw[aoff + 8 ..][0..4], .little));
            const anext = mem.readInt(u32, raw[aoff + 12 ..][0..4], .little);
            if (flags & 0x2 == 0 and name.len > 0) try versions.append(gpa, name);
            if (n + 1 == cnt) break;
            if (anext < 16) return error.Malformed;
            aoff = std.math.add(usize, aoff, anext) catch return error.Malformed;
        }
        if (lib.len > 0 and versions.items.len > 0) try out.append(gpa, .{ .lib = lib, .versions = versions.items });
        if (next == 0) return out.items;
        if (next < 16) return error.Malformed;
        off = std.math.add(usize, off, next) catch return error.Malformed;
    }
    return out.items;
}

pub fn parseVerdef(gpa: Allocator, raw: []const u8, strs: []const u8) ![]const []const u8 {
    var out: std.ArrayList([]const u8) = .empty;
    var off: usize = 0;
    while (off < raw.len) {
        if (off + 20 > raw.len) return error.Malformed;
        if (mem.readInt(u16, raw[off..][0..2], .little) != 1) return error.Malformed;
        const cnt = mem.readInt(u16, raw[off + 6 ..][0..2], .little);
        const aux = mem.readInt(u32, raw[off + 12 ..][0..4], .little);
        const next = mem.readInt(u32, raw[off + 16 ..][0..4], .little);
        var aoff = std.math.add(usize, off, aux) catch return error.Malformed;
        var n: u16 = 0;
        while (n < cnt) : (n += 1) {
            if (aoff + 8 > raw.len) return error.Malformed;
            const name = try strAt(strs, mem.readInt(u32, raw[aoff..][0..4], .little));
            const anext = mem.readInt(u32, raw[aoff + 4 ..][0..4], .little);
            if (name.len > 0) try out.append(gpa, name);
            if (n + 1 == cnt) break;
            if (anext < 8) return error.Malformed;
            aoff = std.math.add(usize, aoff, anext) catch return error.Malformed;
        }
        if (next == 0) return out.items;
        if (next < 20) return error.Malformed;
        off = std.math.add(usize, off, next) catch return error.Malformed;
    }
    return out.items;
}

pub fn verneeds(io: Io, gpa: Allocator, f: Io.File, base: u64, max: u64) ![]const LibVersions {
    const shdrs = (try sections(io, gpa, f, base, max)) orelse return &.{};
    for (shdrs) |sh| {
        if (sh.sh_type != std.elf.SHT_GNU_VERNEED) continue;
        const s = (try section(io, gpa, f, base, max, sh, shdrs)) orelse continue;
        return parseVerneed(gpa, s.raw, s.strs);
    }
    return &.{};
}

pub fn definitions(io: Io, gpa: Allocator, f: Io.File, base: u64, max: u64) ![]const []const u8 {
    const shdrs = (try sections(io, gpa, f, base, max)) orelse return &.{};
    for (shdrs) |sh| {
        if (sh.sh_type != std.elf.SHT_GNU_VERDEF) continue;
        const s = (try section(io, gpa, f, base, max, sh, shdrs)) orelse continue;
        return parseVerdef(gpa, s.raw, s.strs);
    }
    return &.{};
}

test "library names and sonames meet in one normal form" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const pairs = [_][2][]const u8{
        .{ "libglib2.0-0t64", "libglib-2.0.so.0" }, .{ "libgtk-3-0", "libgtk-3.so.0" }, .{ "libstdc++6", "libstdc++.so.6" },
        .{ "libc6", "libc.so.6" },                  .{ "libgcc-s1", "libgcc_s.so.1" },  .{ "libdbus-1-3", "libdbus-1.so.3" },
        .{ "libasound2t64", "libasound.so.2" },     .{ "libnss3", "libnss3.so" },       .{ "libX11-6", "libX11.so.6" },
        .{ "libsecret-1-0", "libsecret-1.so.0" },   .{ "libxss1", "libXss.so.1" },      .{ "libappindicator3-1", "libappindicator3.so.1" },
    };
    for (pairs) |p| try std.testing.expectEqualStrings(try normLib(a, p[1]), try normLib(a, p[0]));
    try std.testing.expect(!mem.eql(u8, try normLib(a, "libssl3"), try normLib(a, "libssl.so.1.1")));
    try std.testing.expectEqualStrings("pyd:pyyaml", try pyDist(a, "PyYAML"));
    try std.testing.expectEqualStrings("pyd:typing-extensions", try pyDist(a, "typing_extensions"));
    try std.testing.expectEqualStrings("pl:file::which", try perlKey(a, "File::Which"));
    try std.testing.expectEqualStrings("bin:sh", (try binKey(a, "/bin/sh")).?);
    try std.testing.expectEqualStrings("bin:env", (try binKey(a, "/usr/bin/env")).?);
    try std.testing.expect(try binKey(a, "/usr/share/x") == null);
}

test "debian depends become clauses without packaging tools" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const c = try parseDebDepends(a, "libc6 (>= 2.34), libgtk-3-0t64 | libgtk-4-1, debconf (>= 0.5) | debconf-2.0, python3:any, xdg-utils, libfoo1 [amd64]");
    try std.testing.expectEqual(@as(usize, 5), c.len);
    try std.testing.expectEqualStrings("libc6", c[0].alts[0]);
    try std.testing.expectEqual(@as(usize, 2), c[1].alts.len);
    try std.testing.expectEqualStrings("python3:any", c[2].alts[0]);
    try std.testing.expectEqualStrings("pkg:python3", (try debKeys(a, c[2].alts[0]))[0]);
    try std.testing.expectEqualStrings("xdg-utils", c[3].alts[0]);
    try std.testing.expectEqualStrings("libfoo1", c[4].alts[0]);
    const k = try debKeys(a, "python3-requests");
    try std.testing.expectEqualStrings("py:requests", k[1]);
    const p = try debKeys(a, "libfile-which-perl");
    try std.testing.expectEqualStrings("pl:file::which", p[1]);
    const l = try debKeys(a, "libglib2.0-0t64");
    try std.testing.expectEqualStrings("sn:libglib200", l[1]);
}

test "rpm requires become lookup keys" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    try std.testing.expect(try rpmKeys(a, "rpmlib(CompressedFileNames)") == null);
    try std.testing.expect(try rpmKeys(a, "rtld(GNU_HASH)") == null);
    try std.testing.expect(try rpmKeys(a, "config(foo)") == null);
    try std.testing.expect(try rpmKeys(a, "libc.so.6(GLIBC_2.2.5)") == null);
    try std.testing.expectEqualStrings("so:libc.so.6", (try rpmKeys(a, "libc.so.6(GLIBC_2.34)(64bit)")).?[0]);
    try std.testing.expectEqualStrings("so:libz.so.1", (try rpmKeys(a, "libz.so.1()(64bit)")).?[0]);
    try std.testing.expectEqualStrings("bin:sh", (try rpmKeys(a, "/bin/sh")).?[0]);
    try std.testing.expectEqualStrings("path:/etc/foo.conf", (try rpmKeys(a, "/etc/foo.conf")).?[0]);
    try std.testing.expectEqualStrings("pl:json::pp", (try rpmKeys(a, "perl(JSON::PP)")).?[0]);
    try std.testing.expectEqualStrings("bin:perl", (try rpmKeys(a, "perl(:MODULE_COMPAT_5.40.0)")).?[0]);
    try std.testing.expectEqualStrings("pyd:pyyaml", (try rpmKeys(a, "python3.13dist(pyyaml)")).?[0]);
    try std.testing.expectEqualStrings("bin:python3", (try rpmKeys(a, "python(abi)")).?[0]);
    try std.testing.expectEqualStrings("pc:gtk+-3.0", (try rpmKeys(a, "pkgconfig(gtk+-3.0)")).?[0]);
    try std.testing.expectEqualStrings("pkg:bash", (try rpmKeys(a, "bash")).?[0]);
    const r = try parseRich(a, "(dnf-command(config-manager) or yum-utils)");
    try std.testing.expectEqual(@as(usize, 2), r.len);
    try std.testing.expectEqualStrings("dnf-command(config-manager)", r[0]);
    try std.testing.expectEqualStrings("yum-utils", r[1]);
    const r2 = try parseRich(a, "(libfoo >= 2 if bar)");
    try std.testing.expectEqualStrings("libfoo", r2[0]);
}

test "shebangs name their interpreter" {
    try std.testing.expectEqualStrings("/bin/sh", shebang("#!/bin/sh\necho").?);
    try std.testing.expectEqualStrings("python3", shebang("#!/usr/bin/env python3\n").?);
    try std.testing.expectEqualStrings("bash", shebang("#! /usr/bin/env -S bash -e\n").?);
    try std.testing.expect(shebang("echo") == null);
}

fn put16(b: []u8, off: usize, v: u16) void {
    mem.writeInt(u16, b[off..][0..2], v, .little);
}

fn put32(b: []u8, off: usize, v: u32) void {
    mem.writeInt(u32, b[off..][0..4], v, .little);
}

fn elfFixture(gpa: Allocator, sh_type: u32, sect: []const u8, strs: []const u8) ![]u8 {
    var b: std.ArrayList(u8) = .empty;
    errdefer b.deinit(gpa);
    try b.appendNTimes(gpa, 0, 64);
    const str_off = b.items.len;
    try b.appendSlice(gpa, strs);
    const sect_off = b.items.len;
    try b.appendSlice(gpa, sect);
    const sh_off = mem.alignForward(usize, b.items.len, 8);
    try b.appendNTimes(gpa, 0, sh_off - b.items.len + 3 * 64);
    const eh = b.items[0..64];
    eh[0] = 0x7f;
    eh[1] = 'E';
    eh[2] = 'L';
    eh[3] = 'F';
    eh[4] = 2;
    eh[5] = 1;
    eh[6] = 1;
    mem.writeInt(u64, eh[0x28..0x30], sh_off, .little);
    mem.writeInt(u16, eh[0x3a..0x3c], 64, .little);
    mem.writeInt(u16, eh[0x3c..0x3e], 3, .little);
    const strsh = b.items[sh_off + 64 .. sh_off + 128];
    mem.writeInt(u32, strsh[4..8], std.elf.SHT_STRTAB, .little);
    mem.writeInt(u64, strsh[24..32], str_off, .little);
    mem.writeInt(u64, strsh[32..40], strs.len, .little);
    const sectsh = b.items[sh_off + 128 .. sh_off + 192];
    mem.writeInt(u32, sectsh[4..8], sh_type, .little);
    mem.writeInt(u64, sectsh[24..32], sect_off, .little);
    mem.writeInt(u64, sectsh[32..40], sect.len, .little);
    mem.writeInt(u32, sectsh[40..44], 1, .little);
    return b.toOwnedSlice(gpa);
}

test "version needs and definitions parse with bounds" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const strs = "\x00libtinfo.so.6\x00NCURSES6_TINFO_6.6.current\x00";
    var vn: [32]u8 = @splat(0);
    put16(&vn, 0, 1);
    put16(&vn, 2, 1);
    put32(&vn, 4, 1);
    put32(&vn, 8, 16);
    put32(&vn, 24, 15);
    const reqs = try parseVerneed(a, &vn, strs);
    try std.testing.expectEqual(@as(usize, 1), reqs.len);
    try std.testing.expectEqualStrings("libtinfo.so.6", reqs[0].lib);
    try std.testing.expectEqualStrings("NCURSES6_TINFO_6.6.current", reqs[0].versions[0]);
    try std.testing.expectError(error.Malformed, parseVerneed(a, vn[0..10], strs));
    var bad = vn;
    put32(&bad, 8, 100);
    try std.testing.expectError(error.Malformed, parseVerneed(a, &bad, strs));
    bad = vn;
    put32(&bad, 24, 999);
    try std.testing.expectError(error.Malformed, parseVerneed(a, &bad, strs));
    bad = vn;
    put32(&bad, 12, 1);
    try std.testing.expectError(error.Malformed, parseVerneed(a, &bad, strs));

    const def_strs = "\x00NCURSES6_TINFO_6.6.20251230\x00";
    var vd: [28]u8 = @splat(0);
    put16(&vd, 0, 1);
    put16(&vd, 6, 1);
    put32(&vd, 12, 20);
    put32(&vd, 20, 1);
    const defs = try parseVerdef(a, &vd, def_strs);
    try std.testing.expectEqual(@as(usize, 1), defs.len);
    try std.testing.expectEqualStrings("NCURSES6_TINFO_6.6.20251230", defs[0]);
    try std.testing.expectError(error.Malformed, parseVerdef(a, vd[0..10], def_strs));
    var bad_vd: [20]u8 = @splat(0);
    put16(&bad_vd, 0, 1);
    put16(&bad_vd, 6, 1);
    put32(&bad_vd, 12, 100);
    try std.testing.expectError(error.Malformed, parseVerdef(a, &bad_vd, def_strs));
}

test "version sections are found in an ELF" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const strs = "\x00libtinfo.so.6\x00NCURSES6_TINFO_6.6.current\x00";
    var vn: [32]u8 = @splat(0);
    put16(&vn, 0, 1);
    put16(&vn, 2, 1);
    put32(&vn, 4, 1);
    put32(&vn, 8, 16);
    put32(&vn, 24, 15);
    const bytes = try elfFixture(a, std.elf.SHT_GNU_VERNEED, &vn, strs);

    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const path = try std.fmt.allocPrint(std.testing.allocator, ".zig-cache/tmp/{s}/vn.elf", .{tmp.sub_path});
    defer std.testing.allocator.free(path);
    try Io.Dir.cwd().writeFile(std.testing.io, .{ .sub_path = path, .data = bytes });
    const f = try Io.Dir.cwd().openFile(std.testing.io, path, .{});
    defer f.close(std.testing.io);
    const reqs = try verneeds(std.testing.io, a, f, 0, bytes.len);
    try std.testing.expectEqual(@as(usize, 1), reqs.len);
    try std.testing.expectEqualStrings("libtinfo.so.6", reqs[0].lib);
    try std.testing.expectEqualStrings("NCURSES6_TINFO_6.6.current", reqs[0].versions[0]);

    const def_strs = "\x00NCURSES6_TINFO_6.6.20251230\x00";
    var vd: [28]u8 = @splat(0);
    put16(&vd, 0, 1);
    put16(&vd, 6, 1);
    put32(&vd, 12, 20);
    put32(&vd, 20, 1);
    const defs_bytes = try elfFixture(a, std.elf.SHT_GNU_VERDEF, &vd, def_strs);
    const def_path = try std.fmt.allocPrint(std.testing.allocator, ".zig-cache/tmp/{s}/vd.elf", .{tmp.sub_path});
    defer std.testing.allocator.free(def_path);
    try Io.Dir.cwd().writeFile(std.testing.io, .{ .sub_path = def_path, .data = defs_bytes });
    const df = try Io.Dir.cwd().openFile(std.testing.io, def_path, .{});
    defer df.close(std.testing.io);
    const defs = try definitions(std.testing.io, a, df, 0, defs_bytes.len);
    try std.testing.expectEqual(@as(usize, 1), defs.len);
    try std.testing.expectEqualStrings("NCURSES6_TINFO_6.6.20251230", defs[0]);
}
