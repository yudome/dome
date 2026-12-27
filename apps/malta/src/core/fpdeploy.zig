const std = @import("std");
const gv = @import("gvariant.zig");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const linux = std.os.linux;
const fd_t = linux.fd_t;
const eql = std.mem.eql;
const startsWith = std.mem.startsWith;
const endsWith = std.mem.endsWith;

pub const Ref = struct {
    kind: []const u8,
    id: []const u8,
    arch: []const u8,
    branch: []const u8,

    pub fn parse(s: []const u8) !Ref {
        var it = std.mem.splitScalar(u8, s, '/');
        var p: [4][]const u8 = undefined;
        for (&p) |*x| x.* = try valid(it.next() orelse return error.BadRef);
        if (it.next() != null or !(eql(u8, p[0], "app") or eql(u8, p[0], "runtime"))) return error.BadRef;
        return .{ .kind = p[0], .id = p[1], .arch = p[2], .branch = p[3] };
    }
};

const Dict = std.StringArrayHashMapUnmanaged(gv.Value);

pub fn deploy(io: Io, gpa: Allocator, fdir: []const u8, ref: []const u8, hex: []const u8, origin: []const u8, subpaths: []const []const u8) !void {
    var arena: std.heap.ArenaAllocator = .init(gpa);
    defer arena.deinit();
    const a = arena.allocator();
    _ = linux.syscall1(.umask, 0o022);
    const r = try Ref.parse(ref);
    const app = eql(u8, r.kind, "app");
    var csum: [32]u8 = undefined;
    if (hex.len != 64 or !eql(u8, &std.fmt.bytesToHex((std.fmt.hexToBytes(&csum, hex) catch return error.BadCommit)[0..32].*, .lower), hex)) return error.BadCommit;

    const F = try Io.Dir.cwd().openDir(io, fdir, .{});
    defer F.close(io);
    const objs = try F.openDir(io, "repo/objects", .{});
    defer objs.close(io);
    var b: [80]u8 = undefined;
    const cdata = try objs.readFileAlloc(io, obj(&b, &csum, "commit"), a, .limited(64 << 20));
    var h: [32]u8 = undefined;
    std.crypto.hash.sha2.Sha256.hash(cdata, &h, .{});
    if (!eql(u8, &h, &csum)) return error.BadCommit;
    const commit: gv.Value = .{ .type = "(a{sv}aya(say)sstayay)", .data = cdata };

    var suffix: std.ArrayList(u8) = .empty;
    var sel: std.ArrayList([]const u8) = .empty;
    for (subpaths) |sp| {
        if (sp.len < 2 or sp[0] != '/') return error.BadName;
        var it = std.mem.splitScalar(u8, sp[1..], '/');
        while (it.next()) |c| _ = try valid(c);
        for (sp) |ch| try suffix.append(a, if (ch == '/') '-' else ch);
        try sel.append(gpa, try std.fmt.allocPrint(a, "files{s}", .{sp}));
    }
    if (sel.items.len > 0) try sel.append(gpa, "metadata");

    const base = try std.fmt.allocPrint(a, "{s}/{s}/{s}/{s}", .{ r.kind, r.id, r.arch, r.branch });
    try F.createDirPath(io, base);
    const bd = try F.openDir(io, base, .{});
    defer bd.close(io);
    const final = try std.fmt.allocPrintSentinel(a, "{s}{s}", .{ hex, suffix.items }, 0);
    if (bd.access(io, final, .{})) |_| return error.AlreadyDeployed else |_| {}
    const tmp = try std.fmt.allocPrintSentinel(a, ".{s}-{s}", .{ hex, &rand(io) }, 0);
    _ = try ok(linux.mkdirat(bd.handle, tmp, 0o755));
    errdefer bd.deleteTree(io, tmp) catch {};
    const root = try bd.openDir(io, tmp, .{});
    defer root.close(io);

    var co: Co = .{ .io = io, .gpa = gpa, .objs = objs.handle, .root = root.handle };
    defer co.modes.deinit(gpa);
    co.group.async(io, Co.tree, .{ &co, try gpa.dupeSentinel(u8, ".", 0), try sum(try commit.child(6)), try sum(try commit.child(7)), try sel.toOwnedSlice(gpa) });
    try co.group.await(io);
    if (co.err.load(.monotonic) != 0) return @errorFromInt(co.err.load(.monotonic));

    try create(root.handle, "files/.ref", "", 0o644);
    const meta = try Kf.parse(a, try root.readFileAlloc(io, "metadata", a, .limited(1 << 20)));
    if (!app and exists(io, root, "files/etc")) {
        for ([_][:0]const u8{ "files/etc/passwd", "files/etc/group", "files/etc/machine-id" }) |p| create(root.handle, p, "", 0o644) catch |e| if (e != error.PathAlreadyExists) return e;
        _ = ok(linux.symlinkat("/run/host/monitor/resolv.conf", root.handle, "files/etc/resolv.conf")) catch |e| if (e != error.PathAlreadyExists) return e;
    }
    if (app) {
        root.deleteTree(io, "export/bin") catch {};
        try root.createDirPath(io, "export/bin");
        const ex = try root.openDir(io, "export", .{ .iterate = true });
        defer ex.close(io);
        try exportTree(a, io, ex, "", r, try tags(a, meta));
        try create(root.handle, try std.fmt.allocPrintSentinel(a, "export/bin/{s}", .{r.id}, 0), try std.fmt.allocPrint(a, "#!/bin/sh\nexec /usr/bin/flatpak run --branch={s} --arch={s} {s} \"$@\"\n", .{ r.branch, r.arch, r.id }), 0o755);
    }

    const gz = root.readFileAlloc(io, try std.fmt.allocPrint(a, "files/share/app-info/xmls/{s}.xml.gz", .{r.id}), a, .limited(64 << 20)) catch null;
    const dict = try info(a, r, meta, try commit.child(0), @byteSwap(try (try commit.child(5)).get(u64)), if (gz) |z| gunzip(a, z) catch null else null);
    const dep = try encodeDeploy(a, origin, hex, subpaths, co.size.load(.monotonic), dict);
    try create(root.handle, "deploy", dep.data, 0o644);
    _ = try ok(linux.renameat(bd.handle, tmp, bd.handle, final));

    const act = try std.fmt.allocPrintSentinel(a, ".active-{s}", .{&rand(io)}, 0);
    _ = try ok(linux.symlinkat(final, bd.handle, act));
    _ = try ok(linux.renameat(bd.handle, act, bd.handle, "active"));

    const rp = try std.fmt.allocPrintSentinel(a, "repo/refs/heads/deploy/{s}", .{ref}, 0);
    const rt = try std.fmt.allocPrintSentinel(a, "{s}.{s}", .{ rp, &rand(io) }, 0);
    try F.createDirPath(io, std.fs.path.dirname(rp).?);
    try create(F.handle, rt, try std.fmt.allocPrint(a, "{s}\n", .{hex}), 0o644);
    _ = try ok(linux.renameat(F.handle, rt, F.handle, rp));
    _ = linux.utimensat(F.handle, "repo", null, 0);

    if (app) {
        const cur = try std.fmt.allocPrintSentinel(a, "app/{s}/current", .{r.id}, 0);
        _ = linux.unlinkat(F.handle, cur, 0);
        _ = try ok(linux.symlinkat(try std.fmt.allocPrintSentinel(a, "{s}/{s}", .{ r.arch, r.branch }, 0), F.handle, cur));
        for ([_][]const u8{ "bin", "share/applications", "share/icons", "share/dbus-1/services", "share/gnome-shell/search-providers", "share/mime/packages", "share/metainfo", "share/krunner/dbusplugins" }) |d| try linkExports(a, io, F, r.id, d);
    }
    const ch: fd_t = @intCast(try ok(linux.openat(F.handle, ".changed", .{ .ACCMODE = .WRONLY, .CREAT = true, .CLOEXEC = true }, 0o644)));
    defer _ = linux.close(ch);
    _ = try ok(linux.futimens(ch, null));
}

pub fn undeploy(io: Io, fdir: []const u8, ref: []const u8) void {
    const r = Ref.parse(ref) catch return;
    var buf: [Io.Dir.max_path_bytes]u8 = undefined;
    const F = Io.Dir.cwd().openDir(io, fdir, .{}) catch return;
    defer F.close(io);
    F.deleteFile(io, std.fmt.bufPrint(&buf, "repo/refs/heads/deploy/{s}", .{ref}) catch return) catch {};
    if (!eql(u8, r.kind, "app")) {
        F.deleteTree(io, ref) catch {};
        F.deleteDir(io, std.fs.path.dirname(ref).?) catch {};
        F.deleteDir(io, std.fs.path.dirname(std.fs.path.dirname(ref).?).?) catch {};
        return;
    }
    F.deleteTree(io, std.fmt.bufPrint(&buf, "app/{s}", .{r.id}) catch return) catch {};
    const ex = F.openDir(io, "exports", .{ .iterate = true }) catch return;
    defer ex.close(io);
    var w = ex.walk(std.heap.smp_allocator) catch return;
    defer w.deinit();
    const mark = std.fmt.bufPrint(&buf, "/app/{s}/", .{r.id}) catch return;
    while (w.next(io) catch null) |e| {
        if (e.kind != .sym_link) continue;
        var t: [Io.Dir.max_path_bytes]u8 = undefined;
        const n = e.dir.readLink(io, e.basename, &t) catch continue;
        if (std.mem.indexOf(u8, t[0..n], mark) != null) e.dir.deleteFile(io, e.basename) catch {};
    }
}

pub fn triggers(io: Io, gpa: Allocator, fdir: []const u8, tdir: []const u8) !void {
    _ = linux.syscall1(.umask, 0o022);
    var dir = Io.Dir.cwd().openDir(io, tdir, .{ .iterate = true }) catch return;
    defer dir.close(io);
    var kids: std.ArrayList(std.process.Child) = .empty;
    defer kids.deinit(gpa);
    var paths: std.ArrayList([]u8) = .empty;
    defer {
        for (paths.items) |p| gpa.free(p);
        paths.deinit(gpa);
    }
    var it = dir.iterate();
    while (try it.next(io)) |e| {
        if (!endsWith(u8, e.name, ".trigger")) continue;
        try paths.append(gpa, try std.fs.path.join(gpa, &.{ tdir, e.name }));
        const k = std.process.spawn(io, .{ .argv = &.{ "bwrap", "--unshare-ipc", "--unshare-net", "--unshare-pid", "--ro-bind", "/", "/", "--proc", "/proc", "--dev", "/dev", "--bind", fdir, fdir, "--", paths.getLast(), fdir }, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch continue;
        try kids.append(gpa, k);
    }
    for (kids.items) |*k| _ = k.wait(io) catch {};
}

const Co = struct {
    io: Io,
    gpa: Allocator,
    objs: fd_t,
    root: fd_t,
    group: Io.Group = .init,
    size: std.atomic.Value(u64) = .init(0),
    err: std.atomic.Value(@Int(.unsigned, @bitSizeOf(anyerror))) = .init(0),
    mu: Io.Mutex = .init,
    modes: std.AutoHashMapUnmanaged([32]u8, u32) = .empty,

    fn tree(c: *Co, path: [:0]u8, t: [32]u8, m: [32]u8, sel: []const []const u8) void {
        defer c.gpa.free(path);
        defer c.gpa.free(sel);
        c.dir(path, t, m, sel) catch |e| {
            _ = c.err.cmpxchgStrong(0, @intFromError(e), .monotonic, .monotonic);
        };
    }

    fn dir(c: *Co, path: [:0]const u8, t: [32]u8, m: [32]u8, sel: []const []const u8) !void {
        const fd: fd_t = @intCast(try ok(linux.openat(c.root, path, .{ .DIRECTORY = true, .CLOEXEC = true }, 0)));
        defer _ = linux.close(fd);
        var b: [80]u8 = undefined;
        const data = try (Io.Dir{ .handle = c.objs }).readFileAlloc(c.io, obj(&b, &t, "dirtree"), c.gpa, .limited(64 << 20));
        defer c.gpa.free(data);
        const v: gv.Value = .{ .type = "(a(say)a(sayay))", .data = data };
        const files = try v.child(0);
        for (0..try files.len()) |i| {
            const e = try files.child(i);
            const n = try name(try e.child(0));
            if (sel.len == 0 or for (sel) |s| {
                if (eql(u8, s, n)) break true;
            } else false) try c.file(fd, n, try sum(try e.child(1)));
        }
        const dirs = try v.child(1);
        for (0..try dirs.len()) |i| {
            const e = try dirs.child(i);
            const n = try name(try e.child(0));
            var sub: std.ArrayList([]const u8) = .empty;
            defer sub.deinit(c.gpa);
            var all = sel.len == 0;
            for (sel) |s| if (startsWith(u8, s, n) and (s.len == n.len or s[n.len] == '/')) {
                if (s.len == n.len) all = true else try sub.append(c.gpa, s[n.len + 1 ..]);
            };
            if (all) sub.clearRetainingCapacity() else if (sub.items.len == 0) continue;
            _ = try ok(linux.mkdirat(fd, n, 0o700));
            c.group.async(c.io, tree, .{ c, try std.fmt.allocPrintSentinel(c.gpa, "{s}/{s}", .{ path, n }, 0), try sum(try e.child(1)), try sum(try e.child(2)), try c.gpa.dupe([]const u8, sub.items) });
        }
        _ = try ok(linux.fchmod(fd, try c.mode(m)));
        _ = try ok(linux.futimens(fd, &.{ linux.UTIME.OMIT, .{ .sec = 0, .nsec = 0 } }));
    }

    fn file(c: *Co, fd: fd_t, n: [:0]const u8, s: [32]u8) !void {
        var b: [80]u8 = undefined;
        const p = obj(&b, &s, "file");
        var st: linux.Statx = undefined;
        _ = try ok(linux.statx(c.objs, p, linux.AT.SYMLINK_NOFOLLOW, .{ .TYPE = true, .MODE = true, .SIZE = true }, &st));
        if (st.mode & linux.S.IFMT == linux.S.IFLNK) {
            var t: [4097]u8 = undefined;
            const len = try ok(linux.readlinkat(c.objs, p, &t, 4096));
            t[len] = 0;
            _ = try ok(linux.symlinkat(t[0..len :0], fd, n));
        } else if (st.size == 0) {
            try create(fd, n, "", st.mode & 0o7777);
        } else {
            _ = try ok(linux.linkat(c.objs, p, fd, n, 0));
            _ = c.size.fetchAdd(std.mem.alignForward(u64, st.size, 512), .monotonic);
        }
    }

    fn mode(c: *Co, m: [32]u8) !u32 {
        c.mu.lockUncancelable(c.io);
        const hit = c.modes.get(m);
        c.mu.unlock(c.io);
        if (hit) |x| return x;
        var b: [80]u8 = undefined;
        var buf: [4096]u8 = undefined;
        const data = try (Io.Dir{ .handle = c.objs }).readFile(c.io, obj(&b, &m, "dirmeta"), &buf);
        const x = @byteSwap(try (try (gv.Value{ .type = "(uuua(ayay))", .data = data }).child(2)).get(u32)) & 0o7777;
        c.mu.lockUncancelable(c.io);
        defer c.mu.unlock(c.io);
        try c.modes.put(c.gpa, m, x);
        return x;
    }
};

fn ok(rc: usize) !usize {
    return switch (linux.errno(rc)) {
        .SUCCESS => rc,
        .EXIST => error.PathAlreadyExists,
        .NOENT => error.FileNotFound,
        .NOTDIR => error.NotDir,
        .ACCES, .PERM => error.AccessDenied,
        .NOSPC, .DQUOT => error.NoSpaceLeft,
        else => error.Unexpected,
    };
}

fn create(dfd: fd_t, path: [*:0]const u8, data: []const u8, mode: u32) !void {
    const fd: fd_t = @intCast(try ok(linux.openat(dfd, path, .{ .ACCMODE = .WRONLY, .CREAT = true, .EXCL = true, .CLOEXEC = true }, mode)));
    defer _ = linux.close(fd);
    var i: usize = 0;
    while (i < data.len) i += try ok(linux.write(fd, data[i..].ptr, data.len - i));
}

fn exists(io: Io, d: Io.Dir, p: []const u8) bool {
    return if (d.access(io, p, .{})) |_| true else |_| false;
}

fn rand(io: Io) [6]u8 {
    const set = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    var r: [6]u8 = undefined;
    io.random(&r);
    for (&r) |*x| x.* = set[x.* % set.len];
    return r;
}

fn obj(b: *[80]u8, s: *const [32]u8, ext: []const u8) [:0]const u8 {
    const x = std.fmt.bytesToHex(s.*, .lower);
    return std.fmt.bufPrintSentinel(b, "{s}/{s}.{s}", .{ x[0..2], x[2..], ext }, 0) catch unreachable;
}

fn valid(n: []const u8) ![]const u8 {
    if (n.len == 0 or eql(u8, n, ".") or eql(u8, n, "..") or std.mem.indexOfAny(u8, n, "/\x00") != null) return error.BadName;
    return n;
}

fn name(v: gv.Value) ![:0]const u8 {
    const s = try valid(try v.get([]const u8));
    return v.data[0..s.len :0];
}

fn sum(v: gv.Value) ![32]u8 {
    const d = try v.get([]const u8);
    if (d.len != 32) return error.BadObject;
    return d[0..32].*;
}

fn gunzip(a: Allocator, z: []const u8) ![]u8 {
    var in: Io.Reader = .fixed(z);
    var buf: [std.compress.flate.max_window_len]u8 = undefined;
    var d: std.compress.flate.Decompress = .init(&in, .gzip, &buf);
    return d.reader.allocRemaining(a, .limited(64 << 20));
}

fn tags(a: Allocator, meta: Kf) ![]const u8 {
    var o: std.ArrayList(u8) = .empty;
    var it = std.mem.tokenizeScalar(u8, try unescape(a, meta.get("Application", "tags") orelse ""), ';');
    while (it.next()) |t| try o.print(a, "{s};", .{t});
    return o.items;
}

fn info(a: Allocator, r: Ref, meta: Kf, cmeta: gv.Value, ts: u64, appxml: ?[]const u8) !Dict {
    var d: Dict = .empty;
    try d.put(a, "deploy-version", try gv.encode(a, "i", @as(i32, 4)));
    try d.put(a, "timestamp", try gv.encode(a, "t", ts));
    if (eql(u8, r.kind, "app")) if (meta.get("Application", "runtime")) |v| try d.put(a, "runtime", try gv.encode(a, "s", try unescape(a, v)));
    if (meta.get("ExtensionOf", "ref")) |v| try d.put(a, "extension-of", try gv.encode(a, "s", try unescape(a, v)));
    for ([_][2][]const u8{ .{ "ostree.endoflife", "eol" }, .{ "ostree.endoflife-rebase", "eolr" } }) |k| if (try cmeta.lookup(k[0])) |v| if (eql(u8, v.type, "s")) try d.put(a, k[1], v);
    if (appxml) |x| appdata(a, x, r.id, &d) catch {};
    return d;
}

fn encodeDeploy(a: Allocator, origin: []const u8, hex: []const u8, subpaths: []const []const u8, size: u64, d: Dict) !gv.Value {
    const E = struct { []const u8, gv.Value };
    const es = try a.alloc(E, d.count());
    for (d.keys(), d.values(), es) |k, v, *e| e.* = .{ k, v };
    return gv.encode(a, "(ssasta{sv})", .{ origin, hex, subpaths, @byteSwap(size), es });
}

const Act = enum { keep, desktop, dbus, mime, ini };

fn action(dir: []const u8, n: []const u8) ?Act {
    const is = struct {
        fn f(x: []const u8, ext: []const u8, act: Act) ?Act {
            return if (endsWith(u8, x, ext)) act else null;
        }
    }.f;
    if (eql(u8, dir, "share/applications") or eql(u8, dir, "share/krunner/dbusplugins")) return is(n, ".desktop", .desktop);
    if (eql(u8, dir, "share/icons") or startsWith(u8, dir, "share/icons/")) return is(n, ".png", .keep) orelse is(n, ".svg", .keep) orelse is(n, ".svgz", .keep) orelse is(n, ".ico", .keep);
    if (eql(u8, dir, "share/metainfo") or eql(u8, dir, "share/appdata")) return is(n, ".xml", .keep);
    if (eql(u8, dir, "share/mime/packages")) return is(n, ".xml", .mime);
    if (eql(u8, dir, "share/dbus-1/services")) return is(n, ".service", .dbus);
    if (eql(u8, dir, "share/gnome-shell/search-providers")) return is(n, ".ini", .ini);
    return null;
}

fn exportTree(a: Allocator, io: Io, dir: Io.Dir, rel: []const u8, r: Ref, tg: []const u8) !void {
    var ents: std.ArrayList(struct { [:0]const u8, Io.File.Kind }) = .empty;
    var it = dir.iterate();
    while (try it.next(io)) |e| try ents.append(a, .{ try a.dupeSentinel(u8, e.name, 0), e.kind });
    for (ents.items) |e| {
        const n = e[0];
        if (e[1] == .directory) {
            const sub = if (rel.len == 0) n else try std.fmt.allocPrint(a, "{s}/{s}", .{ rel, n });
            if (eql(u8, sub, "bin")) continue;
            const d = try dir.openDir(io, n, .{ .iterate = true });
            defer d.close(io);
            try exportTree(a, io, d, sub, r, tg);
            continue;
        }
        const k = (if (e[1] == .file) action(rel, n) else null) orelse {
            _ = try ok(linux.unlinkat(dir.handle, n, 0));
            continue;
        };
        if (!startsWith(u8, n, r.id) or n.len == r.id.len or (n[r.id.len] != '.' and n[r.id.len] != '-')) return error.NonPrefixedExport;
        if (k == .keep) continue;
        const text = try dir.readFileAlloc(io, n, a, .limited(16 << 20));
        const out = switch (k) {
            .desktop => try desktop(a, text, r, tg),
            .dbus => try dbus(a, text, r, n[0 .. n.len - ".service".len]),
            .mime => try mime(a, text),
            .ini => try searchProvider(a, text),
            .keep => unreachable,
        };
        _ = try ok(linux.unlinkat(dir.handle, n, 0));
        try create(dir.handle, n, out, 0o755);
    }
}

fn linkExports(a: Allocator, io: Io, F: Io.Dir, id: []const u8, rel: []const u8) !void {
    const src = F.openDir(io, try std.fmt.allocPrint(a, "app/{s}/current/active/export/{s}", .{ id, rel }), .{ .iterate = true }) catch return;
    defer src.close(io);
    const dst = try std.fmt.allocPrint(a, "exports/{s}", .{rel});
    try F.createDirPath(io, dst);
    var it = src.iterate();
    while (try it.next(io)) |e| {
        const sub = try std.fmt.allocPrint(a, "{s}/{s}", .{ rel, e.name });
        if (e.kind == .directory) {
            try linkExports(a, io, F, id, sub);
            continue;
        }
        var t: std.ArrayList(u8) = .empty;
        for (0..std.mem.count(u8, sub, "/") + 1) |_| try t.appendSlice(a, "../");
        try t.print(a, "app/{s}/current/active/export/{s}\x00", .{ id, sub });
        const tmp = try std.fmt.allocPrintSentinel(a, "{s}/.export-symlink-{s}", .{ dst, &rand(io) }, 0);
        _ = try ok(linux.symlinkat(t.items[0 .. t.items.len - 1 :0], F.handle, tmp));
        _ = try ok(linux.renameat(F.handle, tmp, F.handle, try std.fmt.allocPrintSentinel(a, "exports/{s}", .{sub}, 0)));
    }
}

pub const Kf = struct {
    groups: std.ArrayList(Group) = .empty,

    pub const Group = struct {
        name: []const u8,
        keys: std.ArrayList([2][]const u8) = .empty,

        fn idx(g: *const Group, key: []const u8) ?usize {
            var i = g.keys.items.len;
            while (i > 0) {
                i -= 1;
                if (eql(u8, g.keys.items[i][0], key)) return i;
            }
            return null;
        }

        pub fn get(g: *const Group, key: []const u8) ?[]const u8 {
            return g.keys.items[g.idx(key) orelse return null][1];
        }

        fn set(g: *Group, a: Allocator, key: []const u8, v: []const u8) !void {
            if (g.idx(key)) |i| g.keys.items[i][1] = v else try g.keys.append(a, .{ key, v });
        }

        fn remove(g: *Group, key: []const u8) void {
            if (g.idx(key)) |i| _ = g.keys.orderedRemove(i);
        }
    };

    pub fn parse(a: Allocator, text: []const u8) !Kf {
        var kf: Kf = .{};
        var cur: ?usize = null;
        var it = std.mem.splitScalar(u8, text, '\n');
        while (it.next()) |raw| {
            const l = std.mem.trimStart(u8, if (endsWith(u8, raw, "\r")) raw[0 .. raw.len - 1] else raw, " \t\x0b\x0c\r");
            if (l.len == 0 or l[0] == '#') continue;
            if (l[0] == '[') {
                if (!endsWith(u8, l, "]")) return error.BadKeyFile;
                cur = kf.find(l[1 .. l.len - 1]) orelse blk: {
                    try kf.groups.append(a, .{ .name = l[1 .. l.len - 1] });
                    break :blk kf.groups.items.len - 1;
                };
                continue;
            }
            const eq = std.mem.indexOfScalar(u8, l, '=') orelse return error.BadKeyFile;
            try kf.groups.items[cur orelse return error.BadKeyFile].keys.append(a, .{ std.mem.trim(u8, l[0..eq], " \t"), std.mem.trimStart(u8, l[eq + 1 ..], " \t") });
        }
        return kf;
    }

    pub fn find(kf: *const Kf, n: []const u8) ?usize {
        for (kf.groups.items, 0..) |g, i| if (eql(u8, g.name, n)) return i;
        return null;
    }

    pub fn get(kf: *const Kf, group: []const u8, key: []const u8) ?[]const u8 {
        return kf.groups.items[kf.find(group) orelse return null].get(key);
    }

    fn write(kf: *const Kf, a: Allocator) ![]u8 {
        var o: std.ArrayList(u8) = .empty;
        for (kf.groups.items, 0..) |g, i| {
            try o.print(a, "{s}[{s}]\n", .{ if (i > 0) "\n" else "", g.name });
            for (g.keys.items) |kv| try o.print(a, "{s}={s}\n", .{ kv[0], kv[1] });
        }
        return o.items;
    }
};

fn unescape(a: Allocator, s: []const u8) ![]const u8 {
    if (std.mem.indexOfScalar(u8, s, '\\') == null) return s;
    var o: std.ArrayList(u8) = .empty;
    var i: usize = 0;
    while (i < s.len) : (i += 1) {
        if (s[i] != '\\' or i + 1 == s.len) {
            try o.append(a, s[i]);
            continue;
        }
        i += 1;
        try o.append(a, switch (s[i]) {
            's' => ' ',
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '\\' => '\\',
            else => |c| blk: {
                try o.append(a, '\\');
                break :blk c;
            },
        });
    }
    return o.items;
}

fn escape(a: Allocator, s: []const u8) ![]const u8 {
    var o: std.ArrayList(u8) = .empty;
    for (s, 0..) |c, i| try o.appendSlice(a, switch (c) {
        ' ' => if (i == 0) "\\s" else " ",
        '\n' => "\\n",
        '\t' => "\\t",
        '\r' => "\\r",
        '\\' => "\\\\",
        else => &.{c},
    });
    return o.items;
}

fn shellSplit(a: Allocator, s: []const u8) ![]const []const u8 {
    var out: std.ArrayList([]const u8) = .empty;
    var w: std.ArrayList(u8) = .empty;
    var in = false;
    var i: usize = 0;
    while (i < s.len) : (i += 1) {
        const c = s[i];
        if (c == ' ' or c == '\t' or c == '\n') {
            if (in) try out.append(a, try w.toOwnedSlice(a));
            in = false;
            continue;
        }
        if (!in and c == '#') {
            i = std.mem.indexOfScalarPos(u8, s, i, '\n') orelse s.len;
            continue;
        }
        in = true;
        switch (c) {
            '\'' => {
                const e = std.mem.indexOfScalarPos(u8, s, i + 1, '\'') orelse return error.BadExec;
                try w.appendSlice(a, s[i + 1 .. e]);
                i = e;
            },
            '"' => while (true) {
                i += 1;
                if (i >= s.len) return error.BadExec;
                if (s[i] == '"') break;
                if (s[i] == '\\' and i + 1 < s.len and std.mem.indexOfScalar(u8, "$`\"\\\n", s[i + 1]) != null) {
                    i += 1;
                    if (s[i] != '\n') try w.append(a, s[i]);
                } else try w.append(a, s[i]);
            },
            '\\' => {
                i += 1;
                if (i >= s.len) return error.BadExec;
                if (s[i] != '\n') try w.append(a, s[i]);
            },
            else => try w.append(a, c),
        }
    }
    if (in) try out.append(a, try w.toOwnedSlice(a));
    return out.items;
}

fn quote(a: Allocator, s: []const u8) ![]const u8 {
    for (s) |c| {
        if (!std.ascii.isAlphanumeric(c) and std.mem.indexOfScalar(u8, "-_./:=@%", c) == null) break;
    } else if (s.len > 0) return s;
    var o: std.ArrayList(u8) = .empty;
    try o.append(a, '\'');
    for (s) |c| try o.appendSlice(a, if (c == '\'') "'\\''" else &.{c});
    try o.append(a, '\'');
    return o.items;
}

fn exec(a: Allocator, raw: ?[]const u8, r: Ref) ![]const u8 {
    var o: std.ArrayList(u8) = .empty;
    try o.print(a, "/usr/bin/flatpak run --branch={s} --arch={s}", .{ r.branch, r.arch });
    const argv = try shellSplit(a, try unescape(a, raw orelse ""));
    if (argv.len == 0) {
        try o.print(a, " {s}", .{r.id});
        return escape(a, o.items);
    }
    const fields = [_][]const u8{ "%f", "%F", "%u", "%U" };
    var fwd = false;
    for (argv) |x| {
        if (std.mem.indexOf(u8, x, "@@") != null) return error.BadExec;
        for (fields) |f| fwd = fwd or (x.ptr != argv[0].ptr and eql(u8, x, f));
    }
    try o.print(a, " --command={s}{s} {s}", .{ try quote(a, argv[0]), if (fwd) " --file-forwarding" else "", r.id });
    for (argv[1..]) |x| {
        if (eql(u8, x, "%f") or eql(u8, x, "%F")) try o.print(a, " @@ {s} @@", .{x}) else if (eql(u8, x, "%u") or eql(u8, x, "%U")) try o.print(a, " @@u {s} @@", .{x}) else try o.print(a, " {s}", .{try quote(a, x)});
    }
    return escape(a, o.items);
}

fn desktop(a: Allocator, text: []const u8, r: Ref, tg: []const u8) ![]u8 {
    var kf = try Kf.parse(a, text);
    for (kf.groups.items) |*g| {
        g.remove("TryExec");
        if (eql(u8, g.name, "Desktop Entry")) {
            if (tg.len > 0) try g.set(a, "X-Flatpak-Tags", tg);
            try g.set(a, "X-Flatpak", r.id);
        }
        try g.set(a, "Exec", try exec(a, g.get("Exec"), r));
    }
    return kf.write(a);
}

fn dbus(a: Allocator, text: []const u8, r: Ref, base: []const u8) ![]u8 {
    var kf = try Kf.parse(a, text);
    const g = &kf.groups.items[kf.find("D-BUS Service") orelse return error.BadDbusService];
    if (!eql(u8, try unescape(a, g.get("Name") orelse ""), base)) return error.BadDbusService;
    try g.set(a, "Exec", try exec(a, g.get("Exec"), r));
    return kf.write(a);
}

fn searchProvider(a: Allocator, text: []const u8) ![]u8 {
    var kf = try Kf.parse(a, text);
    const i = kf.find("Shell Search Provider") orelse blk: {
        try kf.groups.append(a, .{ .name = "Shell Search Provider" });
        break :blk kf.groups.items.len - 1;
    };
    try kf.groups.items[i].set(a, "DefaultDisabled", "true");
    return kf.write(a);
}

const Xml = struct {
    s: []const u8,
    i: usize = 0,

    const Tok = union(enum) { raw: []const u8, cdata: []const u8, text: []const u8, open: Open, close: []const u8 };
    const Open = struct { name: []const u8, attrs: []const u8, empty: bool };

    fn next(x: *Xml) !?Tok {
        const s = x.s;
        const i = x.i;
        if (i >= s.len) return null;
        if (s[i] != '<') {
            x.i = std.mem.indexOfScalarPos(u8, s, i, '<') orelse s.len;
            return .{ .text = s[i..x.i] };
        }
        for ([_][2][]const u8{ .{ "<!--", "-->" }, .{ "<![CDATA[", "]]>" }, .{ "<?", "?>" }, .{ "<!", ">" } }, 0..) |p, k| {
            if (!startsWith(u8, s[i..], p[0])) continue;
            x.i = (std.mem.indexOfPos(u8, s, i + p[0].len, p[1]) orelse return error.BadXml) + p[1].len;
            return if (k == 1) .{ .cdata = s[i + 9 .. x.i - 3] } else .{ .raw = s[i..x.i] };
        }
        var j = i + 1;
        while (j < s.len and s[j] != '>') : (j += 1) {
            if (s[j] == '"' or s[j] == '\'') j = std.mem.indexOfScalarPos(u8, s, j + 1, s[j]) orelse return error.BadXml;
        }
        if (j >= s.len) return error.BadXml;
        x.i = j + 1;
        if (s[i + 1] == '/') return .{ .close = std.mem.trim(u8, s[i + 2 .. j], " \t\r\n") };
        const empty = s[j - 1] == '/';
        const body = s[i + 1 .. if (empty) j - 1 else j];
        const ne = std.mem.indexOfAny(u8, body, " \t\r\n") orelse body.len;
        if (ne == 0) return error.BadXml;
        return .{ .open = .{ .name = body[0..ne], .attrs = body[ne..], .empty = empty } };
    }

    fn attrs(a: Allocator, raw: []const u8) ![]const [2][]const u8 {
        var o: std.ArrayList([2][]const u8) = .empty;
        var i: usize = 0;
        const ws = " \t\r\n";
        while (true) {
            while (i < raw.len and std.mem.indexOfScalar(u8, ws, raw[i]) != null) i += 1;
            if (i >= raw.len) return o.items;
            const eq = std.mem.indexOfScalarPos(u8, raw, i, '=') orelse return error.BadXml;
            const k = std.mem.trim(u8, raw[i..eq], ws);
            i = eq + 1;
            while (i < raw.len and std.mem.indexOfScalar(u8, ws, raw[i]) != null) i += 1;
            if (i >= raw.len or (raw[i] != '"' and raw[i] != '\'')) return error.BadXml;
            const e = std.mem.indexOfScalarPos(u8, raw, i + 1, raw[i]) orelse return error.BadXml;
            try o.append(a, .{ k, try decode(a, raw[i + 1 .. e]) });
            i = e + 1;
        }
    }

    fn attr(as: []const [2][]const u8, k: []const u8) ?[]const u8 {
        for (as) |kv| if (eql(u8, kv[0], k)) return kv[1];
        return null;
    }
};

fn decode(a: Allocator, s: []const u8) ![]const u8 {
    if (std.mem.indexOfScalar(u8, s, '&') == null) return s;
    var o: std.ArrayList(u8) = .empty;
    var i: usize = 0;
    while (i < s.len) : (i += 1) {
        if (s[i] != '&') {
            try o.append(a, s[i]);
            continue;
        }
        const e = std.mem.indexOfScalarPos(u8, s, i, ';') orelse return error.BadXml;
        const n = s[i + 1 .. e];
        i = e;
        for ([_][2][]const u8{ .{ "amp", "&" }, .{ "lt", "<" }, .{ "gt", ">" }, .{ "quot", "\"" }, .{ "apos", "'" } }) |kv| {
            if (eql(u8, n, kv[0])) break try o.appendSlice(a, kv[1]);
        } else {
            if (n.len < 2 or n[0] != '#') return error.BadXml;
            const cp = if (n[1] == 'x') std.fmt.parseInt(u21, n[2..], 16) else std.fmt.parseInt(u21, n[1..], 10);
            var buf: [4]u8 = undefined;
            try o.appendSlice(a, buf[0 .. std.unicode.utf8Encode(cp catch return error.BadXml, &buf) catch return error.BadXml]);
        }
    }
    return o.items;
}

fn xmlEscape(a: Allocator, s: []const u8, attr: bool) ![]const u8 {
    var o: std.ArrayList(u8) = .empty;
    for (s) |c| try o.appendSlice(a, switch (c) {
        '&' => "&amp;",
        '<' => "&lt;",
        '>' => "&gt;",
        '"' => if (attr) "&quot;" else "\"",
        '\n' => if (attr) "&#10;" else "\n",
        '\t' => if (attr) "&#9;" else "\t",
        '\r' => if (attr) "&#13;" else "\r",
        else => &.{c},
    });
    return o.items;
}

fn mime(a: Allocator, text: []const u8) ![]u8 {
    var o: std.ArrayList(u8) = .empty;
    if (!startsWith(u8, text, "<?xml")) try o.appendSlice(a, "<?xml version=\"1.0\"?>\n");
    var x: Xml = .{ .s = text };
    var depth: usize = 0;
    var skip: usize = 0;
    var open = false;
    var root = false;
    while (try x.next()) |t| {
        if (skip > 0) {
            switch (t) {
                .open => |e| depth += @intFromBool(!e.empty),
                .close => {
                    depth -= 1;
                    if (depth < skip) skip = 0;
                },
                else => {},
            }
            continue;
        }
        if (open and t != .close) try o.append(a, '>');
        switch (t) {
            .open => |e| {
                if (depth == 0) {
                    if (root or !eql(u8, e.name, "mime-info")) return error.BadXml;
                    root = true;
                }
                if (eql(u8, e.name, "magic")) {
                    open = false;
                    if (!e.empty) {
                        depth += 1;
                        skip = depth;
                    }
                    continue;
                }
                try o.print(a, "<{s}", .{e.name});
                const glob = eql(u8, e.name, "glob");
                var weight = false;
                for (try Xml.attrs(a, e.attrs)) |kv| {
                    const w = glob and eql(u8, kv[0], "weight");
                    weight = weight or w;
                    try o.print(a, " {s}=\"{s}\"", .{ kv[0], if (w) "5" else try xmlEscape(a, kv[1], true) });
                }
                if (glob and !weight) try o.appendSlice(a, " weight=\"5\"");
                if (e.empty) try o.appendSlice(a, "/>") else depth += 1;
                open = !e.empty;
            },
            .close => |n| {
                if (depth == 0) return error.BadXml;
                depth -= 1;
                if (open) try o.appendSlice(a, "/>") else try o.print(a, "</{s}>", .{n});
                open = false;
            },
            .text => |s| {
                open = false;
                try o.appendSlice(a, try xmlEscape(a, try decode(a, s), false));
            },
            .cdata => |s| {
                open = false;
                try o.print(a, "<![CDATA[{s}]]>", .{s});
            },
            .raw => |s| {
                open = false;
                try o.appendSlice(a, s);
            },
        }
    }
    if (!root or depth != 0) return error.BadXml;
    return o.items;
}

fn appdata(a: Allocator, xml: []const u8, id: []const u8, d: *Dict) !void {
    var x: Xml = .{ .s = xml };
    var depth: usize = 0;
    var comp: ?usize = null;
    var keys: Dict = .empty;
    var child: []const u8 = "";
    var lang: ?[]const u8 = null;
    var text: std.ArrayList(u8) = .empty;
    var cid: []const u8 = "";
    var bad = false;
    var best: ?i64 = null;
    var version: ?[]const u8 = null;
    var rtype: []const u8 = "";
    var aid: ?[]const u8 = null;
    var rattrs: std.ArrayList([2][]const u8) = .empty;
    var shut = false;
    while (if (shut) @as(?Xml.Tok, .{ .close = "" }) else try x.next()) |t| switch (t) {
        .open => |e| {
            const as = try Xml.attrs(a, e.attrs);
            if (comp == null) {
                if (eql(u8, e.name, "component")) {
                    comp = depth + 1;
                    keys = .empty;
                    cid = "";
                    bad = false;
                    best = null;
                    version = null;
                }
            } else if (depth == comp.?) {
                child = e.name;
                lang = Xml.attr(as, "xml:lang");
                text.clearRetainingCapacity();
                if (eql(u8, child, "content_rating")) {
                    rtype = Xml.attr(as, "type") orelse "";
                    bad = bad or rtype.len == 0;
                    rattrs = .empty;
                }
            } else if (depth == comp.? + 1) {
                if (eql(u8, child, "releases") and eql(u8, e.name, "release")) {
                    const ts = if (Xml.attr(as, "timestamp")) |s| std.fmt.parseInt(i64, s, 10) catch null else if (Xml.attr(as, "date")) |s| date(s) else null;
                    if (ts) |v| if (best == null or v > best.?) {
                        best = v;
                        version = Xml.attr(as, "version");
                    };
                }
                aid = if (eql(u8, child, "content_rating") and eql(u8, e.name, "content_attribute")) Xml.attr(as, "id") else null;
                text.clearRetainingCapacity();
            }
            depth += 1;
            shut = e.empty;
        },
        .text, .cdata => |s| if (comp) |c| if (depth == c + 1 or (depth == c + 2 and aid != null)) try text.appendSlice(a, if (t == .text) try decode(a, s) else s),
        .close => {
            shut = false;
            if (depth == 0) return error.BadXml;
            depth -= 1;
            const c = comp orelse continue;
            if (depth == c + 1) {
                if (aid) |i| try rattrs.append(a, .{ i, try a.dupe(u8, text.items) });
                aid = null;
            } else if (depth == c) {
                const v = try a.dupe(u8, text.items);
                const at = if (lang) |l| try std.fmt.allocPrint(a, "@{s}", .{l}) else "";
                if (eql(u8, child, "id")) cid = v;
                if (eql(u8, child, "name")) try keys.put(a, try std.fmt.allocPrint(a, "appdata-name{s}", .{at}), try gv.encode(a, "s", v));
                if (eql(u8, child, "summary")) try keys.put(a, try std.fmt.allocPrint(a, "appdata-summary{s}", .{at}), try gv.encode(a, "s", v));
                if (eql(u8, child, "project_license")) try keys.put(a, "appdata-license", try gv.encode(a, "s", v));
                if (eql(u8, child, "content_rating")) try keys.put(a, "appdata-content-rating", try gv.encode(a, "(sa{ss})", .{ rtype, rattrs.items }));
                child = "";
            } else if (depth + 1 == c) {
                comp = null;
                if (!(eql(u8, cid, id) or (startsWith(u8, cid, id) and eql(u8, cid[id.len..], ".desktop")))) continue;
                if (bad) return;
                if (version) |v| try keys.put(a, "appdata-version", try gv.encode(a, "s", v));
                for (keys.keys(), keys.values()) |k, v| try d.put(a, k, v);
                return;
            }
        },
        .raw => {},
    };
}

fn date(s: []const u8) ?i64 {
    if (s.len < 10 or s[4] != '-' or s[7] != '-') return null;
    const n = struct {
        fn f(x: []const u8) ?i64 {
            return std.fmt.parseInt(i64, x, 10) catch null;
        }
    }.f;
    var y = n(s[0..4]) orelse return null;
    const m = n(s[5..7]) orelse return null;
    const dd = n(s[8..10]) orelse return null;
    if (m <= 2) y -= 1;
    const era = @divFloor(y, 400);
    const yoe = y - era * 400;
    const doy = @divFloor(153 * (if (m > 2) m - 3 else m + 9) + 2, 5) + dd - 1;
    var t = (era * 146097 + yoe * 365 + @divFloor(yoe, 4) - @divFloor(yoe, 100) + doy - 719468) * 86400;
    if (s.len >= 19 and s[10] == 'T') t += (n(s[11..13]) orelse 0) * 3600 + (n(s[14..16]) orelse 0) * 60 + (n(s[17..19]) orelse 0);
    return t;
}

const testdata = "testdata/fpdeploy/";

test "export rewrites match flatpak" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const cases = .{
        .{ "org.malta.Hello.desktop", "org.malta.Hello", "" },
        .{ "org.malta.Hello.Extra.desktop", "org.malta.Hello", "" },
        .{ "org.malta.Hello.service", "org.malta.Hello", "" },
        .{ "org.malta.Hello.xml", "org.malta.Hello", "" },
        .{ "org.x.F.desktop", "org.x.F", "" },
        .{ "org.x.F.service", "org.x.F", "" },
        .{ "org.x.Test.desktop", "org.x.Test", "foo;bar;" },
        .{ "org.x.Test.B.desktop", "org.x.Test", "foo;bar;" },
        .{ "org.x.Test.C.desktop", "org.x.Test", "foo;bar;" },
        .{ "org.x.Test.D.desktop", "org.x.Test", "foo;bar;" },
        .{ "org.x.Test.E.desktop", "org.x.Test", "foo;bar;" },
        .{ "org.x.Test.G.desktop", "org.x.Test", "foo;bar;" },
        .{ "org.x.Test.H.desktop", "org.x.Test", "foo;bar;" },
        .{ "org.x.Test.service", "org.x.Test", "" },
        .{ "org.x.Test.NoExec.service", "org.x.Test", "" },
        .{ "org.x.Test.search-provider.ini", "org.x.Test", "" },
        .{ "org.x.Test.xml", "org.x.Test", "" },
        .{ "org.x.Test.Bad.xml", "org.x.Test", "" },
    };
    inline for (cases) |c| {
        const in = @embedFile(testdata ++ c[0] ++ ".in");
        const r: Ref = .{ .kind = "app", .id = c[1], .arch = "x86_64", .branch = "stable" };
        const out = switch (action(if (endsWith(u8, c[0], ".service")) "share/dbus-1/services" else if (endsWith(u8, c[0], ".ini")) "share/gnome-shell/search-providers" else if (endsWith(u8, c[0], ".xml")) "share/mime/packages" else "share/applications", c[0]).?) {
            .desktop => try desktop(a, in, r, c[2]),
            .dbus => try dbus(a, in, r, c[0][0 .. c[0].len - 8]),
            .mime => try mime(a, in),
            .ini => try searchProvider(a, in),
            .keep => unreachable,
        };
        std.testing.expectEqualStrings(@embedFile(testdata ++ c[0] ++ ".out"), out) catch |e| {
            std.debug.print("case {s}\n", .{c[0]});
            return e;
        };
    }
    const r: Ref = .{ .kind = "app", .id = "org.x.T", .arch = "x86_64", .branch = "stable" };
    try std.testing.expectError(error.BadExec, desktop(a, "[Desktop Entry]\nExec=hello @@u x\n", r, ""));
    try std.testing.expectError(error.BadKeyFile, desktop(a, "[Desktop Entry]\nnoequals\n", r, ""));
    try std.testing.expectError(error.BadDbusService, dbus(a, "[D-BUS Service]\nName=org.x.Other\n", r, "org.x.T"));
    try std.testing.expectError(error.BadXml, mime(a, "<x/>"));
    try std.testing.expectEqual(null, action("share/icons/hicolor", "org.x.T.jpg"));
    try std.testing.expectEqual(null, action("share/applications/sub", "org.x.T.desktop"));
}

test "deploy file matches flatpak" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const cases = .{
        .{ "hello", "app/org.malta.Hello/x86_64/stable", &[_][]const u8{} },
        .{ "locale", "runtime/org.malta.Two.Locale/x86_64/stable", &[_][]const u8{ "/de", "/fr" } },
    };
    inline for (cases) |c| {
        const real: gv.Value = .{ .type = "(ssasta{sv})", .data = @embedFile(testdata ++ c[0] ++ ".deploy") };
        const rd = try real.child(4);
        const ts = try (try rd.lookup("timestamp")).?.get(u64);
        const xml = if (eql(u8, c[0], "hello")) try gunzip(a, @embedFile(testdata ++ "hello.xml.gz")) else null;
        const d = try info(a, try Ref.parse(c[1]), try Kf.parse(a, @embedFile(testdata ++ c[0] ++ ".metadata")), .{ .type = "a{sv}", .data = "" }, ts, xml);
        const mine = try encodeDeploy(a, try (try real.child(0)).get([]const u8), try (try real.child(1)).get([]const u8), c[2], @byteSwap(try (try real.child(3)).get(u64)), d);
        for (0..4) |i| try std.testing.expectEqualSlices(u8, (try real.child(i)).data, (try mine.child(i)).data);
        const md = try mine.child(4);
        try std.testing.expectEqual(try rd.len(), try md.len());
        for (0..try rd.len()) |i| {
            const e = try rd.child(i);
            const k = try (try e.child(0)).get([]const u8);
            const want = try (try e.child(1)).child(0);
            const got = (try md.lookup(k)) orelse return error.MissingKey;
            try std.testing.expectEqualStrings(want.type, got.type);
            try std.testing.expectEqualSlices(u8, want.data, got.data);
        }
    }
    try std.testing.expectEqual(@as(?i64, 1793491200), date("2026-11-01"));
}

test "empty appstream elements count like flatpak" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var d: Dict = .empty;
    try appdata(a, "<components><component><id>org.x.A</id><name>A</name><content_rating type=\"oars-1.1\"/></component></components>", "org.x.A", &d);
    const r = d.get("appdata-content-rating") orelse return error.MissingKey;
    try std.testing.expectEqualStrings("oars-1.1", try (try r.child(0)).get([]const u8));
    try std.testing.expectEqual(@as(usize, 0), try (try r.child(1)).len());
    d = .empty;
    try appdata(a, "<components><component><id>org.x.A</id><content_rating type=\"oars-1.1\"><content_attribute id=\"violence-cartoon\"/></content_rating></component></components>", "org.x.A", &d);
    const e = try (try d.get("appdata-content-rating").?.child(1)).child(0);
    try std.testing.expectEqualStrings("violence-cartoon", try (try e.child(0)).get([]const u8));
    try std.testing.expectEqualStrings("", try (try e.child(1)).get([]const u8));
}
