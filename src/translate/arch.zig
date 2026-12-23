const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const mem = std.mem;
const unpack = @import("../core/unpack.zig");
const pacmanconf = @import("../core/pacmanconf.zig");
const runCapture = @import("../ctx.zig").runCapture;
const ui = @import("../ui/mod.zig");
const needs = @import("needs.zig");
const pkgw = @import("pkg.zig");
const dbmod = @import("db.zig");
const Db = dbmod.Db;
const Builder = dbmod.Builder;

pub const Source = struct {
    io: Io,
    gpa: Allocator,
    dbpath: []const u8,
    repos: []const []const u8,
    cache_dir: []const u8,
    pacman_conf: []const u8,
};

pub fn sonameOf(gpa: Allocator, provide: []const u8) !?[]const u8 {
    const eq = mem.findScalar(u8, provide, '=');
    const name = provide[0 .. eq orelse provide.len];
    if (mem.find(u8, name, ".so") == null) return null;
    var ver = if (eq) |i| provide[i + 1 ..] else "";
    if (mem.endsWith(u8, ver, "-32")) return null;
    if (mem.endsWith(u8, ver, "-64")) ver = ver[0 .. ver.len - 3];
    if (ver.len == 0 or mem.eql(u8, ver, name)) return name;
    return try std.fmt.allocPrint(gpa, "{s}.{s}", .{ name, ver });
}

fn addSo(b: *Builder, gpa: Allocator, soname: []const u8, pkg: []const u8) !void {
    try b.add(try needs.soKey(gpa, soname), pkg);
    try b.add(try needs.normLib(gpa, soname), pkg);
}

const LibsTake = struct {
    b: *Builder,
    gpa: Allocator,

    pub fn take(self: LibsTake, in: *Io.Reader) !void {
        var tar: unpack.Tar = .init(self.gpa, in);
        defer tar.deinit();
        while (try tar.next()) |e| {
            if (!mem.endsWith(u8, e.path, "/desc") and !(e.prefixed and mem.eql(u8, e.path, "desc"))) continue;
            try addDesc(self.b, self.gpa, try tar.read());
        }
    }

    pub fn reset(_: LibsTake) void {}
};

pub fn addDesc(b: *Builder, gpa: Allocator, text: []const u8) !void {
    var name: []const u8 = "";
    var version: []const u8 = "";
    var provides: std.ArrayList([]const u8) = .empty;
    var section: []const u8 = "";
    var it = mem.splitScalar(u8, text, '\n');
    while (it.next()) |line| {
        if (line.len == 0) {
            section = "";
        } else if (line.len > 2 and line[0] == '%' and line[line.len - 1] == '%') {
            section = line;
        } else if (mem.eql(u8, section, "%NAME%")) {
            name = try gpa.dupe(u8, line);
        } else if (mem.eql(u8, section, "%VERSION%")) {
            version = try gpa.dupe(u8, line);
        } else if (mem.eql(u8, section, "%PROVIDES%")) try provides.append(gpa, try gpa.dupe(u8, line));
    }
    if (name.len == 0) return;
    try b.add(try std.fmt.allocPrint(gpa, "pkg:{s}", .{name}), name);
    if (mem.eql(u8, name, "python") or mem.eql(u8, name, "perl")) try b.add(try std.fmt.allocPrint(gpa, "ver:{s}", .{name}), version);
    for (provides.items) |p| {
        if (try sonameOf(gpa, p)) |so| {
            try addSo(b, gpa, so, name);
        } else try b.add(try std.fmt.allocPrint(gpa, "pkg:{s}", .{p[0 .. mem.findAny(u8, p, "<>=") orelse p.len]}), name);
    }
}

pub fn addFile(b: *Builder, gpa: Allocator, pkg: []const u8, path: []const u8) !void {
    if (try needs.binKey(gpa, path)) |k| {
        if (!mem.endsWith(u8, path, "/")) try b.add(k, pkg);
        return;
    }
    if (mem.startsWith(u8, path, "usr/lib/")) {
        const rest = path["usr/lib/".len..];
        if (mem.findScalar(u8, rest, '/') == null and mem.find(u8, rest, ".so") != null) return addSo(b, gpa, rest, pkg);
        if (mem.startsWith(u8, rest, "pkgconfig/") and mem.endsWith(u8, rest, ".pc")) return b.add(try std.fmt.allocPrint(gpa, "pc:{s}", .{rest["pkgconfig/".len .. rest.len - 3]}), pkg);
        if (mem.startsWith(u8, rest, "python3")) {
            const sp = mem.find(u8, rest, "/site-packages/") orelse return;
            const top = rest[sp + "/site-packages/".len ..];
            const slash = mem.findScalar(u8, top, '/');
            if (slash != null and slash.? + 1 != top.len) return;
            const entry = top[0 .. slash orelse top.len];
            if (entry.len == 0 or mem.startsWith(u8, entry, "__")) return;
            if (mem.endsWith(u8, entry, ".dist-info") or mem.endsWith(u8, entry, ".egg-info")) {
                const base = entry[0..mem.findScalarLast(u8, entry, '.').?];
                const dash = mem.findScalar(u8, base, '-') orelse base.len;
                return b.add(try needs.pyDist(gpa, base[0..dash]), pkg);
            }
            if (slash == null and !mem.endsWith(u8, entry, ".py") and !mem.endsWith(u8, entry, ".so")) return;
            const mod = entry[0 .. mem.findScalar(u8, entry, '.') orelse entry.len];
            return b.add(try std.fmt.allocPrint(gpa, "py:{s}", .{try std.ascii.allocLowerString(gpa, mod)}), pkg);
        }
        if (mem.startsWith(u8, rest, "perl5/")) return addPerl(b, gpa, rest["perl5/".len..], pkg);
        return;
    }
    if (mem.startsWith(u8, path, "usr/share/pkgconfig/") and mem.endsWith(u8, path, ".pc")) return b.add(try std.fmt.allocPrint(gpa, "pc:{s}", .{path["usr/share/pkgconfig/".len .. path.len - 3]}), pkg);
    if (mem.startsWith(u8, path, "usr/share/perl5/")) return addPerl(b, gpa, path["usr/share/perl5/".len..], pkg);
}

fn addPerl(b: *Builder, gpa: Allocator, rest_in: []const u8, pkg: []const u8) !void {
    if (!mem.endsWith(u8, rest_in, ".pm")) return;
    var rest = rest_in;
    if (rest.len > 0 and std.ascii.isDigit(rest[0])) rest = rest[(mem.findScalar(u8, rest, '/') orelse return) + 1 ..];
    inline for (.{ "vendor_perl/", "core_perl/", "site_perl/" }) |d| if (mem.startsWith(u8, rest, d)) {
        const mod = try mem.replaceOwned(u8, gpa, rest[d.len .. rest.len - 3], "/", "::");
        return b.add(try needs.perlKey(gpa, mod), pkg);
    };
}

const FilesTake = struct {
    b: *Builder,
    gpa: Allocator,

    pub fn take(self: FilesTake, in: *Io.Reader) !void {
        var tar: unpack.Tar = .init(self.gpa, in);
        defer tar.deinit();
        while (try tar.next()) |e| {
            if (!mem.endsWith(u8, e.path, "/files")) continue;
            const dir = e.path[0 .. e.path.len - "/files".len];
            const r1 = mem.findScalarLast(u8, dir, '-') orelse continue;
            const r2 = mem.findScalarLast(u8, dir[0..r1], '-') orelse continue;
            const pkg = try self.gpa.dupe(u8, dir[0..r2]);
            var it = mem.splitScalar(u8, try tar.read(), '\n');
            while (it.next()) |line| if (line.len > 0 and line[0] != '%') try addFile(self.b, self.gpa, pkg, line);
        }
    }

    pub fn reset(_: FilesTake) void {}
};

fn statSig(io: Io, out: *std.ArrayList(u8), gpa: Allocator, label: []const u8, path: []const u8) !void {
    const st = Io.Dir.cwd().statFile(io, path, .{}) catch return out.print(gpa, "{s}:missing;", .{label});
    try out.print(gpa, "{s}:{d}:{d};", .{ label, st.size, st.mtime.toNanoseconds() });
}

pub const Arch = struct {
    src: Source,
    libs: Db = .{},
    installed: Db = .{},
    files: ?Db = null,
    files_tried: bool = false,
    local: ?*const std.StringHashMapUnmanaged(void) = null,

    pub fn load(src: Source) !Arch {
        var a: Arch = .{ .src = src };
        var sig: std.ArrayList(u8) = .empty;
        for (src.repos) |r| try statSig(src.io, &sig, src.gpa, r, try std.fmt.allocPrint(src.gpa, "{s}/sync/{s}.db", .{ src.dbpath, r }));
        const path = try std.fmt.allocPrint(src.gpa, "{s}/translate/libs.tdb", .{src.cache_dir});
        a.libs = Db.open(src.io, path, sig.items) orelse blk: {
            var b: Builder = .init(src.gpa);
            for (src.repos) |r| unpack.readFile(src.io, src.gpa, try std.fmt.allocPrint(src.gpa, "{s}/sync/{s}.db", .{ src.dbpath, r }), LibsTake{ .b = &b, .gpa = src.gpa }) catch {};
            break :blk try b.finish(src.io, src.gpa, path, sig.items);
        };
        a.installed = loadInstalled(src) catch .{};
        return a;
    }

    fn loadInstalled(src: Source) !Db {
        const io = src.io;
        const gpa = src.gpa;
        const dir_path = try std.fmt.allocPrint(gpa, "{s}/local", .{src.dbpath});
        const st = try Io.Dir.cwd().statFile(io, dir_path, .{});
        const sig = try std.fmt.allocPrint(gpa, "{d}:{d}", .{ st.inode, st.mtime.toNanoseconds() });
        const path = try std.fmt.allocPrint(gpa, "{s}/translate/installed.tdb", .{src.cache_dir});
        if (Db.open(io, path, sig)) |d| return d;
        var dir = try Io.Dir.cwd().openDir(io, dir_path, .{ .iterate = true });
        defer dir.close(io);
        var b: Builder = .init(gpa);
        var it = dir.iterate();
        while (try it.next(io)) |e| {
            if (e.kind != .directory) continue;
            const desc = dir.readFileAlloc(io, try std.fmt.allocPrint(gpa, "{s}/desc", .{e.name}), gpa, .limited(1 << 20)) catch continue;
            const before = b.recs.items.len;
            try addDesc(&b, gpa, desc);
            if (b.recs.items.len == before) continue;
            const r = b.recs.items[before];
            const name = b.text.items[r.start + r.klen + 1 ..][0 .. r.klen - "pkg:".len];
            const files = dir.readFileAlloc(io, try std.fmt.allocPrint(gpa, "{s}/files", .{e.name}), gpa, .limited(64 << 20)) catch continue;
            var lines = mem.splitScalar(u8, files, '\n');
            while (lines.next()) |line| {
                if (line.len == 0 or line[0] == '%') {
                    if (mem.eql(u8, line, "%BACKUP%")) break;
                    continue;
                }
                try addFile(&b, gpa, try gpa.dupe(u8, name), line);
            }
        }
        return b.finish(io, gpa, path, sig);
    }

    fn filesSource(self: *Arch, repo: []const u8) ![]const u8 {
        const io = self.src.io;
        const gpa = self.src.gpa;
        const sync_db = try std.fmt.allocPrint(gpa, "{s}/sync/{s}.db", .{ self.src.dbpath, repo });
        const db_mtime = if (Io.Dir.cwd().statFile(io, sync_db, .{})) |s| s.mtime.toNanoseconds() else |_| 0;
        const system = try std.fmt.allocPrint(gpa, "{s}/sync/{s}.files", .{ self.src.dbpath, repo });
        if (Io.Dir.cwd().statFile(io, system, .{})) |s| {
            if (s.mtime.toNanoseconds() >= db_mtime) return system;
        } else |_| {}
        const mine = try std.fmt.allocPrint(gpa, "{s}/translate/{s}.files", .{ self.src.cache_dir, repo });
        const have = Io.Dir.cwd().statFile(io, mine, .{}) catch null;
        if (have) |s| if (s.mtime.toNanoseconds() >= db_mtime) return mine;
        const m = pacmanconf.mirror(io, gpa, self.src.pacman_conf, repo) orelse return if (have != null) mine else error.NoMirror;
        try Io.Dir.cwd().createDirPath(io, std.fs.path.dirname(mine).?);
        const tmp = try std.fmt.allocPrint(gpa, "{s}.part", .{mine});
        ui.info("fetching Arch's file list for {s} (once, then only when it changes)", .{repo});
        for (m.servers) |srv| {
            var argv: std.ArrayList([]const u8) = .empty;
            try argv.appendSlice(gpa, &.{ "curl", "-fsSL", "-A", "malta/0.1", "--remote-time", "-o", tmp });
            if (have != null) try argv.appendSlice(gpa, &.{ "-z", mine });
            try argv.append(gpa, try std.fmt.allocPrint(gpa, "{s}/{s}.files", .{ srv, repo }));
            const r = runCapture(io, gpa, argv.items, null, 1 << 16) catch continue;
            if (r.code != 0) continue;
            if (Io.Dir.cwd().statFile(io, tmp, .{})) |_| {
                try Io.Dir.rename(Io.Dir.cwd(), tmp, Io.Dir.cwd(), mine, io);
            } else |_| {}
            touch(io, mine);
            return mine;
        }
        return if (have != null) mine else error.NoMirror;
    }

    pub fn filesDb(self: *Arch) ?Db {
        if (self.files_tried) return self.files;
        self.files_tried = true;
        const io = self.src.io;
        const gpa = self.src.gpa;
        var sources: std.ArrayList([]const u8) = .empty;
        var sig: std.ArrayList(u8) = .empty;
        for (self.src.repos) |r| {
            const p = self.filesSource(r) catch continue;
            sources.append(gpa, p) catch return null;
            statSig(io, &sig, gpa, r, p) catch return null;
        }
        if (sources.items.len == 0) return null;
        const path = std.fmt.allocPrint(gpa, "{s}/translate/files.tdb", .{self.src.cache_dir}) catch return null;
        if (Db.open(io, path, sig.items)) |d| {
            self.files = d;
            return d;
        }
        var b: Builder = .init(gpa);
        for (sources.items) |p| unpack.readFile(io, gpa, p, FilesTake{ .b = &b, .gpa = gpa }) catch {};
        self.files = b.finish(io, gpa, path, sig.items) catch return null;
        return self.files;
    }

    fn pick(self: *const Arch, db: Db, key: []const u8) ?[]const u8 {
        var it = db.all(key);
        const first = it.next() orelse return null;
        if (self.local) |l| {
            if (l.contains(first)) return first;
            while (it.next()) |v| if (l.contains(v)) return v;
        }
        return first;
    }

    pub fn lookup(self: *Arch, key: []const u8) ?[]const u8 {
        if (self.installed.get(key)) |v| return v;
        if (self.pick(self.libs, key)) |v| return v;
        if (mem.startsWith(u8, key, "pkg:") or mem.startsWith(u8, key, "path:") or mem.startsWith(u8, key, "ver:")) return null;
        return self.pick(self.filesDb() orelse return null, key);
    }

    pub fn resolve(self: *Arch, w: pkgw.Want) !?[]const u8 {
        for (w.keys) |k| if (self.lookup(k)) |v| return v;
        return null;
    }

    pub fn versionMismatch(_: *Arch, _: []const u8, _: []const []const u8) !?pkgw.VersionMismatch {
        return null;
    }

    pub fn layout(self: *Arch) pkgw.Layout {
        return .{ .python = self.pythonDir() };
    }

    pub fn pythonDir(self: *Arch) ?[]const u8 {
        const v = self.libs.get("ver:python") orelse return null;
        const first = mem.findScalar(u8, v, '.') orelse return null;
        const second = mem.findScalarPos(u8, v, first + 1, '.') orelse mem.findScalarPos(u8, v, first + 1, '-') orelse return null;
        return std.fmt.allocPrint(self.src.gpa, "python{s}", .{v[0..second]}) catch null;
    }
};

fn touch(io: Io, path: []const u8) void {
    const f = Io.Dir.cwd().openFile(io, path, .{ .mode = .read_write }) catch return;
    defer f.close(io);
    f.setTimestamps(io, .{ .access_timestamp = .now, .modify_timestamp = .now }) catch {};
}

test "provides and file lists fill the lookup keys" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    try std.testing.expectEqualStrings("libssl.so.3", (try sonameOf(a, "libssl.so=3-64")).?);
    try std.testing.expectEqualStrings("libnss3.so", (try sonameOf(a, "libnss3.so=libnss3.so-64")).?);
    try std.testing.expect(try sonameOf(a, "libfoo.so=1-32") == null);
    try std.testing.expect(try sonameOf(a, "sh") == null);
    var b: Builder = .init(a);
    try addDesc(&b, a, "%NAME%\nopenssl\n\n%VERSION%\n3.4.0-1\n\n%PROVIDES%\nlibssl.so=3-64\nlibcrypto.so=3-64\nopenssl-3=3.4\n\n");
    try addDesc(&b, a, "%NAME%\npython\n\n%VERSION%\n3.13.1-1\n\n%PROVIDES%\npython3\n\n");
    for ([_][2][]const u8{
        .{ "zlib", "usr/lib/libz.so.1" },                                               .{ "zlib", "usr/lib/libz.so.1.3.1" },
        .{ "bash", "usr/bin/sh" },                                                      .{ "bash", "usr/bin/" },
        .{ "python-requests", "usr/lib/python3.13/site-packages/requests/" },           .{ "python-requests", "usr/lib/python3.13/site-packages/requests/api.py" },
        .{ "python-yaml", "usr/lib/python3.13/site-packages/PyYAML-6.0.2.dist-info/" }, .{ "python-yaml", "usr/lib/python3.13/site-packages/_yaml/" },
        .{ "python-six", "usr/lib/python3.13/site-packages/six.py" },                   .{ "perl-json", "usr/share/perl5/vendor_perl/JSON.pm" },
        .{ "perl", "usr/lib/perl5/5.40/core_perl/File/Temp.pm" },                       .{ "gtk3", "usr/lib/pkgconfig/gtk+-3.0.pc" },
        .{ "firefox", "usr/lib/firefox/libxul.so" },
    }) |f| try addFile(&b, a, f[0], f[1]);
    var arch: Arch = .{ .src = .{ .io = std.testing.io, .gpa = a, .dbpath = "", .repos = &.{}, .cache_dir = "", .pacman_conf = "" }, .libs = try b.finish(std.testing.io, a, "", "t"), .files_tried = true };
    try std.testing.expectEqualStrings("openssl", arch.lookup("so:libssl.so.3").?);
    try std.testing.expectEqualStrings("openssl", arch.lookup("sn:libssl3").?);
    try std.testing.expectEqualStrings("openssl", arch.lookup("pkg:openssl-3").?);
    try std.testing.expectEqualStrings("python", arch.lookup("pkg:python3").?);
    try std.testing.expectEqualStrings("zlib", arch.lookup("so:libz.so.1").?);
    try std.testing.expectEqualStrings("bash", arch.lookup("bin:sh").?);
    try std.testing.expectEqualStrings("python-requests", arch.lookup("py:requests").?);
    try std.testing.expectEqualStrings("python-yaml", arch.lookup("pyd:pyyaml").?);
    try std.testing.expectEqualStrings("python-six", arch.lookup("py:six").?);
    try std.testing.expectEqualStrings("perl-json", arch.lookup("pl:json").?);
    try std.testing.expectEqualStrings("perl", arch.lookup("pl:file::temp").?);
    try std.testing.expectEqualStrings("gtk3", arch.lookup("pc:gtk+-3.0").?);
    try std.testing.expect(arch.lookup("so:libxul.so") == null);
    try std.testing.expectEqualStrings("python3.13", arch.pythonDir().?);
}
