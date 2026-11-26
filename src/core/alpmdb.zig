const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const inflate = @import("inflate.zig");

pub const index_magic = "#malta-sync 4 ";
pub const local_magic = "#malta-local 4 ";

pub const Pkg = struct {
    repo: []const u8 = "",
    name: []const u8 = "",
    version: []const u8 = "",
    desc: []const u8 = "",
    provides: []const u8 = "",
    file: []const u8 = "",
    as_dep: bool = false,
};

const Section = enum { none, name, version, desc, provides, reason, file, other };

fn sectionOf(key: []const u8) Section {
    const eql = std.mem.eql;
    return switch (key.len) {
        4 => if (eql(u8, key, "NAME")) .name else if (eql(u8, key, "DESC")) .desc else .other,
        6 => if (eql(u8, key, "REASON")) .reason else .other,
        7 => if (eql(u8, key, "VERSION")) .version else .other,
        8 => if (eql(u8, key, "PROVIDES")) .provides else if (eql(u8, key, "FILENAME")) .file else .other,
        else => .other,
    };
}

fn skipLines(text: []const u8, from: usize) usize {
    const V = @Vector(32, u8);
    const yes: @Vector(32, bool) = @splat(true);
    const no: @Vector(32, bool) = @splat(false);
    var j = from;
    while (j + 33 <= text.len) : (j += 32) {
        const a: V = text[j..][0..32].*;
        const b: V = text[j + 1 ..][0..32].*;
        const next = @select(bool, b == @as(V, @splat('\n')), yes, b == @as(V, @splat('%')));
        const bits: u32 = @bitCast(@select(bool, a == @as(V, @splat('\n')), next, no));
        if (bits != 0) return j + @ctz(bits) + 1;
    }
    while (j < text.len) : (j += 1) {
        if (text[j] == '\n' and (j + 1 == text.len or text[j + 1] == '\n' or text[j + 1] == '%')) return j + 1;
    }
    return text.len + 1;
}

pub fn parseDesc(text: []const u8, provides_out: *std.ArrayList(u8), gpa: Allocator) !Pkg {
    var pkg: Pkg = .{};
    var section: Section = .none;
    var pos: usize = 0;
    while (pos <= text.len) {
        const end = std.mem.findScalarPos(u8, text, pos, '\n') orelse text.len;
        const line = text[pos..end];
        pos = end + 1;
        if (line.len == 0) {
            section = .none;
            continue;
        }
        if (line.len > 2 and line[0] == '%' and line[line.len - 1] == '%') {
            section = sectionOf(line[1 .. line.len - 1]);
            continue;
        }
        switch (section) {
            .name => pkg.name = line,
            .version => pkg.version = line,
            .desc => pkg.desc = line,
            .file => pkg.file = line,
            .reason => pkg.as_dep = std.mem.eql(u8, line, "1"),
            .provides => {
                if (provides_out.items.len > 0) try provides_out.append(gpa, ' ');
                try provides_out.appendSlice(gpa, depName(line));
            },
            .none, .other => pos = skipLines(text, end),
        }
    }
    return pkg;
}

pub fn depName(dep: []const u8) []const u8 {
    const end = std.mem.findAny(u8, dep, "<>=: ") orelse dep.len;
    return dep[0..end];
}

pub fn appendLine(out: *std.ArrayList(u8), gpa: Allocator, p: Pkg) !void {
    const fields = [_][]const u8{ p.repo, p.name, p.version, if (p.as_dep) "d" else "e", p.provides, p.file, p.desc };
    for (fields, 0..) |f, i| {
        if (i > 0) try out.append(gpa, '\t');
        const start = out.items.len;
        try out.appendSlice(gpa, f);
        if (std.mem.findScalar(u8, f, '\t') != null or std.mem.findScalar(u8, f, '\n') != null) {
            for (out.items[start..]) |*c| {
                if (c.* == '\t' or c.* == '\n') c.* = ' ';
            }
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
    const file = it.next() orelse return null;
    const desc = it.rest();
    return .{
        .repo = repo,
        .name = name,
        .version = version,
        .as_dep = std.mem.eql(u8, reason, "d"),
        .provides = provides,
        .file = file,
        .desc = desc,
    };
}

pub fn indexSyncDb(gpa: Allocator, raw: *Io.Reader, repo: []const u8, out: *std.ArrayList(u8)) !void {
    var gz: inflate.Gzip = undefined;
    var zs: std.compress.zstd.Decompress = undefined;
    var zbuf: []u8 = &.{};
    defer gpa.free(zbuf);
    const head = raw.peek(4) catch raw.buffered();
    const in: *Io.Reader = if (std.mem.startsWith(u8, head, &.{ 0x1f, 0x8b })) blk: {
        zbuf = try gpa.alloc(u8, inflate.buffer_len);
        gz.init(raw, zbuf);
        break :blk &gz.reader;
    } else if (std.mem.startsWith(u8, head, &.{ 0x28, 0xb5, 0x2f, 0xfd })) blk: {
        zbuf = try gpa.alloc(u8, std.compress.zstd.default_window_len + std.compress.zstd.block_size_max);
        zs = .init(raw, zbuf, .{});
        break :blk &zs.reader;
    } else raw;
    return indexTar(gpa, in, repo, out);
}

fn indexTar(gpa: Allocator, in: *Io.Reader, repo: []const u8, out: *std.ArrayList(u8)) !void {
    var provides: std.ArrayList(u8) = .empty;
    defer provides.deinit(gpa);
    var body: Io.Writer.Allocating = .init(gpa);
    defer body.deinit();
    var long: std.ArrayList(u8) = .empty;
    defer long.deinit(gpa);
    var has_long = false;
    while (true) {
        const h = in.takeArray(512) catch |e| switch (e) {
            error.EndOfStream => break,
            error.ReadFailed => return error.BadDatabase,
        };
        if (h[0] == 0) break;
        if (!tarChecksumOk(h)) return error.BadDatabase;
        const size = octal(h[124..136]) orelse return error.BadDatabase;
        const pad = std.mem.alignForward(u64, size, 512) - size;
        const flag = h[156];
        const keep = switch (flag) {
            'L', 'x' => true,
            '0', 0 => blk: {
                const name = std.mem.sliceTo(h[0..100], 0);
                const ustar_prefix = std.mem.eql(u8, h[257..262], "ustar") and h[345] != 0;
                const tail = if (has_long) long.items else name;
                break :blk std.mem.endsWith(u8, tail, "/desc") or (!has_long and ustar_prefix and std.mem.eql(u8, name, "desc"));
            },
            else => false,
        };
        if (flag != 'L' and flag != 'x') has_long = false;
        if (!keep) {
            in.discardAll64(size + pad) catch return error.BadDatabase;
            continue;
        }
        const data = if (size <= in.buffer.len / 2) in.take(size) catch return error.BadDatabase else blk: {
            body.clearRetainingCapacity();
            in.streamExact64(&body.writer, size) catch return error.BadDatabase;
            break :blk body.written();
        };
        switch (flag) {
            'L' => {
                long.clearRetainingCapacity();
                try long.appendSlice(gpa, std.mem.sliceTo(data, 0));
                has_long = true;
            },
            'x' => if (paxPath(data)) |path| {
                long.clearRetainingCapacity();
                try long.appendSlice(gpa, path);
                has_long = true;
            },
            else => {
                provides.clearRetainingCapacity();
                var pkg = try parseDesc(data, &provides, gpa);
                if (pkg.name.len > 0) {
                    pkg.repo = repo;
                    pkg.provides = provides.items;
                    try appendLine(out, gpa, pkg);
                }
            },
        }
        in.discardAll64(pad) catch return error.BadDatabase;
    }
    _ = in.discardRemaining() catch return error.BadDatabase;
}

fn tarChecksumOk(h: *const [512]u8) bool {
    var unsigned: u32 = 0;
    var signed: i32 = 0;
    inline for (0..8) |i| {
        const chunk: @Vector(64, u8) = h[i * 64 ..][0..64].*;
        unsigned += @reduce(.Add, @as(@Vector(64, u32), chunk));
        signed += @reduce(.Add, @as(@Vector(64, i32), @as(@Vector(64, i8), @bitCast(chunk))));
    }
    for (h[148..156]) |b| {
        unsigned = unsigned - b + ' ';
        signed = signed - @as(i8, @bitCast(b)) + ' ';
    }
    const want = octal(h[148..156]) orelse return false;
    return want == unsigned or want == signed;
}

fn octal(field: []const u8) ?u64 {
    var i: usize = 0;
    while (i < field.len and field[i] == ' ') i += 1;
    var v: u64 = 0;
    var digits: usize = 0;
    while (i < field.len and field[i] >= '0' and field[i] <= '7') : (i += 1) {
        v = v * 8 + (field[i] - '0');
        digits += 1;
    }
    if (digits == 0 or (i < field.len and field[i] != 0 and field[i] != ' ')) return null;
    return v;
}

fn paxPath(data: []const u8) ?[]const u8 {
    var rest = data;
    var path: ?[]const u8 = null;
    while (rest.len > 0) {
        const sp = std.mem.findScalar(u8, rest, ' ') orelse return path;
        const len = std.fmt.parseInt(usize, rest[0..sp], 10) catch return path;
        if (len <= sp + 1 or len > rest.len) return path;
        const rec = rest[sp + 1 .. len - 1];
        if (std.mem.startsWith(u8, rec, "path=")) path = rec[5..];
        rest = rest[len..];
    }
    return path;
}

fn indexRepo(io: Io, gpa: Allocator, dbpath: []const u8, repo: []const u8, out: *std.ArrayList(u8)) void {
    var pbuf: [Io.Dir.max_path_bytes]u8 = undefined;
    const p = std.fmt.bufPrint(&pbuf, "{s}/sync/{s}.db", .{ dbpath, repo }) catch return;
    const f = Io.Dir.cwd().openFile(io, p, .{}) catch return;
    defer f.close(io);
    const len: usize = @intCast(f.length(io) catch return);
    if (len == 0) return;
    var mm = Io.File.MemoryMap.create(io, f, .{ .len = len, .protection = .{ .read = true }, .populate = true }) catch {
        var buf: [64 * 1024]u8 = undefined;
        var r = f.reader(io, &buf);
        indexSyncDb(gpa, &r.interface, repo, out) catch out.clearRetainingCapacity();
        return;
    };
    defer mm.destroy(io);
    const data = mm.memory[0..len];
    const cpus = std.Thread.getCpuCount() catch 1;
    if (cpus >= 3 and std.mem.startsWith(u8, data, &.{ 0x1f, 0x8b })) parallel: {
        const buf = gpa.alloc(u8, 256 * 1024) catch break :parallel;
        defer gpa.free(buf);
        var par: inflate.Parallel = undefined;
        if (!(par.init(std.heap.smp_allocator, io, data, buf, cpus - 1) catch false)) break :parallel;
        defer par.deinit();
        indexTar(gpa, &par.reader, repo, out) catch {
            out.clearRetainingCapacity();
            break :parallel;
        };
        return;
    }
    var r: Io.Reader = .fixed(data);
    indexSyncDb(gpa, &r, repo, out) catch out.clearRetainingCapacity();
}

pub const Index = struct {
    data: []const u8,
    slots: []const u32 = &.{},

    pub fn lines(self: Index) std.mem.SplitIterator(u8, .scalar) {
        const nl = std.mem.findScalar(u8, self.data, '\n') orelse self.data.len;
        const body = if (nl < self.data.len) self.data[nl + 1 ..] else "";
        return std.mem.splitScalar(u8, body, '\n');
    }

    pub fn get(self: Index, name: []const u8) ?Pkg {
        const off = self.slots[self.find(name) orelse return null];
        if (off == empty) return null;
        const b = lineBounds(self.data, @min(off, self.data.len));
        return parseLine(self.data[b[0]..b[1]]);
    }

    fn find(self: Index, name: []const u8) ?usize {
        const mask = self.slots.len -% 1;
        var i = std.hash.Fnv1a_32.hash(name) & mask;
        for (self.slots) |_| {
            const off = self.slots[i];
            if (off == empty) return i;
            const rest = self.data[@min(off, self.data.len)..];
            if (rest.len > name.len and rest[name.len] == '\t' and std.mem.eql(u8, rest[0..name.len], name)) return i;
            i = (i + 1) & mask;
        }
        return null;
    }

    const empty = std.math.maxInt(u32);
};

pub fn lineBounds(data: []const u8, at: usize) [2]usize {
    const start = if (std.mem.findScalarLast(u8, data[0..at], '\n')) |nl| nl + 1 else 0;
    return .{ start, std.mem.findScalarPos(u8, data, at, '\n') orelse data.len };
}

pub fn matches(p: Pkg, terms: []const []const u8) bool {
    for (terms) |t| {
        if (findFold(p.name, 0, t) == null and findFold(p.desc, 0, t) == null) return false;
    }
    return true;
}

pub fn findFold(hay: []const u8, start: usize, needle: []const u8) ?usize {
    if (needle.len == 0) return if (start <= hay.len) start else null;
    const n = comptime std.simd.suggestVectorLength(u8) orelse 16;
    const V = @Vector(n, u8);
    const M = @Int(.unsigned, n);
    const fold: V = @splat(0x20);
    const first: V = @splat(needle[0] | 0x20);
    const last: V = @splat(needle[needle.len - 1] | 0x20);
    var i = start;
    while (i + needle.len - 1 + n <= hay.len) : (i += n) {
        const a: V = hay[i..][0..n].* | fold;
        const b: V = hay[i + needle.len - 1 ..][0..n].* | fold;
        var mask = @as(M, @bitCast(a == first)) & @as(M, @bitCast(b == last));
        while (mask != 0) : (mask &= mask - 1) {
            const j = i + @ctz(mask);
            if (std.ascii.eqlIgnoreCase(hay[j..][0..needle.len], needle)) return j;
        }
    }
    while (i + needle.len <= hay.len) : (i += 1) {
        if (std.ascii.eqlIgnoreCase(hay[i..][0..needle.len], needle)) return i;
    }
    return null;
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

    if (openCache(io, cache_path, index_magic, sig.items)) |idx| return idx;

    const parts = try gpa.alloc(std.ArrayList(u8), repos.len);
    defer gpa.free(parts);
    @memset(parts, .empty);
    defer for (parts) |*p| p.deinit(gpa);
    var group: Io.Group = .init;
    for (repos, parts) |repo, *part| group.async(io, indexRepo, .{ io, gpa, dbpath, repo, part });
    try group.await(io);

    var out: std.ArrayList(u8) = .empty;
    errdefer out.deinit(gpa);
    try out.print(gpa, "{s}{s}\n", .{ index_magic, sig.items });
    for (parts) |p| try out.appendSlice(gpa, p.items);
    return finish(io, gpa, &out, cache_path);
}

pub fn loadLocalIndex(io: Io, gpa: Allocator, dbpath: []const u8, cache_path: []const u8) !Index {
    var lbuf: [Io.Dir.max_path_bytes]u8 = undefined;
    const local = try std.fmt.bufPrint(&lbuf, "{s}/local", .{dbpath});
    const st = try Io.Dir.cwd().statFile(io, local, .{});
    var sig_buf: [96]u8 = undefined;
    const sig = try std.fmt.bufPrint(&sig_buf, "{d}:{d}", .{ st.inode, st.mtime.toNanoseconds() });

    if (openCache(io, cache_path, local_magic, sig)) |idx| return idx;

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
        const len = f.readPositional(io, &.{&fbuf}, 0) catch continue;
        provides.clearRetainingCapacity();
        var pkg = parseDesc(fbuf[0..len], &provides, gpa) catch continue;
        if (pkg.name.len == 0) continue;
        pkg.repo = "local";
        pkg.provides = provides.items;
        try appendLine(&out, gpa, pkg);
    }
    return finish(io, gpa, &out, cache_path);
}

pub fn finish(io: Io, gpa: Allocator, out: *std.ArrayList(u8), cache_path: []const u8) !Index {
    const text_len = out.items.len;
    const slots = try gpa.alloc(u32, try std.math.ceilPowerOfTwo(usize, std.mem.countScalar(u8, out.items, '\n') * 2 + 1));
    @memset(slots, Index.empty);
    const idx: Index = .{ .data = out.items, .slots = slots };
    var pos = (std.mem.findScalar(u8, out.items, '\n') orelse text_len) + 1;
    while (pos < text_len) {
        const end = std.mem.findScalarPos(u8, out.items, pos, '\n') orelse text_len;
        if (parseLine(out.items[pos..end])) |p| {
            const i = idx.find(p.name).?;
            if (slots[i] == Index.empty) slots[i] = @intCast(pos + p.repo.len + 1);
        }
        pos = end + 1;
    }
    try out.appendNTimes(gpa, 0, std.mem.alignForward(usize, text_len, 4) - text_len);
    try out.appendSlice(gpa, std.mem.sliceAsBytes(slots));
    try out.appendSlice(gpa, std.mem.asBytes(&@as(u32, @intCast(slots.len))));
    writeCache(io, cache_path, out.items);
    return .{ .data = (try out.toOwnedSlice(gpa))[0..text_len], .slots = slots };
}

pub fn openCache(io: Io, path: []const u8, magic: []const u8, sig: ?[]const u8) ?Index {
    const f = Io.Dir.cwd().openFile(io, path, .{}) catch return null;
    defer f.close(io);
    const len: usize = @intCast(f.length(io) catch return null);
    if (len < 8 or len % 4 != 0) return null;
    var mm = Io.File.MemoryMap.create(io, f, .{ .len = len, .protection = .{ .read = true }, .populate = false }) catch return null;
    const n: usize = std.mem.readInt(u32, mm.memory[len - 4 ..][0..4], .native);
    const table = len - 4 -| n * 4;
    const data = std.mem.trimEnd(u8, mm.memory[0..table], "\x00");
    if (n > (len - 4) / 4 or !std.math.isPowerOfTwo(n) or !headerMatches(data, magic, sig)) {
        mm.destroy(io);
        return null;
    }
    return .{ .data = data, .slots = @alignCast(std.mem.bytesAsSlice(u32, mm.memory[table .. len - 4])) };
}

fn headerMatches(data: []const u8, magic: []const u8, sig: ?[]const u8) bool {
    const nl = std.mem.findScalar(u8, data, '\n') orelse return false;
    const header = data[0..nl];
    return std.mem.startsWith(u8, header, magic) and (sig == null or std.mem.eql(u8, header[magic.len..], sig.?));
}

fn writeCache(io: Io, path: []const u8, data: []const u8) void {
    if (std.fs.path.dirname(path)) |d| Io.Dir.cwd().createDirPath(io, d) catch return;
    var tmp_buf: [Io.Dir.max_path_bytes]u8 = undefined;
    const tmp = std.fmt.bufPrint(&tmp_buf, "{s}.{d}.tmp", .{ path, std.os.linux.getpid() }) catch return;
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
    try appendLine(&out, gpa, .{ .repo = "extra", .name = "ripgrep", .version = "14.1.1-1", .desc = "fast\tgrep", .provides = "rg", .file = "ripgrep-14.1.1-1-x86_64.pkg.tar.zst" });
    const p = parseLine(std.mem.trimEnd(u8, out.items, "\n")).?;
    try std.testing.expectEqualStrings("extra", p.repo);
    try std.testing.expectEqualStrings("ripgrep", p.name);
    try std.testing.expectEqualStrings("fast grep", p.desc);
    try std.testing.expectEqualStrings("rg", p.provides);
    try std.testing.expectEqualStrings("ripgrep-14.1.1-1-x86_64.pkg.tar.zst", p.file);
    try std.testing.expect(!p.as_dep);
}

test "findFold agrees with std.ascii.findIgnoreCasePos" {
    var prng = std.Random.DefaultPrng.init(7);
    const r = prng.random();
    const chars = "aAbB-@`[{\x00\x20zZ";
    var hay: [300]u8 = undefined;
    var needle: [6]u8 = undefined;
    for (0..20000) |_| {
        const hl = r.uintAtMost(usize, hay.len);
        const nl = r.intRangeAtMost(usize, 1, needle.len);
        for (hay[0..hl]) |*c| c.* = chars[r.uintLessThan(usize, chars.len)];
        for (needle[0..nl]) |*c| c.* = chars[r.uintLessThan(usize, chars.len)];
        const start = r.uintAtMost(usize, hl);
        try std.testing.expectEqual(std.ascii.findIgnoreCasePos(hay[0..hl], start, needle[0..nl]), findFold(hay[0..hl], start, needle[0..nl]));
    }
    try std.testing.expectEqual(@as(?usize, 3), findFold("abc", 3, ""));
}

test "index lookups find the first package of a name, built or cached" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const gpa = arena.allocator();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const path = try std.fmt.allocPrint(gpa, ".zig-cache/tmp/{s}/s.idx", .{tmp.sub_path});
    var out: std.ArrayList(u8) = .empty;
    try out.print(gpa, "{s}sig\n", .{index_magic});
    for ([_][2][]const u8{ .{ "core", "foo-bar" }, .{ "core", "foo" }, .{ "extra", "foo" }, .{ "extra", "a" }, .{ "extra", "foo+" } }) |e| try appendLine(&out, gpa, .{ .repo = e[0], .name = e[1], .version = "1" });
    const built = try finish(std.testing.io, gpa, &out, path);
    const cached = openCache(std.testing.io, path, index_magic, "sig").?;
    try std.testing.expect(openCache(std.testing.io, path, index_magic, "other") == null);
    for ([_]Index{ built, cached }) |idx| {
        try std.testing.expectEqualStrings("core", idx.get("foo").?.repo);
        try std.testing.expectEqualStrings("foo+", idx.get("foo+").?.name);
        try std.testing.expectEqualStrings("a", idx.get("a").?.name);
        try std.testing.expect(idx.get("fo") == null and idx.get("zz") == null and idx.get("") == null);
        try std.testing.expectEqualStrings(built.data, idx.data);
    }
}

test "matches is case-insensitive and needs every term" {
    const p: Pkg = .{ .name = "ripgrep", .desc = "A search tool like GREP" };
    try std.testing.expect(matches(p, &.{"grep"}));
    try std.testing.expect(matches(p, &.{ "RIP", "search" }));
    try std.testing.expect(!matches(p, &.{ "rip", "python" }));
}
