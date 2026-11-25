const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;

pub const index_magic = "#malta-sync 2 ";
pub const local_magic = "#malta-local 2 ";

pub const Pkg = struct {
    repo: []const u8 = "",
    name: []const u8 = "",
    version: []const u8 = "",
    desc: []const u8 = "",
    provides: []const u8 = "",
    as_dep: bool = false,
};

const Section = enum { none, name, version, desc, provides, reason, other };
const sections: std.StaticStringMap(Section) = .initComptime(.{ .{ "NAME", .name }, .{ "VERSION", .version }, .{ "DESC", .desc }, .{ "PROVIDES", .provides }, .{ "REASON", .reason } });

pub fn parseDesc(text: []const u8, provides_out: *std.ArrayList(u8), gpa: Allocator) !Pkg {
    var pkg: Pkg = .{};
    var it = std.mem.splitScalar(u8, text, '\n');
    var section: Section = .none;
    while (it.next()) |line| {
        if (line.len == 0) {
            section = .none;
            continue;
        }
        if (line.len > 2 and line[0] == '%' and line[line.len - 1] == '%') {
            const key = line[1 .. line.len - 1];
            section = sections.get(key) orelse .other;
            continue;
        }
        switch (section) {
            .name => pkg.name = line,
            .version => pkg.version = line,
            .desc => pkg.desc = line,
            .reason => pkg.as_dep = std.mem.eql(u8, line, "1"),
            .provides => {
                if (provides_out.items.len > 0) try provides_out.append(gpa, ' ');
                try provides_out.appendSlice(gpa, depName(line));
            },
            .none, .other => {},
        }
    }
    return pkg;
}

pub fn depName(dep: []const u8) []const u8 {
    const end = std.mem.findAny(u8, dep, "<>=: ") orelse dep.len;
    return dep[0..end];
}

fn appendLine(out: *std.ArrayList(u8), gpa: Allocator, p: Pkg) !void {
    const fields = [_][]const u8{ p.repo, p.name, p.version, if (p.as_dep) "d" else "e", p.provides, p.desc };
    for (fields, 0..) |f, i| {
        if (i > 0) try out.append(gpa, '\t');
        const start = out.items.len;
        try out.appendSlice(gpa, f);
        for (out.items[start..]) |*c| {
            if (c.* == '\t' or c.* == '\n') c.* = ' ';
        }
    }
    try out.append(gpa, '\n');
}

pub fn parseLine(line: []const u8) ?Pkg {
    var it = std.mem.splitScalar(u8, line, '\t');
    const repo = it.next() orelse return null;
    const name = it.next() orelse return null;
    const version = it.next() orelse return null;
    const reason = it.next() orelse return null;
    const provides = it.next() orelse return null;
    const desc = it.rest();
    return .{
        .repo = repo,
        .name = name,
        .version = version,
        .as_dep = std.mem.eql(u8, reason, "d"),
        .provides = provides,
        .desc = desc,
    };
}

pub fn decompress(gpa: Allocator, raw: []const u8) ![]u8 {
    var in: Io.Reader = .fixed(raw);
    if (raw.len >= 2 and raw[0] == 0x1f and raw[1] == 0x8b) {
        var window: [std.compress.flate.max_window_len]u8 = undefined;
        var d = std.compress.flate.Decompress.init(&in, .gzip, &window);
        return d.reader.allocRemaining(gpa, .unlimited) catch return error.BadDatabase;
    }
    if (raw.len >= 4 and std.mem.eql(u8, raw[0..4], &.{ 0x28, 0xb5, 0x2f, 0xfd })) {
        const buf = try gpa.alloc(u8, std.compress.zstd.default_window_len + std.compress.zstd.block_size_max);
        defer gpa.free(buf);
        var d = std.compress.zstd.Decompress.init(&in, buf, .{});
        return d.reader.allocRemaining(gpa, .unlimited) catch return error.BadDatabase;
    }
    return gpa.dupe(u8, raw);
}

pub fn walkTar(data: []const u8, ctx: anytype, comptime cb: anytype) !void {
    var off: usize = 0;
    var long_name: ?[]const u8 = null;
    while (off + 512 <= data.len) {
        const h = data[off .. off + 512];
        if (h[0] == 0) break;
        const size = parseOctal(h[124..136]) orelse return error.BadDatabase;
        const body_start = off + 512;
        if (body_start + size > data.len) return error.BadDatabase;
        const body = data[body_start .. body_start + size];
        const typeflag = h[156];
        off = body_start + std.mem.alignForward(usize, size, 512);

        switch (typeflag) {
            'x' => long_name = paxPath(body) orelse long_name,
            'L' => long_name = std.mem.sliceTo(body, 0),
            'g' => {},
            '0', 0 => {
                var name_buf: [256]u8 = undefined;
                const name = long_name orelse ustarName(h, &name_buf);
                long_name = null;
                try cb(ctx, name, body);
            },
            else => long_name = null,
        }
    }
}

fn ustarName(h: []const u8, buf: *[256]u8) []const u8 {
    const name = std.mem.sliceTo(h[0..100], 0);
    if (!std.mem.eql(u8, h[257..262], "ustar")) return name;
    const prefix = std.mem.sliceTo(h[345..500], 0);
    if (prefix.len == 0) return name;
    return std.fmt.bufPrint(buf, "{s}/{s}", .{ prefix, name }) catch name;
}

fn paxPath(body: []const u8) ?[]const u8 {
    var rest = body;
    while (rest.len > 0) {
        const sp = std.mem.findScalar(u8, rest, ' ') orelse return null;
        const len = std.fmt.parseInt(usize, rest[0..sp], 10) catch return null;
        if (len > rest.len or len < sp + 2) return null;
        const rec = rest[sp + 1 .. len - 1];
        if (std.mem.startsWith(u8, rec, "path=")) return rec[5..];
        rest = rest[len..];
    }
    return null;
}

fn parseOctal(field: []const u8) ?usize {
    const t = std.mem.trim(u8, field, " \x00");
    if (t.len == 0) return 0;
    return std.fmt.parseInt(usize, t, 8) catch null;
}

const SyncCtx = struct {
    gpa: Allocator,
    repo: []const u8,
    out: *std.ArrayList(u8),
    provides: *std.ArrayList(u8),
};

fn onSyncEntry(ctx: *SyncCtx, name: []const u8, body: []const u8) !void {
    if (!std.mem.endsWith(u8, name, "/desc")) return;
    ctx.provides.clearRetainingCapacity();
    var pkg = try parseDesc(body, ctx.provides, ctx.gpa);
    if (pkg.name.len == 0) return;
    pkg.repo = ctx.repo;
    pkg.provides = ctx.provides.items;
    try appendLine(ctx.out, ctx.gpa, pkg);
}

pub fn indexSyncDb(gpa: Allocator, raw: []const u8, repo: []const u8, out: *std.ArrayList(u8)) !void {
    const tar = try decompress(gpa, raw);
    defer gpa.free(tar);
    var provides: std.ArrayList(u8) = .empty;
    defer provides.deinit(gpa);
    var ctx: SyncCtx = .{ .gpa = gpa, .repo = repo, .out = out, .provides = &provides };
    try walkTar(tar, &ctx, onSyncEntry);
}

pub const Index = struct {
    data: []const u8,

    pub fn lines(self: Index) std.mem.SplitIterator(u8, .scalar) {
        const nl = std.mem.findScalar(u8, self.data, '\n') orelse self.data.len;
        const body = if (nl < self.data.len) self.data[nl + 1 ..] else "";
        return std.mem.splitScalar(u8, body, '\n');
    }

    pub fn find(self: Index, name: []const u8) ?Pkg {
        var it = self.lines();
        while (it.next()) |line| {
            const p = parseLine(line) orelse continue;
            if (std.mem.eql(u8, p.name, name)) return p;
        }
        return null;
    }

    pub fn satisfies(self: Index, name: []const u8) bool {
        var it = self.lines();
        while (it.next()) |line| {
            const p = parseLine(line) orelse continue;
            if (std.mem.eql(u8, p.name, name)) return true;
            var pit = std.mem.tokenizeScalar(u8, p.provides, ' ');
            while (pit.next()) |pv| if (std.mem.eql(u8, pv, name)) return true;
        }
        return false;
    }

    pub fn count(self: Index) usize {
        var n: usize = 0;
        var it = self.lines();
        while (it.next()) |line| {
            if (line.len > 0) n += 1;
        }
        return n;
    }
};

pub fn matches(p: Pkg, terms: []const []const u8) bool {
    for (terms) |t| {
        if (std.ascii.findIgnoreCase(p.name, t) == null and std.ascii.findIgnoreCase(p.desc, t) == null) return false;
    }
    return true;
}

pub fn loadSyncIndex(
    io: Io,
    gpa: Allocator,
    dbpath: []const u8,
    repos: []const []const u8,
    cache_path: []const u8,
) !Index {
    var sig: std.ArrayList(u8) = .empty;
    defer sig.deinit(gpa);
    for (repos) |repo| {
        var pbuf: [Io.Dir.max_path_bytes]u8 = undefined;
        const p = try std.fmt.bufPrint(&pbuf, "{s}/sync/{s}.db", .{ dbpath, repo });
        const st = Io.Dir.cwd().statFile(io, p, .{}) catch {
            try sig.print(gpa, "{s}:missing;", .{repo});
            continue;
        };
        try sig.print(gpa, "{s}:{d}:{d};", .{ repo, st.size, st.mtime.toNanoseconds() });
    }

    if (Io.Dir.cwd().readFileAlloc(io, cache_path, gpa, .unlimited)) |cached| {
        if (headerMatches(cached, index_magic, sig.items)) return .{ .data = cached };
        gpa.free(cached);
    } else |_| {}

    var out: std.ArrayList(u8) = .empty;
    errdefer out.deinit(gpa);
    try out.print(gpa, "{s}{s}\n", .{ index_magic, sig.items });
    for (repos) |repo| {
        var pbuf: [Io.Dir.max_path_bytes]u8 = undefined;
        const p = try std.fmt.bufPrint(&pbuf, "{s}/sync/{s}.db", .{ dbpath, repo });
        const raw = Io.Dir.cwd().readFileAlloc(io, p, gpa, .unlimited) catch continue;
        defer gpa.free(raw);
        indexSyncDb(gpa, raw, repo, &out) catch continue;
    }
    writeCache(io, cache_path, out.items);
    return .{ .data = try out.toOwnedSlice(gpa) };
}

pub fn loadLocalIndex(io: Io, gpa: Allocator, dbpath: []const u8, cache_path: []const u8) !Index {
    var lbuf: [Io.Dir.max_path_bytes]u8 = undefined;
    const local = try std.fmt.bufPrint(&lbuf, "{s}/local", .{dbpath});
    const st = try Io.Dir.cwd().statFile(io, local, .{});
    var sig_buf: [96]u8 = undefined;
    const sig = try std.fmt.bufPrint(&sig_buf, "{d}:{d}", .{ st.inode, st.mtime.toNanoseconds() });

    if (Io.Dir.cwd().readFileAlloc(io, cache_path, gpa, .unlimited)) |cached| {
        if (headerMatches(cached, local_magic, sig)) return .{ .data = cached };
        gpa.free(cached);
    } else |_| {}

    var out: std.ArrayList(u8) = .empty;
    errdefer out.deinit(gpa);
    try out.print(gpa, "{s}{s}\n", .{ local_magic, sig });

    var dir = try Io.Dir.cwd().openDir(io, local, .{ .iterate = true });
    defer dir.close(io);
    var names: std.ArrayList([]const u8) = .empty;
    defer {
        for (names.items) |n| gpa.free(n);
        names.deinit(gpa);
    }
    var it = dir.iterate();
    while (try it.next(io)) |e| {
        if (e.kind != .directory) continue;
        try names.append(gpa, try gpa.dupe(u8, e.name));
    }
    std.mem.sort([]const u8, names.items, {}, struct {
        fn lt(_: void, a: []const u8, b: []const u8) bool {
            return std.mem.order(u8, a, b) == .lt;
        }
    }.lt);

    var provides: std.ArrayList(u8) = .empty;
    defer provides.deinit(gpa);
    var fbuf: [64 * 1024]u8 = undefined;
    for (names.items) |n| {
        var pbuf: [Io.Dir.max_path_bytes]u8 = undefined;
        const p = try std.fmt.bufPrint(&pbuf, "{s}/desc", .{n});
        const f = dir.openFile(io, p, .{}) catch continue;
        defer f.close(io);
        const len = f.readPositionalAll(io, &fbuf, 0) catch continue;
        provides.clearRetainingCapacity();
        var pkg = parseDesc(fbuf[0..len], &provides, gpa) catch continue;
        if (pkg.name.len == 0) continue;
        pkg.repo = "local";
        pkg.provides = provides.items;
        try appendLine(&out, gpa, pkg);
    }
    writeCache(io, cache_path, out.items);
    return .{ .data = try out.toOwnedSlice(gpa) };
}

fn headerMatches(data: []const u8, magic: []const u8, sig: []const u8) bool {
    const nl = std.mem.findScalar(u8, data, '\n') orelse return false;
    const header = data[0..nl];
    return std.mem.startsWith(u8, header, magic) and std.mem.eql(u8, header[magic.len..], sig);
}

fn writeCache(io: Io, path: []const u8, data: []const u8) void {
    if (std.fs.path.dirname(path)) |d| Io.Dir.cwd().createDirPath(io, d) catch return;
    var tmp_buf: [Io.Dir.max_path_bytes]u8 = undefined;
    const tmp = std.fmt.bufPrint(&tmp_buf, "{s}.tmp", .{path}) catch return;
    Io.Dir.cwd().writeFile(io, .{ .sub_path = tmp, .data = data }) catch return;
    Io.Dir.rename(Io.Dir.cwd(), tmp, Io.Dir.cwd(), path, io) catch {};
}

test "parseDesc reads name, version, desc, provides and reason" {
    const gpa = std.testing.allocator;
    const text =
        \\%FILENAME%
        \\bash-5.2.037-1-x86_64.pkg.tar.zst
        \\
        \\%NAME%
        \\bash
        \\
        \\%VERSION%
        \\5.2.037-1
        \\
        \\%DESC%
        \\The GNU Bourne Again shell
        \\
        \\%PROVIDES%
        \\sh
        \\libreadline.so=8-64
        \\
        \\%REASON%
        \\1
        \\
    ;
    var prov: std.ArrayList(u8) = .empty;
    defer prov.deinit(gpa);
    const p = try parseDesc(text, &prov, gpa);
    try std.testing.expectEqualStrings("bash", p.name);
    try std.testing.expectEqualStrings("5.2.037-1", p.version);
    try std.testing.expectEqualStrings("The GNU Bourne Again shell", p.desc);
    try std.testing.expectEqualStrings("sh libreadline.so", prov.items);
    try std.testing.expect(p.as_dep);
}

test "depName strips version constraints and optdep reasons" {
    try std.testing.expectEqualStrings("glibc", depName("glibc>=2.38"));
    try std.testing.expectEqualStrings("foo", depName("foo=1:2.0-1"));
    try std.testing.expectEqualStrings("python", depName("python: for scripts"));
    try std.testing.expectEqualStrings("plain", depName("plain"));
}

test "index lines round-trip and sanitize tabs" {
    const gpa = std.testing.allocator;
    var out: std.ArrayList(u8) = .empty;
    defer out.deinit(gpa);
    try appendLine(&out, gpa, .{ .repo = "extra", .name = "ripgrep", .version = "14.1.1-1", .desc = "fast\tgrep", .provides = "rg" });
    const p = parseLine(std.mem.trimEnd(u8, out.items, "\n")).?;
    try std.testing.expectEqualStrings("extra", p.repo);
    try std.testing.expectEqualStrings("ripgrep", p.name);
    try std.testing.expectEqualStrings("fast grep", p.desc);
    try std.testing.expectEqualStrings("rg", p.provides);
    try std.testing.expect(!p.as_dep);
}

test "matches is case-insensitive and needs every term" {
    const p: Pkg = .{ .name = "ripgrep", .desc = "A search tool like GREP" };
    try std.testing.expect(matches(p, &.{"grep"}));
    try std.testing.expect(matches(p, &.{ "RIP", "search" }));
    try std.testing.expect(!matches(p, &.{ "rip", "python" }));
}

fn tarHeader(buf: *[512]u8, name: []const u8, size: usize, kind: u8) void {
    @memset(buf, 0);
    @memcpy(buf[0..name.len], name);
    _ = std.fmt.bufPrint(buf[124..135], "{o:0>11}", .{size}) catch unreachable;
    buf[156] = kind;
    @memcpy(buf[257..262], "ustar");
}

test "walkTar reads regular files and pax long names" {
    const gpa = std.testing.allocator;
    var tar: std.ArrayList(u8) = .empty;
    defer tar.deinit(gpa);
    var h: [512]u8 = undefined;
    const body = "%NAME%\nfoo\n";
    tarHeader(&h, "foo-1-1/desc", body.len, '0');
    try tar.appendSlice(gpa, &h);
    try tar.appendSlice(gpa, body);
    try tar.appendNTimes(gpa, 0, 512 - body.len);
    const pax = "28 path=very/long/name/desc\n";
    tarHeader(&h, "PaxHeader", pax.len, 'x');
    try tar.appendSlice(gpa, &h);
    try tar.appendSlice(gpa, pax);
    try tar.appendNTimes(gpa, 0, 512 - pax.len);
    tarHeader(&h, "short", 1, '0');
    try tar.appendSlice(gpa, &h);
    try tar.append(gpa, 'x');
    try tar.appendNTimes(gpa, 0, 511 + 1024);

    const Seen = struct {
        names: [4][]const u8 = undefined,
        n: usize = 0,
        fn cb(self: *@This(), name: []const u8, _: []const u8) !void {
            self.names[self.n] = name;
            self.n += 1;
        }
    };
    var seen: Seen = .{};
    try walkTar(tar.items, &seen, Seen.cb);
    try std.testing.expectEqual(@as(usize, 2), seen.n);
    try std.testing.expectEqualStrings("foo-1-1/desc", seen.names[0]);
    try std.testing.expectEqualStrings("very/long/name/desc", seen.names[1]);
}
