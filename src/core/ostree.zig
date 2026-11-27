const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const gv = @import("gvariant.zig");
const pgp = @import("pgp.zig");
const inflate = @import("inflate.zig");
const unpack = @import("unpack.zig");
const mirrors = @import("mirrors.zig");
const Value = gv.Value;
const Sha256 = std.crypto.hash.sha2.Sha256;
const eql = std.mem.eql;

pub const Csum = [32]u8;
pub const Kind = enum(u8) { file = 1, dirtree = 2, dirmeta = 3, commit = 4, commitmeta = 6, _ };

const commit_type = "(a{sv}aya(say)sstayay)";
const tree_type = "(a(say)a(sayay))";
const filez_type = "(tuuuusa(ayay))";
const superblock_type = "(a{sv}tayay" ++ commit_type ++ "aya(uayttay)a(yaytt))";
const part_type = "(a(uuu)aa(ayay)ayay)";
const workers = 8;

pub fn hex(c: Csum) [64]u8 {
    return std.fmt.bytesToHex(c, .lower);
}

pub fn parseHex(s: []const u8) !Csum {
    var c: Csum = undefined;
    if (s.len != 64) return error.BadChecksum;
    _ = try std.fmt.hexToBytes(&c, s);
    return c;
}

fn sha(data: []const u8) Csum {
    var c: Csum = undefined;
    Sha256.hash(data, &c, .{});
    return c;
}

fn csumOf(v: Value) !Csum {
    const b = try v.get([]const u8);
    if (b.len != 32) return error.BadObject;
    return b[0..32].*;
}

pub fn objectPath(buf: *[96]u8, kind: Kind, c: Csum, remote: bool) []const u8 {
    const h = hex(c);
    const ext = switch (kind) {
        .file => if (remote) "filez" else "file",
        .dirtree => "dirtree",
        .dirmeta => "dirmeta",
        .commit => "commit",
        .commitmeta => "commitmeta",
        _ => unreachable,
    };
    return std.fmt.bufPrint(buf, "objects/{s}/{s}.{s}", .{ h[0..2], h[2..], ext }) catch unreachable;
}

pub fn deltaName(buf: *[43]u8, to: Csum) []const u8 {
    _ = std.base64.standard_no_pad.Encoder.encode(buf, &to);
    std.mem.replaceScalar(u8, buf, '/', '_');
    return buf;
}

pub const Header = struct {
    uid: u32,
    gid: u32,
    mode: u32,
    rdev: u32 = 0,
    target: []const u8 = "",
    xattrs: Value = .{ .type = "a(ayay)", .data = "" },

    pub fn hasher(h: Header, gpa: Allocator) !Sha256 {
        const v = try gv.encode(gpa, "(uuuusa(ayay))", .{ @byteSwap(h.uid), @byteSwap(h.gid), @byteSwap(h.mode), @byteSwap(h.rdev), h.target, h.xattrs });
        defer gpa.free(v.data);
        var s = Sha256.init(.{});
        var pre: [8]u8 = @splat(0);
        std.mem.writeInt(u32, pre[0..4], @intCast(v.data.len), .big);
        s.update(&pre);
        s.update(v.data);
        return s;
    }
};

pub fn contentChecksum(gpa: Allocator, h: Header, content: []const u8) !Csum {
    var s = try h.hasher(gpa);
    s.update(content);
    return s.finalResult();
}

pub fn varint(ops: []const u8, pos: *usize) !u64 {
    var v: u64 = 0;
    var shift: u32 = 0;
    while (pos.* < ops.len and shift < 64) {
        const b = ops[pos.*];
        pos.* += 1;
        v |= @as(u64, b & 0x7f) << @intCast(shift);
        if (b & 0x80 == 0) return v;
        shift += 7;
    }
    return error.BadDelta;
}

pub const Repo = struct {
    io: Io,
    gpa: Allocator,
    dir: Io.Dir,
    remote: []const u8,
    url: []const u8 = "",
    verify: bool = true,
    verify_summary: bool = false,
    read_only: bool = false,
    collection: ?[]const u8 = null,
    keyring: []const u8 = "",
    http: mirrors.Http = undefined,

    pub fn open(io: Io, gpa: Allocator, arena: Allocator, env: ?*const std.process.Environ.Map, path: []const u8, remote: []const u8) !Repo {
        var r: Repo = .{ .io = io, .gpa = gpa, .dir = try Io.Dir.cwd().openDir(io, path, .{ .iterate = true }), .remote = remote };
        errdefer r.dir.close(io);
        const config = try r.dir.readFileAlloc(io, "config", arena, .limited(1 << 20));
        const head = try std.fmt.allocPrint(arena, "[remote \"{s}\"]", .{remote});
        var in = false;
        var lines = std.mem.tokenizeScalar(u8, config, '\n');
        while (lines.next()) |raw| {
            const line = std.mem.trim(u8, raw, " \t\r");
            if (line.len == 0 or line[0] == '#') continue;
            if (line[0] == '[') {
                in = eql(u8, line, head);
                continue;
            }
            const eq = std.mem.findScalar(u8, line, '=') orelse continue;
            if (!in) continue;
            const k = std.mem.trim(u8, line[0..eq], " \t");
            const v = std.mem.trim(u8, line[eq + 1 ..], " \t");
            if (eql(u8, k, "url")) r.url = v;
            if (eql(u8, k, "gpg-verify")) r.verify = !eql(u8, v, "false");
            if (eql(u8, k, "gpg-verify-summary")) r.verify_summary = eql(u8, v, "true");
            if (eql(u8, k, "collection-id")) r.collection = v;
        }
        if (r.url.len == 0) return error.NoSuchRemote;
        if (r.verify or r.verify_summary) r.keyring = try r.dir.readFileAlloc(io, try std.fmt.allocPrint(arena, "{s}.trustedkeys.gpg", .{remote}), arena, .limited(16 << 20));
        r.http = try .init(io, gpa, arena, env, r.url);
        return r;
    }

    pub fn deinit(r: *Repo) void {
        r.http.deinit();
        r.dir.close(r.io);
    }

    pub fn has(r: *Repo, kind: Kind, c: Csum) bool {
        var buf: [96]u8 = undefined;
        r.dir.access(r.io, objectPath(&buf, kind, c, false), .{ .follow_symlinks = false }) catch return false;
        return true;
    }

    fn readObject(r: *Repo, gpa: Allocator, kind: Kind, c: Csum) ![]u8 {
        var buf: [96]u8 = undefined;
        return r.dir.readFileAlloc(r.io, objectPath(&buf, kind, c, false), gpa, .limited(1 << 30));
    }

    fn verifySigs(r: *Repo, meta: []const u8, data: []const u8) !void {
        const sigs = try (Value{ .type = "a{sv}", .data = meta }).lookup("ostree.gpgsigs") orelse return error.BadSignature;
        if (!eql(u8, sigs.type, "aay")) return error.BadSignature;
        const now = Io.Clock.real.now(r.io).toSeconds();
        for (0..try sigs.len()) |i| if (pgp.verify(r.keyring, try (try sigs.child(i)).get([]const u8), data, now)) |_| return else |_| {};
        return error.BadSignature;
    }

    fn mkdirs(r: *Repo, dir: Io.Dir, path: []const u8) !void {
        if (r.read_only) return;
        var it = std.mem.tokenizeScalar(u8, path, '/');
        while (it.next()) |part| {
            const sub = path[0 .. part.ptr - path.ptr + part.len];
            dir.createDir(r.io, sub, .fromMode(0o755)) catch |e| if (e != error.PathAlreadyExists) return e;
        }
    }

    fn writeFile(r: *Repo, dir: Io.Dir, path: []const u8, data: []const u8, mode: u32, replace: bool) !void {
        if (r.read_only) return;
        try r.mkdirs(dir, std.fs.path.dirname(path) orelse "");
        var af = try dir.createFileAtomic(r.io, path, .{ .replace = replace });
        defer af.deinit(r.io);
        try af.file.writeStreamingAll(r.io, data);
        try af.file.setPermissions(r.io, .fromMode(mode));
        if (replace) return af.replace(r.io);
        af.link(r.io) catch |e| if (e != error.PathAlreadyExists) return e;
    }

    fn storeMeta(r: *Repo, kind: Kind, c: Csum, data: []const u8) !void {
        if (!eql(u8, &sha(data), &c)) return error.BadChecksum;
        var buf: [96]u8 = undefined;
        try r.writeFile(r.dir, objectPath(&buf, kind, c, false), data, 0o644, false);
    }

    fn storeContent(r: *Repo, c: Csum, h: Header, size: u64, in: *Io.Reader) !void {
        var buf: [96]u8 = undefined;
        const path = objectPath(&buf, .file, c, false);
        var s = try h.hasher(r.gpa);
        const kind = h.mode & std.posix.S.IFMT;
        if (kind == std.posix.S.IFLNK) {
            if (size != 0 or h.target.len == 0 or !eql(u8, &s.finalResult(), &c)) return error.BadChecksum;
            try r.mkdirs(r.dir, std.fs.path.dirname(path).?);
            r.dir.symLink(r.io, h.target, path, .{}) catch |e| if (e != error.PathAlreadyExists) return e;
            return;
        }
        if (kind != std.posix.S.IFREG or h.target.len != 0) return error.Unsupported;
        try r.mkdirs(r.dir, std.fs.path.dirname(path).?);
        var af = try r.dir.createFileAtomic(r.io, path, .{});
        defer af.deinit(r.io);
        var n: u64 = 0;
        while (in.peekGreedy(1)) |chunk| {
            s.update(chunk);
            try af.file.writeStreamingAll(r.io, chunk);
            n += chunk.len;
            in.toss(chunk.len);
        } else |e| if (e != error.EndOfStream) return e;
        if (n != size or !eql(u8, &s.finalResult(), &c)) return error.BadChecksum;
        try af.file.setPermissions(r.io, .fromMode(h.mode & 0o777));
        try af.file.setTimestamps(r.io, .{ .modify_timestamp = .{ .new = .zero } });
        af.link(r.io) catch |e| if (e != error.PathAlreadyExists) return e;
    }

    fn storeSlice(r: *Repo, c: Csum, h: Header, data: []const u8) !void {
        var x = h;
        var in: Io.Reader = .fixed(data);
        if (h.mode & std.posix.S.IFMT == std.posix.S.IFLNK) {
            x.target = data;
            in = .fixed("");
        }
        try r.storeContent(c, x, in.end, &in);
    }

    fn fetchAll(r: *Repo, gpa: Allocator, paths: []const []const u8, out: []?[]u8) !void {
        var q: Fetch.Q = .{ .io = r.io, .gpa = r.gpa };
        for (paths, out) |p, *o| {
            o.* = null;
            try q.push(.{ .r = r, .gpa = gpa, .path = p, .out = o });
        }
        try q.run(@min(paths.len, workers) -| 1);
    }
};

const Fetch = struct {
    r: *Repo,
    gpa: Allocator,
    path: []const u8,
    out: *?[]u8,
    const Q = mirrors.Queue(Fetch);
    pub fn work(f: Fetch, _: *Q) !void {
        f.out.* = f.r.http.getAlloc(f.gpa, f.path, 1 << 30) catch |e| if (e == error.NotFound) null else return e;
    }
};

pub const Ref = struct { commit: Csum, size: u64, installed: u64 = 0, download: u64 = 0, timestamp: u64 = 0, metadata: []const u8 = "", other: usize = 0 };

pub const Summary = struct {
    data: []const u8,

    pub fn load(r: *Repo, arena: Allocator, arch: []const u8) !Summary {
        const io = r.io;
        try r.mkdirs(r.dir, "tmp/cache/summaries");
        var cache = r.dir.openDir(io, "tmp/cache/summaries", .{ .iterate = true }) catch |e| if (r.read_only) try r.dir.openDir(io, ".", .{}) else return e;
        defer cache.close(io);
        const idx_name = try std.fmt.allocPrint(arena, "{s}.idx", .{r.remote});
        const sig_name = try std.fmt.allocPrint(arena, "{s}.idx.sig", .{r.remote});
        const old_idx = cache.readFileAlloc(io, idx_name, arena, .limited(64 << 20)) catch null;
        const old_sig = cache.readFileAlloc(io, sig_name, arena, .limited(16 << 20)) catch null;
        var fresh = false;
        if (old_idx != null and old_sig != null) {
            if (cache.statFile(io, idx_name, .{})) |st| {
                const age = Io.Timestamp.now(io, .real).toNanoseconds() - st.mtime.toNanoseconds();
                fresh = age >= 0 and age < 5 * 60 * std.time.ns_per_s;
            } else |_| {}
        }
        const idx = if (fresh) old_idx.? else r.http.getAlloc(arena, "summary.idx", 64 << 20) catch |e| blk: {
            if (old_idx) |x| break :blk x;
            return e;
        };
        const same = old_idx != null and old_sig != null and eql(u8, old_idx.?, idx);

        const subs = try (Value{ .type = "(a{s(ayaaya{sv})}a{sv})", .data = idx }).child(0);
        const want = for (0..try subs.len()) |i| {
            const e = try subs.child(i);
            if (eql(u8, try (try e.child(0)).get([]const u8), arch)) break try csumOf(try (try e.child(1)).child(0));
        } else return error.NoSuchArch;
        const sub_name = try std.fmt.allocPrint(arena, "{s}-{s}-{s}.sub", .{ r.remote, arch, &hex(want) });
        var sub = cache.readFileAlloc(io, sub_name, arena, .limited(1 << 30)) catch null;
        if (sub != null and !same and !eql(u8, &sha(sub.?), &want)) sub = null;

        var paths: [2][]const u8 = undefined;
        var out: [2]?[]u8 = .{ null, null };
        var n: usize = 0;
        if (!same and r.verify_summary) {
            paths[n] = try std.fmt.allocPrint(arena, "summaries/{s}.idx.sig", .{&hex(sha(idx))});
            n += 1;
        }
        if (sub == null) {
            paths[n] = try std.fmt.allocPrint(arena, "summaries/{s}.gz", .{&hex(want)});
            n += 1;
        }
        try r.fetchAll(arena, paths[0..n], out[0..n]);
        const sig = if (same) old_sig else if (r.verify_summary) out[0] else null;
        if (r.verify_summary) try r.verifySigs(sig orelse return error.BadSignature, idx);
        if (sub == null) {
            var in: Io.Reader = .fixed(out[n - 1] orelse return error.NotFound);
            var s: unpack.Stream = undefined;
            try s.init(r.gpa, &in);
            defer s.deinit();
            sub = try s.reader.allocRemaining(arena, .limited(1 << 30));
            if (!eql(u8, &sha(sub.?), &want)) return error.BadChecksum;
            try r.writeFile(cache, sub_name, sub.?, 0o644, true);
            var it = cache.iterate();
            while (try it.next(io)) |e| if (!r.read_only and std.mem.startsWith(u8, e.name, sub_name[0 .. sub_name.len - 68]) and std.mem.endsWith(u8, e.name, ".sub") and !eql(u8, e.name, sub_name)) try cache.deleteFile(io, e.name);
        }
        if (!fresh) {
            try r.writeFile(cache, idx_name, idx, 0o644, true);
            if (sig) |x| try r.writeFile(cache, sig_name, x, 0o644, true);
        }
        return .{ .data = sub.? };
    }

    pub fn names(s: Summary, a: Allocator) ![]const []const u8 {
        const refs = try (Value{ .type = "(a(s(taya{sv}))a{sv})", .data = s.data }).child(0);
        const out = try a.alloc([]const u8, try refs.len());
        for (out, 0..) |*o, i| o.* = try (try (try refs.child(i)).child(0)).get([]const u8);
        return out;
    }

    pub fn lookup(s: Summary, ref: []const u8) !?Ref {
        const refs = try (Value{ .type = "(a(s(taya{sv}))a{sv})", .data = s.data }).child(0);
        var lo: usize = 0;
        var hi = try refs.len();
        while (lo < hi) {
            const mid = (lo + hi) / 2;
            const e = try refs.child(mid);
            switch (std.mem.order(u8, try (try e.child(0)).get([]const u8), ref)) {
                .lt => lo = mid + 1,
                .gt => hi = mid,
                .eq => {
                    const v = try e.child(1);
                    var out: Ref = .{ .commit = try csumOf(try v.child(1)), .size = try (try v.child(0)).get(u64) };
                    const extra = try v.child(2);
                    out.other = try extra.len();
                    if (try extra.lookup("xa.data")) |d| if (eql(u8, d.type, "(tts)")) {
                        out.installed = @byteSwap(try (try d.child(0)).get(u64));
                        out.download = @byteSwap(try (try d.child(1)).get(u64));
                        out.metadata = try (try d.child(2)).get([]const u8);
                        out.other -= 1;
                    };
                    if (try extra.lookup("ot.ts")) |t| if (eql(u8, t.type, "t")) {
                        out.timestamp = @byteSwap(try t.get(u64));
                        out.other -= 1;
                    };
                    return out;
                },
            }
        }
        return null;
    }
};

const Pull = struct {
    r: *Repo,
    arena: Allocator,
    dirs: []const []const u8,
    delta: []const u8 = "",
    parts: Value = undefined,
    swap: bool = false,
    seen: std.AutoHashMapUnmanaged([33]u8, void) = .empty,
    mutex: Io.Mutex = .init,

    fn claim(p: *Pull, kind: Kind, c: Csum) !bool {
        p.mutex.lockUncancelable(p.r.io);
        defer p.mutex.unlock(p.r.io);
        return !(try p.seen.getOrPut(p.arena, .{@backingInt(kind)} ++ c)).found_existing;
    }

    fn int(p: *const Pull, v: Value) !u64 {
        const x = try v.get(u64);
        return if (p.swap) @byteSwap(x) else x;
    }

    fn want(p: *const Pull, path: []const u8, dir: bool) bool {
        if (p.dirs.len == 0) return true;
        for (p.dirs) |d| if (eql(u8, d, path) or under(path, d) or (dir and under(d, path))) return true;
        return false;
    }

    fn inside(p: *const Pull, path: []const u8) bool {
        if (p.dirs.len == 0) return true;
        for (p.dirs) |d| if (eql(u8, d, path) or under(path, d)) return true;
        return false;
    }

    fn meta(p: *Pull, kind: Kind, c: Csum) ![]const u8 {
        if (p.r.has(kind, c)) return p.r.readObject(p.arena, kind, c);
        var buf: [96]u8 = undefined;
        const data = try p.r.http.getAlloc(p.arena, objectPath(&buf, kind, c, true), 1 << 30);
        try p.r.storeMeta(kind, c, data);
        return data;
    }

    fn file(p: *Pull, c: Csum) !void {
        var buf: [96]u8 = undefined;
        var z: struct {
            r: *Repo,
            c: Csum,
            pub fn take(s: *@This(), in: *Io.Reader) !void {
                const len = try in.takeInt(u32, .big);
                _ = try in.takeInt(u32, .big);
                const raw = try s.r.gpa.dupe(u8, try in.take(len));
                defer s.r.gpa.free(raw);
                const v: Value = .{ .type = filez_type, .data = raw };
                const h: Header = .{ .uid = try be(try v.child(1)), .gid = try be(try v.child(2)), .mode = try be(try v.child(3)), .rdev = try be(try v.child(4)), .target = try (try v.child(5)).get([]const u8), .xattrs = try v.child(6) };
                const zbuf = try s.r.gpa.alloc(u8, inflate.buffer_len);
                defer s.r.gpa.free(zbuf);
                var d: inflate.Gzip = undefined;
                d.initRaw(in, zbuf);
                try s.r.storeContent(s.c, h, @byteSwap(try (try v.child(0)).get(u64)), &d.reader);
            }
        } = .{ .r = p.r, .c = c };
        try p.r.http.get(objectPath(&buf, .file, c, true), &z);
    }

    fn tree(p: *Pull, q: *Job.Q, c: Csum, path: ?[]const u8) !void {
        const data = try p.meta(.dirtree, c);
        const at = path orelse return;
        const t: Value = .{ .type = tree_type, .data = data };
        const files = try t.child(0);
        for (0..try files.len()) |i| {
            const e = try files.child(i);
            const sub = try std.fmt.allocPrint(p.arena, "{s}/{s}", .{ at, try (try e.child(0)).get([]const u8) });
            const fc = try csumOf(try e.child(1));
            if (p.want(sub, false) and try p.claim(.file, fc) and !p.r.has(.file, fc)) try q.push(.{ .p = p, .what = .file, .csum = fc });
        }
        const dirs = try t.child(1);
        for (0..try dirs.len()) |i| {
            const e = try dirs.child(i);
            const sub = try std.fmt.allocPrint(p.arena, "{s}/{s}", .{ at, try (try e.child(0)).get([]const u8) });
            if (!p.want(sub, true)) continue;
            const tc = try csumOf(try e.child(1));
            const mc = try csumOf(try e.child(2));
            if (try p.claim(.dirmeta, mc) and !p.r.has(.dirmeta, mc)) try q.push(.{ .p = p, .what = .dirmeta, .csum = mc });
            if (!p.inside(sub) or try p.claim(.dirtree, tc)) try q.push(.{ .p = p, .what = .dirtree, .csum = tc, .path = sub });
        }
    }

    fn part(p: *Pull, i: usize) !void {
        const gpa = p.r.gpa;
        const e = try p.parts.child(i);
        const want_sum = try csumOf(try e.child(1));
        const path = try std.fmt.allocPrint(gpa, "deltas/{s}/{s}/{d}", .{ p.delta[0..2], p.delta[2..], i });
        defer gpa.free(path);
        const raw = try p.r.http.getAlloc(gpa, path, std.math.cast(usize, try p.int(try e.child(2))) orelse return error.BadDelta);
        defer gpa.free(raw);
        if (raw.len == 0 or !eql(u8, &sha(raw), &want_sum)) return error.BadChecksum;
        var in: Io.Reader = .fixed(raw[1..]);
        const out = switch (raw[0]) {
            '0' => raw[1..],
            'x' => blk: {
                var xz = try std.compress.xz.Decompress.init(&in, gpa, try gpa.alloc(u8, 1 << 16));
                defer xz.deinit();
                break :blk try xz.reader.allocRemaining(gpa, .limited(1 << 31));
            },
            else => return error.Unsupported,
        };
        defer if (raw[0] == 'x') gpa.free(out);
        try p.apply(.{ .type = part_type, .data = out }, try (try e.child(4)).get([]const u8));
    }

    fn apply(p: *Pull, payload: Value, objs: []const u8) !void {
        const gpa = p.r.gpa;
        if (objs.len % 33 != 0) return error.BadDelta;
        const modes = try payload.child(0);
        const xattrs = try payload.child(1);
        const blob = try (try payload.child(2)).get([]const u8);
        const ops = try (try payload.child(3)).get([]const u8);
        var pos: usize = 0;
        var k: usize = 0;
        var source: ?[]u8 = null;
        defer if (source) |s| gpa.free(s);
        var open: ?struct { c: Csum, h: Header, buf: std.ArrayList(u8) } = null;
        defer if (open) |*o| o.buf.deinit(gpa);
        while (pos < ops.len) {
            const op = ops[pos];
            pos += 1;
            switch (op) {
                'S', 'o' => {
                    if (open != null or k * 33 >= objs.len) return error.BadDelta;
                    const kind: Kind = @fromBackingInt(@intCast(objs[k * 33]));
                    const c = objs[k * 33 + 1 ..][0..32].*;
                    k += 1;
                    if (kind != .file) {
                        if (op != 'S') return error.Unsupported;
                        const size = try varint(ops, &pos);
                        const data = try slice(blob, try varint(ops, &pos), size);
                        if (!p.r.has(kind, c)) try p.r.storeMeta(kind, c, data);
                        continue;
                    }
                    const h = try header(modes, xattrs, try varint(ops, &pos), try varint(ops, &pos));
                    const size = try varint(ops, &pos);
                    if (op == 'o') {
                        open = .{ .c = c, .h = h, .buf = try .initCapacity(gpa, std.math.cast(usize, size) orelse return error.BadDelta) };
                        continue;
                    }
                    const data = try slice(blob, try varint(ops, &pos), size);
                    if (!p.r.has(.file, c)) try p.r.storeSlice(c, h, data);
                },
                'w' => {
                    const o = if (open) |*o| o else return error.BadDelta;
                    const size = try varint(ops, &pos);
                    try o.buf.appendSlice(gpa, try slice(source orelse blob, try varint(ops, &pos), size));
                },
                'r' => {
                    const c = (try slice(blob, try varint(ops, &pos), 32))[0..32].*;
                    if (source) |s| gpa.free(s);
                    source = null;
                    source = try p.r.readObject(gpa, .file, c);
                },
                'R' => {
                    if (source) |s| gpa.free(s);
                    source = null;
                },
                'B' => {
                    const o = if (open) |*o| o else return error.BadDelta;
                    const off = try varint(ops, &pos);
                    try bspatch(gpa, source orelse return error.BadDelta, try slice(blob, off, try varint(ops, &pos)), &o.buf);
                },
                'c' => {
                    var o = open orelse return error.BadDelta;
                    open = null;
                    defer o.buf.deinit(gpa);
                    if (!p.r.has(.file, o.c)) try p.r.storeSlice(o.c, o.h, o.buf.items);
                },
                else => return error.Unsupported,
            }
        }
        if (k * 33 != objs.len or open != null) return error.BadDelta;
    }
};

pub fn bspatch(gpa: Allocator, old: []const u8, patch: []const u8, out: *std.ArrayList(u8)) !void {
    var pos: usize = 0;
    var at: i64 = 0;
    while (pos < patch.len) {
        var ctl: [3]i64 = undefined;
        for (&ctl) |*v| {
            const raw = std.mem.readInt(u64, (try slice(patch, pos, 8))[0..8], .little);
            pos += 8;
            const mag: i64 = @intCast(raw & std.math.maxInt(i64));
            v.* = if (raw >> 63 == 1) -mag else mag;
        }
        if (ctl[0] < 0 or ctl[1] < 0) return error.BadDelta;
        const diff = try slice(patch, pos, @intCast(ctl[0]));
        pos += diff.len;
        try out.ensureUnusedCapacity(gpa, diff.len);
        for (diff, 0..) |d, i| {
            const o = at + @as(i64, @intCast(i));
            out.appendAssumeCapacity(d +% if (o >= 0 and o < old.len) old[@intCast(o)] else 0);
        }
        const extra = try slice(patch, pos, @intCast(ctl[1]));
        pos += extra.len;
        try out.appendSlice(gpa, extra);
        at += ctl[0] + ctl[2];
    }
}

fn under(a: []const u8, b: []const u8) bool {
    return a.len > b.len and std.mem.startsWith(u8, a, b) and a[b.len] == '/';
}

fn slice(blob: []const u8, off: u64, len: u64) ![]const u8 {
    if (off > blob.len or len > blob.len - off) return error.BadDelta;
    return blob[@intCast(off)..][0..@intCast(len)];
}

fn header(modes: Value, xattrs: Value, mi: u64, xi: u64) !Header {
    if (mi >= try modes.len() or xi >= try xattrs.len()) return error.BadDelta;
    const m = try modes.child(@intCast(mi));
    return .{ .uid = try be(try m.child(0)), .gid = try be(try m.child(1)), .mode = try be(try m.child(2)), .xattrs = try xattrs.child(@intCast(xi)) };
}

fn be(v: Value) !u32 {
    return @byteSwap(try v.get(u32));
}

const Job = struct {
    p: *Pull,
    what: enum { file, dirtree, dirmeta, meta, part },
    csum: Csum = undefined,
    kind: Kind = .file,
    index: usize = 0,
    path: ?[]const u8 = null,
    const Q = mirrors.Queue(Job);
    pub fn work(j: Job, q: *Q) !void {
        switch (j.what) {
            .file => try j.p.file(j.csum),
            .dirtree => try j.p.tree(q, j.csum, j.path),
            .dirmeta => _ = try j.p.meta(.dirmeta, j.csum),
            .meta => _ = try j.p.meta(j.kind, j.csum),
            .part => try j.p.part(j.index),
        }
    }
};

pub fn pull(r: *Repo, ref: []const u8, commit: Csum, subpaths: []const []const u8) !void {
    const io = r.io;
    var arena_state: std.heap.ArenaAllocator = .init(r.gpa);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const lock = try r.dir.createFile(io, ".lock", .{ .truncate = false, .permissions = .fromMode(0o640) });
    defer lock.close(io);
    try lock.lock(io, .shared);

    var dirs: std.ArrayList([]const u8) = .empty;
    if (subpaths.len > 0) try dirs.append(arena, "/metadata");
    for (subpaths) |s| try dirs.append(arena, try std.fmt.allocPrint(arena, "/files{s}", .{std.mem.trimEnd(u8, s, "/")}));
    var p: Pull = .{ .r = r, .arena = arena, .dirs = dirs.items };

    const h = hex(commit);
    var cbuf: [96]u8 = undefined;
    var mbuf: [96]u8 = undefined;
    const marker = try std.fmt.allocPrint(arena, "state/{s}.commitpartial", .{&h});
    const partial = if (r.dir.access(io, marker, .{})) |_| true else |_| false;
    const have = r.has(.commit, commit);
    var name_buf: [43]u8 = undefined;
    const name = deltaName(&name_buf, commit);

    const use_delta = subpaths.len == 0 and !(have and !partial);
    var commitmeta: ?[]const u8 = null;
    if (have and !use_delta) commitmeta = r.dir.readFileAlloc(io, objectPath(&mbuf, .commitmeta, commit, false), arena, .limited(1 << 20)) catch null;
    var paths: std.ArrayList([]const u8) = .empty;
    if (commitmeta == null) try paths.append(arena, objectPath(&mbuf, .commitmeta, commit, true));
    if (use_delta) try paths.appendSlice(arena, &.{
        "config",
        try std.fmt.allocPrint(arena, "delta-indexes/{s}/{s}.index", .{ name[0..2], name[2..] }),
        try std.fmt.allocPrint(arena, "deltas/{s}/{s}/superblock", .{ name[0..2], name[2..] }),
    }) else if (!have) try paths.append(arena, objectPath(&cbuf, .commit, commit, true));
    const got = try arena.alloc(?[]u8, paths.items.len);
    try r.fetchAll(arena, paths.items, got);
    if (commitmeta == null) commitmeta = got[0];

    var cdata: ?[]const u8 = if (have) try r.readObject(arena, .commit, commit) else if (!use_delta) got[1] else null;
    var sb: ?Value = null;
    if (use_delta) {
        if (got[1]) |config| if (std.mem.indexOf(u8, config, "mode=archive") == null) return error.Unsupported;
        if (got[2] != null and got[3] != null) {
            const index = try (Value{ .type = "a{sv}", .data = got[2].? }).lookup("ostree.static-deltas");
            const entry = if (index) |x| try x.lookup(&h) else null;
            if (entry) |x| if (eql(u8, x.type, "ay") and eql(u8, &try csumOf(x), &sha(got[3].?))) {
                sb = .{ .type = superblock_type, .data = got[3].? };
                const to = try (try sb.?.child(3)).get([]const u8);
                if ((try (try sb.?.child(2)).len()) != 0 or !eql(u8, to, &commit)) return error.BadDelta;
                cdata = (try sb.?.child(4)).data;
            };
        }
        if (cdata == null) cdata = try r.http.getAlloc(arena, objectPath(&cbuf, .commit, commit, true), 1 << 30);
    }
    const c = cdata orelse return error.NotFound;
    if (!eql(u8, &sha(c), &commit)) return error.BadChecksum;

    if (r.verify) try r.verifySigs(commitmeta orelse return error.BadSignature, c);
    const cv: Value = .{ .type = commit_type, .data = c };
    const cmeta = try cv.child(0);
    if (try cmeta.lookup("ostree.ref-binding")) |b| {
        if (!eql(u8, b.type, "as")) return error.RefMismatch;
        for (0..try b.len()) |i| {
            if (eql(u8, try (try b.child(i)).get([]const u8), ref)) break;
        } else return error.RefMismatch;
    }
    if (r.collection) |col| if (try cmeta.lookup("ostree.collection-binding")) |b| if (!eql(u8, try b.get([]const u8), col)) return error.RefMismatch;

    if (!have or partial) {
        if (!partial) try r.writeFile(r.dir, marker, "", 0o644, true);
        if (commitmeta) |m| try r.writeFile(r.dir, objectPath(&mbuf, .commitmeta, commit, false), m, 0o644, true);
        if (!have) try r.storeMeta(.commit, commit, c);

        var q: Job.Q = .{ .io = io, .gpa = r.gpa };
        var walk = sb == null;
        if (sb) |s| {
            p.delta = name;
            p.parts = try s.child(6);
            const endian = try (try s.child(0)).lookup("ostree.endianness");
            p.swap = endian != null and eql(u8, endian.?.type, "y") and endian.?.data[0] == 'B';
            for (0..try p.parts.len()) |i| {
                const objs = try (try (try p.parts.child(i)).child(4)).get([]const u8);
                var j: usize = 0;
                while (j + 33 <= objs.len) : (j += 33) if (!r.has(@fromBackingInt(@intCast(objs[j])), objs[j + 1 ..][0..32].*)) break;
                if (j < objs.len) try q.push(.{ .p = &p, .what = .part, .index = i });
            }
            const fallbacks = try s.child(7);
            for (0..try fallbacks.len()) |i| {
                const f = try fallbacks.child(i);
                const kind: Kind = @fromBackingInt(@intCast(try (try f.child(0)).get(u8)));
                const fc = try csumOf(try f.child(1));
                if (r.has(kind, fc)) continue;
                try q.push(if (kind == .file) .{ .p = &p, .what = .file, .csum = fc } else .{ .p = &p, .what = .meta, .kind = kind, .csum = fc });
            }
            q.run(workers) catch |e| {
                if (e != error.Unsupported) return e;
                q = .{ .io = io, .gpa = r.gpa };
                walk = true;
            };
        }
        if (walk) {
            const root = try csumOf(try cv.child(6));
            try q.push(.{ .p = &p, .what = .dirtree, .csum = root, .path = "" });
            const rm = try csumOf(try cv.child(7));
            if (!r.has(.dirmeta, rm)) try q.push(.{ .p = &p, .what = .dirmeta, .csum = rm });
            try q.run(workers);
        }
        _ = std.os.linux.syncfs(r.dir.handle);
        if (subpaths.len == 0) try r.dir.deleteFile(io, marker);
    } else if (commitmeta) |m| try r.writeFile(r.dir, objectPath(&mbuf, .commitmeta, commit, false), m, 0o644, true);

    const ref_path = try std.fmt.allocPrint(arena, "refs/remotes/{s}/{s}", .{ r.remote, ref });
    try r.writeFile(r.dir, ref_path, try std.fmt.allocPrint(arena, "{s}\n", .{&h}), 0o644, true);
}

const testing = std.testing;
const fixture_commit = "a7d9ae6844db83cff2d5ea18c908d5ab3a1514cae7c326c5b69419ad125c6362";
const fixture_ref = "app/org.t.A/x86_64/stable";

const Fixture = struct {
    arena_state: std.heap.ArenaAllocator,
    tmp: testing.TmpDir,
    root: []const u8,
    repo: Repo = undefined,

    fn init(f: *Fixture, server: ?[]const u8, keyring: []const u8, verify_summary: bool) !void {
        const io = testing.io;
        f.* = .{ .arena_state = .init(testing.allocator), .tmp = testing.tmpDir(.{}), .root = "" };
        const a = f.arena_state.allocator();
        const cwd = try std.process.currentPathAlloc(io, a);
        f.root = try std.fmt.allocPrint(a, "{s}/.zig-cache/tmp/{s}", .{ cwd, f.tmp.sub_path });
        const url = try std.fmt.allocPrint(a, "file://{s}", .{server orelse try std.fmt.allocPrint(a, "{s}/src/core/testdata/ostree/repo", .{cwd})});
        try f.tmp.dir.createDirPath(io, "repo/objects");
        try f.tmp.dir.writeFile(io, .{ .sub_path = "repo/config", .data = try std.fmt.allocPrint(a, "[core]\nrepo_version=1\nmode=bare-user-only\n\n[remote \"t\"]\ngpg-verify=true\ngpg-verify-summary={}\nurl={s}\n", .{ verify_summary, url }) });
        try f.tmp.dir.writeFile(io, .{ .sub_path = "repo/t.trustedkeys.gpg", .data = keyring });
        f.repo = try Repo.open(io, testing.allocator, a, null, try std.fmt.allocPrint(a, "{s}/repo", .{f.root}), "t");
    }

    fn deinit(f: *Fixture) void {
        f.repo.deinit();
        f.tmp.cleanup();
        f.arena_state.deinit();
    }

    fn read(f: *Fixture, path: []const u8) ![]u8 {
        return f.tmp.dir.readFileAlloc(testing.io, path, f.arena_state.allocator(), .limited(1 << 20));
    }

    fn exists(f: *Fixture, path: []const u8) bool {
        f.tmp.dir.access(testing.io, path, .{ .follow_symlinks = false }) catch return false;
        return true;
    }

    fn copyServer(f: *Fixture) ![]const u8 {
        const io = testing.io;
        const a = f.arena_state.allocator();
        var src = try Io.Dir.cwd().openDir(io, "src/core/testdata/ostree/repo", .{ .iterate = true });
        defer src.close(io);
        var w = try src.walk(a);
        while (try w.next(io)) |e| {
            const dst = try std.fmt.allocPrint(a, "srv/{s}", .{e.path});
            switch (if (e.kind == .unknown) (try src.statFile(io, e.path, .{})).kind else e.kind) {
                .directory => try f.tmp.dir.createDirPath(io, dst),
                .file => {
                    try f.tmp.dir.createDirPath(io, std.fs.path.dirname(dst).?);
                    try src.copyFile(e.path, f.tmp.dir, dst, io, .{});
                },
                else => {},
            }
        }
        return std.fmt.allocPrint(a, "{s}/srv", .{f.root});
    }
};

const key = @embedFile("testdata/ostree/key.gpg");

test "delta names and content checksums match ostree" {
    var b: [43]u8 = undefined;
    try testing.expectEqualStrings("uS5K3sCXCGSjJj4f6ZjD9zSgFa6yGVxnB0Ntpr+YwY4", deltaName(&b, try parseHex("b92e4adec0970864a3263e1fe998c3f734a015aeb2195c6707436da6bf98c18e")));
    try testing.expectEqualStrings("p9muaETbg8_y1eoYyQjVqzoVFMrnwybFtpQZrRJcY2I", deltaName(&b, try parseHex(fixture_commit)));
    const gpa = testing.allocator;
    const cases = .{
        .{ "58450666abdd507447dd395d62422cf77e5cff53da96b3e9c54826024be58ae6", Header{ .uid = 0, .gid = 0, .mode = 0o100644 }, "hallo\n" },
        .{ "0e2bd3c4a979c739ecc3e541aeaf931022823b52be68633b0a4ad424a7854340", Header{ .uid = 0, .gid = 0, .mode = 0o100755 }, "#!/bin/sh\necho a\n" },
        .{ "cc700d46f407c6c5ab2d5dde474366a928b7398277e61162e7f8ec06f469f07e", Header{ .uid = 0, .gid = 0, .mode = 0o100644 }, "" },
        .{ "438802d990f25270d36f902bc9ce9d0737b88f9ae0b41ed59ec9e47c28523e0a", Header{ .uid = 0, .gid = 0, .mode = 0o120777, .target = "a" }, "" },
    };
    inline for (cases) |c| try testing.expectEqualStrings(c[0], &hex(try contentChecksum(gpa, c[1], c[2])));
    try testing.expect(!eql(u8, cases[0][0], &hex(try contentChecksum(gpa, .{ .uid = 0, .gid = 0, .mode = 0o100755 }, "hallo\n"))));
}

test "superblock of the fixture delta" {
    const io = testing.io;
    var arena_state: std.heap.ArenaAllocator = .init(testing.allocator);
    defer arena_state.deinit();
    const a = arena_state.allocator();
    const d = "src/core/testdata/ostree/repo/";
    const data = try Io.Dir.cwd().readFileAlloc(io, d ++ "deltas/p9/muaETbg8_y1eoYyQjVqzoVFMrnwybFtpQZrRJcY2I/superblock", a, .unlimited);
    const index = try Io.Dir.cwd().readFileAlloc(io, d ++ "delta-indexes/p9/muaETbg8_y1eoYyQjVqzoVFMrnwybFtpQZrRJcY2I.index", a, .unlimited);
    const entry = (try (try (Value{ .type = "a{sv}", .data = index }).lookup("ostree.static-deltas")).?.lookup(fixture_commit)).?;
    try testing.expectEqualSlices(u8, &sha(data), try entry.get([]const u8));
    const sb: Value = .{ .type = superblock_type, .data = data };
    try testing.expectEqual('l', (try (try sb.child(0)).lookup("ostree.endianness")).?.data[0]);
    try testing.expectEqual(0, try (try sb.child(2)).len());
    try testing.expectEqualStrings(fixture_commit, &hex(try csumOf(try sb.child(3))));
    try testing.expectEqualStrings(fixture_commit, &hex(sha((try sb.child(4)).data)));
    const parts = try sb.child(6);
    try testing.expectEqual(1, try parts.len());
    const part0 = try Io.Dir.cwd().readFileAlloc(io, d ++ "deltas/p9/muaETbg8_y1eoYyQjVqzoVFMrnwybFtpQZrRJcY2I/0", a, .unlimited);
    try testing.expectEqualSlices(u8, &sha(part0), try (try (try parts.child(0)).child(1)).get([]const u8));
    try testing.expectEqual(part0.len, try (try (try parts.child(0)).child(2)).get(u64));
    try testing.expectEqual(0, (try (try (try parts.child(0)).child(4)).get([]const u8)).len % 33);
    try testing.expectEqual(0, try (try sb.child(7)).len());
}

test "pull a signed repo the way flatpak leaves it" {
    var f: Fixture = undefined;
    try f.init(null, key, true);
    defer f.deinit();
    const a = f.arena_state.allocator();
    const s = try Summary.load(&f.repo, a, "x86_64");
    const e = (try s.lookup(fixture_ref)).?;
    try testing.expectEqualStrings(fixture_commit, &hex(e.commit));
    try testing.expect(std.mem.indexOf(u8, e.metadata, "name=org.t.A") != null);
    try testing.expect(e.installed > 0 and e.size > 0 and e.timestamp > 0);
    try testing.expectEqual(null, try s.lookup("app/org.t.B/x86_64/stable"));
    try testing.expect(f.exists("repo/tmp/cache/summaries/t.idx") and f.exists("repo/tmp/cache/summaries/t.idx.sig"));
    try testing.expectEqualSlices(u8, s.data, try f.read("repo/tmp/cache/summaries/t-x86_64-46c9bf29ffad68b94b9f764115f60c91495d6ba16e865e191eae40caa89f1d31.sub"));

    try pull(&f.repo, fixture_ref, e.commit, &.{});
    try testing.expectEqualStrings(fixture_commit ++ "\n", try f.read("repo/refs/remotes/t/" ++ fixture_ref));
    try testing.expect(!f.exists("repo/state/" ++ fixture_commit ++ ".commitpartial"));
    try testing.expect(f.exists("repo/.lock") and f.exists("repo/objects/a7/d9ae6844db83cff2d5ea18c908d5ab3a1514cae7c326c5b69419ad125c6362.commitmeta"));
    try testing.expectEqualStrings("hallo\n", try f.read("repo/objects/58/450666abdd507447dd395d62422cf77e5cff53da96b3e9c54826024be58ae6.file"));
    const st = try f.tmp.dir.statFile(testing.io, "repo/objects/0e/2bd3c4a979c739ecc3e541aeaf931022823b52be68633b0a4ad424a7854340.file", .{});
    try testing.expectEqual(0o755, st.permissions.toMode() & 0o7777);
    try testing.expectEqual(0, st.mtime.nanoseconds);
    var lb: [16]u8 = undefined;
    try testing.expectEqualStrings("a", lb[0..try f.tmp.dir.readLink(testing.io, "repo/objects/43/8802d990f25270d36f902bc9ce9d0737b88f9ae0b41ed59ec9e47c28523e0a.file", &lb)]);

    const before = f.repo.http.requests.load(.monotonic);
    _ = try Summary.load(&f.repo, a, "x86_64");
    try pull(&f.repo, fixture_ref, e.commit, &.{});
    try testing.expectEqual(before, f.repo.http.requests.load(.monotonic));
}

test "a subpath pull fetches only that path and stays partial" {
    var f: Fixture = undefined;
    try f.init(null, key, true);
    defer f.deinit();
    try pull(&f.repo, fixture_ref, try parseHex(fixture_commit), &.{"/share/de/"});
    try testing.expect(f.exists("repo/state/" ++ fixture_commit ++ ".commitpartial"));
    try testing.expect(f.exists("repo/refs/remotes/t/" ++ fixture_ref));
    try testing.expect(f.exists("repo/objects/58/450666abdd507447dd395d62422cf77e5cff53da96b3e9c54826024be58ae6.file"));
    try testing.expect(f.exists("repo/objects/91/de2fc437ae95ffef1410ecb04109cf1e31197e884f0c59a8ea857ccfbc513f.file"));
    try testing.expect(!f.exists("repo/objects/d5/b63a5c8cb26167b71d2913ce3c21fc9eb6739e7df96dd3f9339b102b8e0ff9.file"));
    try testing.expect(!f.exists("repo/objects/0e/2bd3c4a979c739ecc3e541aeaf931022823b52be68633b0a4ad424a7854340.file"));
    try testing.expect(!f.exists("repo/objects/51/786b64a1557794ddceb56f4c2091d3150810d797e41a700451059f1c60b845.dirtree"));
    try pull(&f.repo, fixture_ref, try parseHex(fixture_commit), &.{});
    try testing.expect(!f.exists("repo/state/" ++ fixture_commit ++ ".commitpartial"));
    try testing.expect(f.exists("repo/objects/0e/2bd3c4a979c739ecc3e541aeaf931022823b52be68633b0a4ad424a7854340.file"));
}

test "a wrong key fails closed and leaves no commit" {
    var f: Fixture = undefined;
    try f.init(null, @embedFile("testdata/pgp/ed.gpg"), true);
    defer f.deinit();
    try testing.expectError(error.BadSignature, Summary.load(&f.repo, f.arena_state.allocator(), "x86_64"));
    f.repo.verify_summary = false;
    _ = try Summary.load(&f.repo, f.arena_state.allocator(), "x86_64");
    try testing.expectError(error.BadSignature, pull(&f.repo, fixture_ref, try parseHex(fixture_commit), &.{}));
    try testing.expectError(error.BadSignature, pull(&f.repo, fixture_ref, try parseHex(fixture_commit), &.{"/share/de"}));
    try testing.expect(!f.exists("repo/objects/a7"));
    try testing.expect(!f.exists("repo/refs/remotes/t"));
    try testing.expect(!f.exists("repo/state/" ++ fixture_commit ++ ".commitpartial"));
}

test "a corrupt part or object fails closed" {
    var f: Fixture = undefined;
    try f.init(null, key, true);
    defer f.deinit();
    const io = testing.io;
    const srv = try f.copyServer();
    f.repo.http.base = try std.fmt.allocPrint(f.arena_state.allocator(), "file://{s}", .{srv});
    const part = "srv/deltas/p9/muaETbg8_y1eoYyQjVqzoVFMrnwybFtpQZrRJcY2I/0";
    const p = try f.read(part);
    p[p.len - 20] ^= 1;
    try f.tmp.dir.writeFile(io, .{ .sub_path = part, .data = p });
    try testing.expectError(error.BadChecksum, pull(&f.repo, fixture_ref, try parseHex(fixture_commit), &.{}));
    try testing.expect(!f.exists("repo/refs/remotes/t"));
    try testing.expect(f.exists("repo/state/" ++ fixture_commit ++ ".commitpartial"));
    const obj = "srv/objects/58/450666abdd507447dd395d62422cf77e5cff53da96b3e9c54826024be58ae6.filez";
    const z = try f.read(obj);
    z[27] ^= 1;
    try f.tmp.dir.writeFile(io, .{ .sub_path = obj, .data = z });
    try testing.expectError(error.BadChecksum, pull(&f.repo, fixture_ref, try parseHex(fixture_commit), &.{"/share/de"}));
    try testing.expect(!f.exists("repo/objects/58/450666abdd507447dd395d62422cf77e5cff53da96b3e9c54826024be58ae6.file"));
    try testing.expect(!f.exists("repo/refs/remotes/t"));
}

test "delta ops write every object kind and check each checksum" {
    var f: Fixture = undefined;
    try f.init("/nonexistent", key, false);
    defer f.deinit();
    const gpa = testing.allocator;
    const r = &f.repo;
    const reg: Header = .{ .uid = 0, .gid = 0, .mode = 0o100644 };
    const old1 = try contentChecksum(gpa, reg, "hello world\n");
    const old2 = try contentChecksum(gpa, reg, "hi\n");
    var in1: Io.Reader = .fixed("hello world\n");
    try r.storeContent(old1, reg, 12, &in1);
    var in2: Io.Reader = .fixed("hi\n");
    try r.storeContent(old2, reg, 3, &in2);

    const dirmeta = "\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x41\xed";
    const patch = "\x01\x00\x00\x00\x00\x00\x00\x00\x02\x00\x00\x00\x00\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00o\n";
    const blob = dirmeta ++ "tgt" ++ "abc" ++ old1 ++ "XY" ++ old2 ++ patch;
    const ops = "S\x0c\x00" ++ "S\x01\x00\x03\x0c" ++ "S\x00\x00\x03\x0f" ++ "o\x00\x00\x07" ++ "w\x02\x32" ++ "r\x12" ++ "w\x05\x06" ++ "Rc" ++ "r\x34" ++ "o\x00\x00\x03" ++ "B\x54\x1b" ++ "cR";
    const modes = .{ .{ @byteSwap(@as(u32, 0)), @byteSwap(@as(u32, 0)), @byteSwap(@as(u32, 0o100644)) }, .{ @byteSwap(@as(u32, 0)), @byteSwap(@as(u32, 0)), @byteSwap(@as(u32, 0o120777)) } };
    const payload = try gv.encode(gpa, part_type, .{ modes, .{.{}}, blob, ops });
    defer gpa.free(payload.data);
    const want = [_]struct { Kind, Csum }{
        .{ .dirmeta, sha(dirmeta) },
        .{ .file, try contentChecksum(gpa, .{ .uid = 0, .gid = 0, .mode = 0o120777, .target = "tgt" }, "") },
        .{ .file, try contentChecksum(gpa, reg, "abc") },
        .{ .file, try contentChecksum(gpa, reg, "XYworld") },
        .{ .file, try contentChecksum(gpa, reg, "ho\n") },
    };
    var objs: [want.len * 33]u8 = undefined;
    for (want, 0..) |w, i| objs[i * 33 ..][0..33].* = .{@backingInt(w[0])} ++ w[1];
    var p: Pull = .{ .r = r, .arena = f.arena_state.allocator(), .dirs = &.{} };
    try p.apply(payload, &objs);
    for (want) |w| try testing.expect(r.has(w[0], w[1]));
    var b: [96]u8 = undefined;
    try testing.expectEqualStrings("XYworld", try f.read(try std.fmt.allocPrint(f.arena_state.allocator(), "repo/{s}", .{objectPath(&b, .file, want[3][1], false)})));

    objs[33 * 2 + 5] ^= 1;
    try testing.expectError(error.BadChecksum, p.apply(payload, &objs));
    try testing.expectError(error.BadDelta, p.apply(payload, objs[0..33]));
    const bad = try gv.encode(gpa, part_type, .{ modes, .{.{}}, blob, "S\x0c\x80" });
    defer gpa.free(bad.data);
    try testing.expectError(error.BadDelta, p.apply(bad, objs[0..33]));
    const far = try gv.encode(gpa, part_type, .{ modes, .{.{}}, blob, "S\x0c\x7f" });
    defer gpa.free(far.data);
    try testing.expectError(error.BadDelta, p.apply(far, objs[0..33]));
}
