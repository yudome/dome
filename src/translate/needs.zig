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
    .{"debconf"},    .{"debconf-2.0"}, .{"dpkg"},          .{"apt"},                 .{"adduser"},
    .{"lsb-base"},   .{"ucf"},         .{"insserv"},       .{"init-system-helpers"}, .{"sensible-utils"},
    .{"cdebconf"},   .{"libc-bin"},    .{"install-info"},  .{"dpkg-dev"},            .{"systemd-sysv"},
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

pub fn needed(io: Io, gpa: Allocator, f: Io.File, base: u64, max: u64) ![]const []const u8 {
    var eh: [64]u8 = undefined;
    if (try f.readPositionalAll(io, &eh, base) != eh.len or !isElf(&eh) or eh[std.elf.EI.CLASS] != std.elf.ELFCLASS64 or eh[std.elf.EI.DATA] != std.elf.ELFDATA2LSB) return &.{};
    const shoff = mem.readInt(u64, eh[0x28..0x30], .little);
    const shnum = mem.readInt(u16, eh[0x3c..0x3e], .little);
    if (shnum == 0 or shoff >= max or shnum > 4096) return &.{};
    const shdrs = try gpa.alloc(std.elf.Elf64_Shdr, shnum);
    if (try f.readPositionalAll(io, mem.sliceAsBytes(shdrs), base + shoff) != shnum * @sizeOf(std.elf.Elf64_Shdr)) return &.{};
    var out: std.ArrayList([]const u8) = .empty;
    for (shdrs) |sh| {
        if (sh.sh_type != std.elf.SHT_DYNAMIC or sh.sh_link >= shdrs.len or sh.sh_size > 1 << 20 or shdrs[sh.sh_link].sh_size > 1 << 24) continue;
        if (sh.sh_offset + sh.sh_size > max or shdrs[sh.sh_link].sh_offset + shdrs[sh.sh_link].sh_size > max) continue;
        const dyn = try gpa.alloc(std.elf.Elf64_Dyn, sh.sh_size / @sizeOf(std.elf.Elf64_Dyn));
        _ = try f.readPositionalAll(io, mem.sliceAsBytes(dyn), base + sh.sh_offset);
        const strs = try gpa.alloc(u8, shdrs[sh.sh_link].sh_size);
        _ = try f.readPositionalAll(io, strs, base + shdrs[sh.sh_link].sh_offset);
        for (dyn) |d| if (d.d_tag == std.elf.DT_NEEDED and d.d_val < strs.len) try out.append(gpa, mem.sliceTo(strs[d.d_val..], 0));
    }
    return out.items;
}

test "library names and sonames meet in one normal form" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const pairs = [_][2][]const u8{
        .{ "libglib2.0-0t64", "libglib-2.0.so.0" }, .{ "libgtk-3-0", "libgtk-3.so.0" },   .{ "libstdc++6", "libstdc++.so.6" },
        .{ "libc6", "libc.so.6" },                  .{ "libgcc-s1", "libgcc_s.so.1" },    .{ "libdbus-1-3", "libdbus-1.so.3" },
        .{ "libasound2t64", "libasound.so.2" },     .{ "libnss3", "libnss3.so" },         .{ "libX11-6", "libX11.so.6" },
        .{ "libsecret-1-0", "libsecret-1.so.0" },   .{ "libxss1", "libXss.so.1" },        .{ "libappindicator3-1", "libappindicator3.so.1" },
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
