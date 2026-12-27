const std = @import("std");
const builtin = @import("builtin");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const Ctx = @import("../ctx.zig").Ctx;
const isFresh = @import("../ctx.zig").fresh;
const alpmdb = @import("alpmdb.zig");
const unpack = @import("unpack.zig");
const ui = @import("../ui/mod.zig");
const tui = @import("../tui/mod.zig");
const runCapture = @import("../ctx.zig").runCapture;

pub const Pkg = struct {
    Name: []const u8,
    PackageBase: []const u8 = "",
    Version: []const u8 = "",
    Description: ?[]const u8 = null,
    NumVotes: u32 = 0,
    Popularity: f64 = 0,
    OutOfDate: ?i64 = null,
    Maintainer: ?[]const u8 = null,
    URL: ?[]const u8 = null,
    Depends: []const []const u8 = &.{},
    MakeDepends: []const []const u8 = &.{},
    Provides: []const []const u8 = &.{},
};

const Resp = struct {
    resultcount: u32 = 0,
    results: []Pkg = &.{},
    type: []const u8 = "",
    @"error": ?[]const u8 = null,
};

pub fn parseResponse(arena: Allocator, body: []const u8) ![]Pkg {
    const r = std.json.parseFromSliceLeaky(Resp, arena, body, .{ .ignore_unknown_fields = true, .allocate = .alloc_always }) catch return error.BadAurResponse;
    if (r.@"error") |e| {
        ui.err("AUR: {s}", .{e});
        return error.AurError;
    }
    for (r.results) |*p| if (p.PackageBase.len == 0) {
        p.PackageBase = p.Name;
    };
    return r.results;
}

pub fn urlEncode(w: *std.ArrayList(u8), gpa: Allocator, s: []const u8) !void {
    for (s) |c| {
        if (std.ascii.isAlphanumeric(c) or c == '-' or c == '_' or c == '.' or c == '~') {
            try w.append(gpa, c);
        } else {
            try w.print(gpa, "%{X:0>2}", .{c});
        }
    }
}

pub fn infoUrl(gpa: Allocator, base: []const u8, names: []const []const u8) ![]u8 {
    var u: std.ArrayList(u8) = .empty;
    try u.print(gpa, "{s}/rpc/v5/info", .{base});
    for (names, 0..) |n, i| {
        try u.appendSlice(gpa, if (i == 0) "?arg[]=" else "&arg[]=");
        try urlEncode(&u, gpa, n);
    }
    return u.toOwnedSlice(gpa);
}

pub fn searchUrl(gpa: Allocator, base: []const u8, term: []const u8, by: []const u8) ![]u8 {
    var u: std.ArrayList(u8) = .empty;
    try u.print(gpa, "{s}/rpc/v5/search/", .{base});
    try urlEncode(&u, gpa, term);
    try u.print(gpa, "?by={s}", .{by});
    return u.toOwnedSlice(gpa);
}

pub fn curlArgv(gpa: Allocator, url: []const u8) ![]const []const u8 {
    const a = try gpa.alloc([]const u8, 7);
    a[0..7].* = .{ "curl", "-fsS", "-L", "--compressed", "-A", "malta/0.1", url };
    return a;
}

pub fn fetch(ctx: *const Ctx, url: []const u8) ![]u8 {
    const r = ctx.capture(try curlArgv(ctx.arena, url), null) catch return error.NetworkFailed;
    if (r.code != 0) {
        if (r.stderr.len > 0) ui.dim("{s}", .{std.mem.trimEnd(u8, r.stderr, "\n")});
        return error.NetworkFailed;
    }
    return r.stdout;
}

pub fn info(ctx: *const Ctx, names: []const []const u8) ![]Pkg {
    if (names.len == 0) return &.{};
    const jobs = try ctx.gpa.alloc(Body, (names.len + 99) / 100);
    defer ctx.gpa.free(jobs);
    defer for (jobs) |*j| j.arena.deinit();
    const max = 4;
    for (jobs, 0..) |*j, i| {
        if (i >= max) if (jobs[i - max].thread) |t| {
            t.join();
            jobs[i - max].thread = null;
        };
        j.* = .{ .arena = .init(ctx.gpa), .ctx = ctx.*, .names = names[i * 100 .. @min(names.len, (i + 1) * 100)] };
        j.ctx.arena = j.arena.allocator();
        j.thread = if (jobs.len > 1) std.Thread.spawn(.{}, Body.work, .{j}) catch null else null;
        if (j.thread == null) Body.work(j);
    }
    var all: std.ArrayList(Pkg) = .empty;
    for (jobs) |*j| if (j.thread) |t| t.join();
    for (jobs) |*j| if (j.err) |e| return e;
    for (jobs) |*j| try all.appendSlice(ctx.arena, try parseResponse(ctx.arena, j.body));
    return all.toOwnedSlice(ctx.arena);
}

const Body = struct {
    arena: std.heap.ArenaAllocator,
    ctx: Ctx,
    names: []const []const u8,
    body: []const u8 = &.{},
    err: ?anyerror = null,
    thread: ?std.Thread = null,

    fn work(self: *Body) void {
        const url = infoUrl(self.ctx.arena, self.ctx.aur_url, self.names) catch |e| {
            self.err = e;
            return;
        };
        self.body = fetch(&self.ctx, url) catch |e| {
            self.err = e;
            return;
        };
    }
};

pub const index_magic = "#malta-aur 2 ";

pub fn indexPath(ctx: *const Ctx) ![]const u8 {
    return ctx.path("{s}/aur.idx", .{ctx.cache_dir});
}

pub fn loadIndex(ctx: *const Ctx) ?alpmdb.Index {
    return alpmdb.openCache(ctx.io, indexPath(ctx) catch return null, index_magic, null);
}

const Meta = struct {
    Name: []const u8,
    PackageBase: []const u8 = "",
    Version: []const u8 = "",
    Description: ?[]const u8 = null,
    NumVotes: u32 = 0,
    Popularity: f64 = 0,
    OutOfDate: ?i64 = null,
};

pub fn buildIndex(io: Io, gpa: Allocator, raw: *Io.Reader, out_path: []const u8) !void {
    var arena_state = std.heap.ArenaAllocator.init(gpa);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var gz: unpack.Stream = undefined;
    try gz.init(arena, raw);
    var jr = std.json.Reader.init(arena, gz.reader);
    if (try jr.next() != .array_begin) return error.BadAurDump;
    var all: std.ArrayList(Meta) = .empty;
    while (try jr.peekNextTokenType() != .array_end) {
        try all.append(arena, try std.json.innerParse(Meta, arena, &jr, .{ .ignore_unknown_fields = true, .allocate = .alloc_always, .max_value_len = 1 << 20 }));
    }
    std.mem.sort(Meta, all.items, {}, struct {
        fn gt(_: void, a: Meta, b: Meta) bool {
            return a.Popularity > b.Popularity;
        }
    }.gt);
    var text: std.ArrayList(u8) = .empty;
    try text.print(arena, "{s}{d}\n", .{ index_magic, all.items.len });
    for (all.items) |m| {
        const extra = try std.fmt.allocPrint(arena, "(+{d} {d:.2}){s}", .{ m.NumVotes, m.Popularity, if (m.OutOfDate != null) " [out of date]" else "" });
        try alpmdb.appendLine(&text, arena, .{ .repo = "aur", .name = m.Name, .version = m.Version, .provides = extra, .file = m.PackageBase, .desc = m.Description orelse "" });
    }
    _ = try alpmdb.finish(io, arena, &text, out_path);
}

pub fn refreshIndex(ctx: *const Ctx) !void {
    const gz = try ctx.path("{s}/aur-meta.json.gz", .{ctx.cache_dir});
    const tmp = try ctx.path("{s}.{d}.part", .{ gz, std.os.linux.getpid() });
    try Io.Dir.cwd().createDirPath(ctx.io, ctx.cache_dir);
    try Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = try stampPath(ctx), .data = "" });
    Io.Dir.cwd().deleteFile(ctx.io, tmp) catch {};
    const had = if (Io.Dir.cwd().access(ctx.io, gz, .{})) true else |_| false;
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ "curl", "-fsS", "-L", "-R", "-A", "malta/0.1", "-o", tmp });
    if (had) try argv.appendSlice(ctx.arena, &.{ "-z", gz });
    try argv.append(ctx.arena, try ctx.path("{s}/packages-meta-v1.json.gz", .{ctx.aur_url}));
    const r = try ctx.capture(argv.items, null);
    if (r.code != 0) return error.NetworkFailed;
    const fresh = if (Io.Dir.cwd().access(ctx.io, tmp, .{})) true else |_| false;
    if (fresh) try Io.Dir.rename(Io.Dir.cwd(), tmp, Io.Dir.cwd(), gz, ctx.io);
    if (!fresh and loadIndex(ctx) != null) return;
    const f = try Io.Dir.cwd().openFile(ctx.io, gz, .{});
    defer f.close(ctx.io);
    var buf: [64 * 1024]u8 = undefined;
    var fr = f.reader(ctx.io, &buf);
    try buildIndex(ctx.io, ctx.gpa, &fr.interface, try indexPath(ctx));
}

fn stampPath(ctx: *const Ctx) ![]const u8 {
    return ctx.path("{s}/aur.idx.checked", .{ctx.cache_dir});
}

pub fn refreshInBackground(ctx: *const Ctx) void {
    const stamp = stampPath(ctx) catch return;
    if (isFresh(ctx.io, stamp, 3600)) return;
    Io.Dir.cwd().createDirPath(ctx.io, ctx.cache_dir) catch return;
    Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = stamp, .data = "" }) catch return;
    const exe = std.process.executablePathAlloc(ctx.io, ctx.arena) catch return;
    _ = std.process.spawn(ctx.io, .{ .argv = &.{ exe, "refresh-aur-index" }, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore, .pgid = 0 }) catch {};
}

pub const Srcinfo = struct {
    version: []const u8,
    pkgs: []Pkg,
    sources: []const []const u8 = &.{},
};

pub const Download = struct { file: []const u8, url: []const u8 };

pub fn download(source: []const u8) ?Download {
    const sep = std.mem.find(u8, source, "::");
    const url = if (sep) |i| source[i + 2 ..] else source;
    const scheme = std.mem.find(u8, url, "://") orelse return null;
    const proto = url[0..scheme];
    if (!std.mem.eql(u8, proto, "https") and !std.mem.eql(u8, proto, "http") and !std.mem.eql(u8, proto, "ftp")) return null;
    const name = if (sep) |i| source[0..i] else source;
    const file = name[if (std.mem.findScalarLast(u8, name, '/')) |i| i + 1 else 0..];
    if (file.len == 0) return null;
    return .{ .file = file, .url = url[0 .. std.mem.findScalar(u8, url, '#') orelse url.len] };
}

pub fn parseSrcinfo(arena: Allocator, text: []const u8) !Srcinfo {
    const arch_dep = "depends_" ++ @tagName(builtin.cpu.arch);
    const arch_make = "makedepends_" ++ @tagName(builtin.cpu.arch);
    const arch_src = "source_" ++ @tagName(builtin.cpu.arch);
    var sources: std.ArrayList([]const u8) = .empty;
    var base: []const u8 = "";
    var ver: [3][]const u8 = .{ "", "", "" };
    var base_deps: std.ArrayList([]const u8) = .empty;
    var make: std.ArrayList([]const u8) = .empty;
    var base_prov: std.ArrayList([]const u8) = .empty;
    var pkgs: std.ArrayList(Pkg) = .empty;
    var deps: ?std.ArrayList([]const u8) = null;
    var prov: ?std.ArrayList([]const u8) = null;
    var lines = std.mem.splitScalar(u8, text, '\n');
    while (true) {
        const raw = lines.next();
        const line = std.mem.trim(u8, raw orelse "", " \t\r");
        const eq = std.mem.find(u8, line, " =");
        const key = if (eq) |e| line[0..e] else "";
        const val = if (eq) |e| std.mem.trimStart(u8, line[e + 2 ..], " ") else "";
        if (raw == null or std.mem.eql(u8, key, "pkgname")) {
            if (pkgs.items.len > 0) {
                const last = &pkgs.items[pkgs.items.len - 1];
                last.Depends = (deps orelse base_deps).items;
                last.Provides = (prov orelse base_prov).items;
            }
            if (raw == null) break;
            try pkgs.append(arena, .{ .Name = val, .PackageBase = base, .MakeDepends = make.items });
            deps = null;
            prov = null;
            continue;
        }
        if (std.mem.eql(u8, key, "pkgbase")) base = val;
        const in_pkg = pkgs.items.len > 0;
        if (std.mem.eql(u8, key, "epoch")) ver[0] = val;
        if (std.mem.eql(u8, key, "pkgver")) ver[1] = val;
        if (std.mem.eql(u8, key, "pkgrel")) ver[2] = val;
        if (std.mem.eql(u8, key, "makedepends") or std.mem.eql(u8, key, arch_make)) try make.append(arena, val);
        if (std.mem.eql(u8, key, "source") or std.mem.eql(u8, key, arch_src)) try sources.append(arena, val);
        if (std.mem.eql(u8, key, "depends") or std.mem.eql(u8, key, arch_dep)) {
            if (!in_pkg) try base_deps.append(arena, val) else {
                if (deps == null) deps = .empty;
                if (val.len > 0) try deps.?.append(arena, val);
            }
        }
        if (std.mem.eql(u8, key, "provides")) {
            if (!in_pkg) try base_prov.append(arena, val) else {
                if (prov == null) prov = .empty;
                if (val.len > 0) try prov.?.append(arena, val);
            }
        }
    }
    if (base.len == 0 or ver[1].len == 0 or ver[2].len == 0 or pkgs.items.len == 0) return error.BadSrcinfo;
    const version = if (ver[0].len > 0)
        try std.fmt.allocPrint(arena, "{s}:{s}-{s}", .{ ver[0], ver[1], ver[2] })
    else
        try std.fmt.allocPrint(arena, "{s}-{s}", .{ ver[1], ver[2] });
    for (pkgs.items) |*p| p.Version = version;
    return .{ .version = version, .pkgs = pkgs.items, .sources = sources.items };
}

var extracted: std.StringHashMapUnmanaged(Srcinfo) = .empty;

fn mirrorUrl(ctx: *const Ctx) ?[]const u8 {
    if (ctx.env.get("MALTA_AUR_MIRROR")) |m| return if (m.len > 0) m else null;
    if (ctx.env.get("MALTA_AUR_URL") != null) return null;
    return "https://codeload.github.com/archlinux/aur/tar.gz/refs/heads/";
}

fn readSrcinfo(ctx: *const Ctx, base: []const u8) ?Srcinfo {
    const text = Io.Dir.cwd().readFileAlloc(ctx.io, ctx.path("{s}/.SRCINFO", .{buildDir(ctx, base) catch return null}) catch return null, ctx.arena, .limited(1 << 20)) catch return null;
    return parseSrcinfo(ctx.arena, text) catch null;
}

fn fromMirror(ctx: *const Ctx, want: *const std.StringArrayHashMapUnmanaged([]const u8)) !void {
    if (ctx.dry_run) return;
    const mirror = mirrorUrl(ctx) orelse return;
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ "curl", "-fsS", "-L", "--parallel", "--parallel-max", "8", "-A", "malta/0.1" });
    var fetch_list: std.ArrayList([]const u8) = .empty;
    for (want.keys(), want.values()) |base, ver| {
        if (extracted.contains(base)) continue;
        if (readSrcinfo(ctx, base)) |si| if (std.mem.eql(u8, si.version, ver)) {
            try extracted.put(ctx.arena, base, si);
            continue;
        };
        try Io.Dir.cwd().createDirPath(ctx.io, try buildDir(ctx, base));
        try argv.appendSlice(ctx.arena, &.{ "-o", try ctx.path("{s}/aur/{s}.mirror.tar.gz", .{ ctx.cache_dir, base }), try ctx.path("{s}{s}", .{ mirror, base }) });
        try fetch_list.append(ctx.arena, base);
    }
    if (fetch_list.items.len == 0) return;
    _ = ctx.capture(argv.items, null) catch return;
    for (fetch_list.items) |base| {
        const tarball = try ctx.path("{s}/aur/{s}.mirror.tar.gz", .{ ctx.cache_dir, base });
        defer Io.Dir.cwd().deleteFile(ctx.io, tarball) catch {};
        const x = ctx.capture(&.{ "tar", "-xzf", tarball, "--strip-components=1", "-C", try buildDir(ctx, base) }, null) catch continue;
        if (x.code != 0) continue;
        const si = readSrcinfo(ctx, base) orelse continue;
        if (std.mem.eql(u8, si.version, want.get(base).?)) try extracted.put(ctx.arena, base, si);
    }
}

fn fast(ctx: *const Ctx, names: []const []const u8) !?[]Pkg {
    if (ctx.dry_run or mirrorUrl(ctx) == null) return null;
    const idx = loadIndex(ctx) orelse return null;
    var want: std.StringArrayHashMapUnmanaged([]const u8) = .empty;
    for (names) |n| {
        const line = idx.get(n) orelse return null;
        if (line.file.len == 0) return null;
        try want.put(ctx.arena, line.file, line.version);
    }
    try fromMirror(ctx, &want);
    var out: std.ArrayList(Pkg) = .empty;
    for (names) |n| {
        const si = extracted.get(idx.get(n).?.file) orelse return null;
        for (si.pkgs) |p| if (std.mem.eql(u8, p.Name, n)) try out.append(ctx.arena, p);
    }
    return out.items;
}

pub fn lookup(ctx: *const Ctx, names: []const []const u8) ![]Pkg {
    if (try fast(ctx, names)) |r| if (r.len == names.len) return r;
    var prefetch: Prefetch = .{ .ctx = ctx, .names = names };
    try prefetch.start();
    const r = info(ctx, names);
    try prefetch.finish();
    return r;
}

pub const Provided = struct {
    set: std.StringHashMapUnmanaged(void) = .empty,

    pub fn addIndex(self: *Provided, gpa: Allocator, idx: alpmdb.Index) !void {
        var it = idx.lines();
        while (it.next()) |line| {
            const p = alpmdb.parseLine(line) orelse continue;
            try self.set.put(gpa, p.name, {});
            var pit = std.mem.tokenizeScalar(u8, p.provides, ' ');
            while (pit.next()) |pv| try self.set.put(gpa, pv, {});
        }
    }

    pub fn has(self: *const Provided, name: []const u8) bool {
        return self.set.contains(name);
    }
};

pub const Build = struct {
    base: []const u8,
    version: []const u8,
    names: std.ArrayList([]const u8) = .empty,
    explicit: std.ArrayList([]const u8) = .empty,
    deps: std.ArrayList([]const u8) = .empty,
};

pub const Plan = struct {
    order: []*Build,
    repo_deps: []const []const u8,
};

pub fn resolve(ctx: *const Ctx, w: anytype, targets: []const Pkg) !Plan {
    const gpa = ctx.arena;
    var installed: Provided = .{};
    try installed.addIndex(gpa, w.local);
    var repo: Provided = .{};
    try repo.addIndex(gpa, w.sync);
    var by_name: std.StringHashMapUnmanaged(Pkg) = .empty;
    var builds: std.StringArrayHashMapUnmanaged(*Build) = .empty;
    var repo_deps: std.StringArrayHashMapUnmanaged(void) = .empty;
    var queue: std.ArrayList(Pkg) = .empty;

    for (targets) |t| {
        try by_name.put(gpa, t.Name, t);
        try queue.append(gpa, t);
    }

    var first_level = true;
    while (queue.items.len > 0) {
        var wanted: std.StringArrayHashMapUnmanaged(void) = .empty;
        for (queue.items) |p| {
            const b = try getBuild(gpa, &builds, p);
            if (!contains(b.names.items, p.Name)) try b.names.append(gpa, p.Name);
            if (first_level and !contains(b.explicit.items, p.Name)) try b.explicit.append(gpa, p.Name);
            for ([_][]const []const u8{ p.Depends, p.MakeDepends }) |list| for (list) |d| {
                const dn = alpmdb.depName(d);
                if (by_name.contains(dn)) {
                    try addDepEdge(gpa, b, by_name.get(dn).?.PackageBase);
                    continue;
                }
                if (installed.has(dn)) continue;
                if (repo.has(dn)) {
                    try repo_deps.put(gpa, dn, {});
                    continue;
                }
                try wanted.put(gpa, dn, {});
            };
        }
        queue.clearRetainingCapacity();
        first_level = false;
        if (wanted.count() == 0) break;

        const found = try lookup(ctx, wanted.keys());
        for (found) |p| {
            try by_name.put(gpa, p.Name, p);
            try queue.append(gpa, p);
        }
        for (wanted.keys()) |dn| {
            if (by_name.contains(dn)) continue;
            const prov = try fetch(ctx, try searchUrl(gpa, ctx.aur_url, dn, "provides"));
            const hits = try parseResponse(gpa, prov);
            if (hits.len == 0) {
                ui.err("dependency '{s}' was not found in the repos or the AUR", .{dn});
                return error.MissingDependency;
            }
            var best = hits[0];
            for (hits) |h| if (h.NumVotes > best.NumVotes) {
                best = h;
            };
            const full = try info(ctx, &.{best.Name});
            if (full.len == 0) return error.MissingDependency;
            try by_name.put(gpa, dn, full[0]);
            if (!by_name.contains(full[0].Name)) {
                try by_name.put(gpa, full[0].Name, full[0]);
                try queue.append(gpa, full[0]);
            }
        }
    }

    var pit = by_name.iterator();
    while (pit.next()) |kv| {
        const p = kv.value_ptr.*;
        const b = builds.get(p.PackageBase) orelse continue;
        for ([_][]const []const u8{ p.Depends, p.MakeDepends }) |list| for (list) |d| {
            if (by_name.get(alpmdb.depName(d))) |dep| try addDepEdge(gpa, b, dep.PackageBase);
        };
    }

    return .{ .order = try topoSort(gpa, builds.values()), .repo_deps = repo_deps.keys() };
}

fn getBuild(gpa: Allocator, builds: *std.StringArrayHashMapUnmanaged(*Build), p: Pkg) !*Build {
    if (builds.get(p.PackageBase)) |b| return b;
    const b = try gpa.create(Build);
    b.* = .{ .base = p.PackageBase, .version = p.Version };
    try builds.put(gpa, p.PackageBase, b);
    return b;
}

fn addDepEdge(gpa: Allocator, b: *Build, base: []const u8) !void {
    if (std.mem.eql(u8, b.base, base)) return;
    if (!contains(b.deps.items, base)) try b.deps.append(gpa, base);
}

fn contains(list: []const []const u8, s: []const u8) bool {
    for (list) |x| if (std.mem.eql(u8, x, s)) return true;
    return false;
}

pub fn topoSort(gpa: Allocator, builds: []const *Build) ![]*Build {
    var out: std.ArrayList(*Build) = .empty;
    var seen: std.StringHashMapUnmanaged(void) = .empty;
    for (builds) |b| try visit(gpa, b, builds, &seen, &out);
    return out.toOwnedSlice(gpa);
}

fn visit(gpa: Allocator, b: *Build, all: []const *Build, seen: *std.StringHashMapUnmanaged(void), out: *std.ArrayList(*Build)) !void {
    if ((try seen.getOrPut(gpa, b.base)).found_existing) return;
    for (b.deps.items) |d| {
        for (all) |x| if (std.mem.eql(u8, x.base, d)) try visit(gpa, x, all, seen, out);
    }
    try out.append(gpa, b);
}

var prefetched: std.StringHashMapUnmanaged(void) = .empty;

fn snapshotArgv(ctx: *const Ctx, bases: []const []const u8) ![]const []const u8 {
    const dir = try ctx.path("{s}/aur", .{ctx.cache_dir});
    try Io.Dir.cwd().createDirPath(ctx.io, dir);
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ "curl", "-fsS", "-L", "--parallel", "--parallel-max", "8", "-A", "malta/0.1" });
    for (bases) |b| {
        const tarball = try ctx.path("{s}/{s}.tar.gz", .{ dir, b });
        Io.Dir.cwd().deleteFile(ctx.io, tarball) catch {};
        try argv.appendSlice(ctx.arena, &.{ "-o", tarball, try ctx.path("{s}/cgit/aur.git/snapshot/{s}.tar.gz", .{ ctx.aur_url, b }) });
    }
    return argv.items;
}

pub const Prefetch = struct {
    ctx: *const Ctx,
    names: []const []const u8,
    argv: []const []const u8 = &.{},
    thread: ?std.Thread = null,

    pub fn start(self: *Prefetch) !void {
        if (self.ctx.dry_run or self.names.len == 0) return;
        self.argv = try snapshotArgv(self.ctx, self.names);
        self.thread = std.Thread.spawn(.{}, work, .{self}) catch null;
    }

    fn work(self: *Prefetch) void {
        var arena = std.heap.ArenaAllocator.init(std.heap.page_allocator);
        defer arena.deinit();
        _ = runCapture(self.ctx.io, arena.allocator(), self.argv, null, 1 << 20) catch {};
    }

    pub fn finish(self: *Prefetch) !void {
        const t = self.thread orelse return;
        t.join();
        for (self.names) |n| {
            const st = Io.Dir.cwd().statFile(self.ctx.io, try self.ctx.path("{s}/aur/{s}.tar.gz", .{ self.ctx.cache_dir, n }), .{}) catch continue;
            if (st.size > 0) try prefetched.put(self.ctx.arena, n, {});
        }
    }
};

fn fetchSnapshots(ctx: *const Ctx, order: []const *Build) !void {
    const dir = try ctx.path("{s}/aur", .{ctx.cache_dir});
    var want: std.StringArrayHashMapUnmanaged([]const u8) = .empty;
    for (order) |b| {
        if (extracted.get(b.base)) |si| {
            if (!std.mem.eql(u8, si.version, b.version)) _ = extracted.remove(b.base);
        }
        if (!prefetched.contains(b.base)) try want.put(ctx.arena, b.base, b.version);
    }
    try fromMirror(ctx, &want);
    var missing: std.ArrayList([]const u8) = .empty;
    for (order) |b| if (!prefetched.contains(b.base) and !extracted.contains(b.base)) try missing.append(ctx.arena, b.base);
    if (missing.items.len > 0) {
        const argv = try snapshotArgv(ctx, missing.items);
        if (ctx.dry_run) {
            try ctx.run(argv);
            return;
        }
        const r = try ctx.capture(argv, null);
        if (r.code != 0) {
            ui.err("could not download AUR snapshots: {s}", .{std.mem.trimEnd(u8, r.stderr, "\n")});
            return error.NetworkFailed;
        }
    }
    if (ctx.dry_run) return;
    for (order) |b| {
        if (extracted.contains(b.base)) continue;
        const tarball = try ctx.path("{s}/{s}.tar.gz", .{ dir, b.base });
        const x = try ctx.capture(&.{ "tar", "-xzf", tarball, "-C", dir }, null);
        if (x.code != 0) {
            ui.err("could not unpack {s}: {s}", .{ b.base, x.stderr });
            return error.ExtractFailed;
        }
    }
}

pub fn buildDir(ctx: *const Ctx, base: []const u8) ![]const u8 {
    return ctx.path("{s}/aur/{s}", .{ ctx.cache_dir, base });
}

pub fn review(ctx: *const Ctx, b: *const Build, skip_review: bool) !bool {
    const dir = try buildDir(ctx, b.base);
    if (skip_review or ctx.yes or ctx.dry_run) {
        ui.dim("PKGBUILD: {s}/PKGBUILD", .{dir});
        return true;
    }
    if (ctx.confirm("Read the PKGBUILD for {s} first? (AUR packages are user-made)", .{b.base}, true)) {
        const text = Io.Dir.cwd().readFileAlloc(ctx.io, try ctx.path("{s}/PKGBUILD", .{dir}), ctx.arena, .limited(1 << 20)) catch "";
        ui.writeStderrAll(text);
        ui.blankLine();
    }
    return ctx.confirm("Build and install {s} {s}?", .{ b.base, b.version }, true);
}

fn physicalCores(ctx: *const Ctx) usize {
    const f = Io.Dir.cwd().openFile(ctx.io, "/proc/cpuinfo", .{}) catch return std.Thread.getCpuCount() catch 1;
    defer f.close(ctx.io);
    var r = f.readerStreaming(ctx.io, &.{});
    const text = r.interface.allocRemaining(ctx.arena, .limited(1 << 20)) catch return std.Thread.getCpuCount() catch 1;
    var seen: std.AutoHashMapUnmanaged([2]u64, void) = .empty;
    var phys: ?u64 = null;
    var core: ?u64 = null;
    var lines = std.mem.tokenizeScalar(u8, text, '\n');
    while (lines.next()) |line| {
        const colon = std.mem.findScalar(u8, line, ':') orelse continue;
        const key = std.mem.trim(u8, line[0..colon], " \t");
        const val = std.mem.trim(u8, line[colon + 1 ..], " \t");
        if (std.mem.eql(u8, key, "physical id")) {
            phys = std.fmt.parseInt(u64, val, 10) catch null;
        } else if (std.mem.eql(u8, key, "core id")) {
            core = std.fmt.parseInt(u64, val, 10) catch null;
        } else continue;
        if (phys != null and core != null) {
            seen.put(ctx.arena, .{ phys.?, core.? }, {}) catch {};
            phys = null;
            core = null;
        }
    }
    return if (seen.count() > 0) seen.count() else std.Thread.getCpuCount() catch 1;
}

fn makepkgConf(ctx: *const Ctx) ![]const u8 {
    const base = ctx.env.get("MAKEPKG_CONF") orelse "/etc/makepkg.conf";
    const path = try ctx.path("{s}/makepkg.conf", .{ctx.cache_dir});
    const wait = try ctx.path("{s}/dlwait", .{ctx.cache_dir});
    const jobs = if (ctx.env.get("MALTA_BUILD_JOBS")) |v| std.fmt.parseInt(usize, v, 10) catch physicalCores(ctx) else physicalCores(ctx);
    try Io.Dir.cwd().createDirPath(ctx.io, ctx.cache_dir);
    try Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = wait, .flags = .{ .permissions = .executable_file }, .data =
        \\#!/bin/sh
        \\for a; do [ "$p" = -o ] && o=$a; p=$a; done
        \\f=${o%.part}; n=0; s=
        \\while [ -e "$f.malta.part" ] && [ $n -lt 100 ]; do
        \\  t=$(stat -c %s "$f.malta.part" 2>/dev/null); [ "$t" = "$s" ] && n=$((n+1)) || n=0; s=$t; sleep 0.05
        \\done
        \\[ -n "$o" ] && [ -s "$f" ] && mv -f "$f" "$o" && exit 0
        \\exec "$@"
        \\
    });
    try Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = path, .data = try ctx.path(
        \\source '{0s}'
        \\for f in '{0s}'.d/*.conf; do [[ -r $f ]] && source "$f"; done
        \\PKGEXT='.pkg.tar'
        \\OPTIONS+=(!debug)
        \\MAKEFLAGS="-j{2d}"
        \\export CARGO_BUILD_JOBS={2d}
        \\export CMAKE_BUILD_PARALLEL_LEVEL={2d}
        \\export SAMUFLAGS="-j{2d}"
        \\DLAGENTS=("${{DLAGENTS[@]/#http::/http::{1s} }}")
        \\DLAGENTS=("${{DLAGENTS[@]/#https::/https::{1s} }}")
        \\DLAGENTS=("${{DLAGENTS[@]/#ftp::/ftp::{1s} }}")
        \\
    , .{ base, wait, jobs }) });
    return ctx.path("MAKEPKG_CONF={s}", .{path});
}

fn built(ctx: *const Ctx, dir: []const u8, name: []const u8, version: ?[]const u8) !?[]const u8 {
    var d = Io.Dir.cwd().openDir(ctx.io, dir, .{ .iterate = true }) catch return null;
    defer d.close(ctx.io);
    var best: ?[]const u8 = null;
    var best_t: i96 = 0;
    var it = d.iterate();
    while (try it.next(ctx.io)) |e| {
        if (e.kind != .file or !pkgFileIsFor(e.name, name) or std.mem.endsWith(u8, e.name, ".sig")) continue;
        const rest = e.name[name.len + 1 ..];
        if (version) |v| if (rest.len <= v.len or !std.mem.startsWith(u8, rest, v) or rest[v.len] != '-') continue;
        const t = (d.statFile(ctx.io, e.name, .{}) catch continue).mtime.toNanoseconds();
        if (best != null and t <= best_t) continue;
        best = try ctx.path("{s}/{s}", .{ dir, e.name });
        best_t = t;
    }
    return best;
}

fn buildAndInstall(ctx: *const Ctx, p: *tui.Progress, b: *const Build, conf: []const u8) !void {
    if (ctx.is_root) {
        ui.err("AUR packages can't be built as root. Run mt as your normal user (it asks for sudo when it needs it).", .{});
        return error.RunningAsRoot;
    }
    const dir = try buildDir(ctx, b.base);
    const cached = try isBuilt(ctx, b);
    if (cached) {
        p.step("{s} {s} is already built, reusing it", .{ b.base, b.version });
    } else {
        p.step("building {s} {s}", .{ b.base, b.version });
        var argv: std.ArrayList([]const u8) = .empty;
        try argv.appendSlice(ctx.arena, &.{ "env", conf, "makepkg", "-sf", "--noconfirm", "--needed" });
        if (ctx.yes and ctx.env.get("MALTA_AUR_CHECK") == null) try argv.append(ctx.arena, "--nocheck");
        try p.run(argv.items, dir);
    }
    if (ctx.dry_run) return;

    var explicit_files: std.ArrayList([]const u8) = .empty;
    var dep_files: std.ArrayList([]const u8) = .empty;
    for (b.names.items) |n| {
        const f = (try built(ctx, dir, n, if (cached) b.version else null)) orelse {
            ui.err("makepkg didn't produce a package for {s}", .{n});
            return error.CommandFailed;
        };
        if (contains(b.explicit.items, n)) try explicit_files.append(ctx.arena, f) else try dep_files.append(ctx.arena, f);
    }
    p.note("installing {s} {s}", .{ b.base, b.version });
    if (explicit_files.items.len > 0) try pacmanU(ctx, p, explicit_files.items, false);
    if (dep_files.items.len > 0) try pacmanU(ctx, p, dep_files.items, true);
}

fn isBuilt(ctx: *const Ctx, b: *const Build) !bool {
    if (ctx.dry_run) return false;
    const dir = try buildDir(ctx, b.base);
    for (b.names.items) |n| if (try built(ctx, dir, n, b.version) == null) return false;
    return true;
}

const Sources = struct {
    ctx: *const Ctx,
    todo: []const *Build,

    fn work(self: *Sources) void {
        var arena = std.heap.ArenaAllocator.init(std.heap.page_allocator);
        defer arena.deinit();
        const gpa = arena.allocator();
        const io = self.ctx.io;
        for (self.todo) |b| {
            const si = extracted.get(b.base) orelse continue;
            const dir = std.fmt.allocPrint(gpa, "{s}/aur/{s}", .{ self.ctx.cache_dir, b.base }) catch return;
            for (si.sources) |src| {
                const d = download(src) orelse continue;
                if (std.mem.findScalar(u8, d.file, '/') != null) continue;
                const dest = std.fmt.allocPrint(gpa, "{s}/{s}", .{ dir, d.file }) catch return;
                if (Io.Dir.cwd().access(io, dest, .{})) continue else |_| {}
                const part = std.fmt.allocPrint(gpa, "{s}.malta.part", .{dest}) catch return;
                const r = runCapture(io, gpa, &.{ "curl", "-fsSL", "--retry", "2", "-A", "malta/0.1", "-o", part, d.url }, null, 1 << 16) catch continue;
                if (r.code == 0) Io.Dir.rename(Io.Dir.cwd(), part, Io.Dir.cwd(), dest, io) catch {} else Io.Dir.cwd().deleteFile(io, part) catch {};
            }
        }
    }
};

fn pacmanU(ctx: *const Ctx, p: *tui.Progress, files: []const []const u8, asdeps: bool) !void {
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-U", "--noconfirm", "--needed" });
    if (asdeps) try argv.append(ctx.arena, "--asdeps");
    try argv.appendSlice(ctx.arena, files);
    try p.runPacman(argv.items);
}

pub fn buildAll(ctx: *const Ctx, w: anytype, plan: Plan, skip_review: bool) !void {
    const order = plan.order;
    try fetchSnapshots(ctx, order);
    var todo: std.ArrayList(*Build) = .empty;
    for (order) |b| {
        if (!try review(ctx, b, skip_review)) {
            ui.skip("skipped {s}", .{b.base});
            if (b.explicit.items.len == 0) return error.DependencySkipped;
            continue;
        }
        try todo.append(ctx.arena, b);
    }
    if (todo.items.len == 0) return;
    if (tui.screenAvailable(ctx)) try ctx.cacheSudo();
    const conf = try makepkgConf(ctx);
    var unbuilt: std.ArrayList(*Build) = .empty;
    for (todo.items) |b| if (!try isBuilt(ctx, b)) try unbuilt.append(ctx.arena, b);
    for (unbuilt.items) |b| if (!extracted.contains(b.base)) if (readSrcinfo(ctx, b.base)) |si| if (std.mem.eql(u8, si.version, b.version)) try extracted.put(ctx.arena, b.base, si);
    var sources: Sources = .{ .ctx = ctx, .todo = unbuilt.items };
    const fetcher = if (ctx.dry_run or unbuilt.items.len == 0) null else std.Thread.spawn(.{}, Sources.work, .{&sources}) catch null;
    defer if (fetcher) |t| t.join();
    var p = tui.Progress.begin(ctx, "malta · building AUR packages", todo.items.len);
    p.manual_steps = true;
    defer p.end();
    if (plan.repo_deps.len > 0) {
        p.note("installing build dependencies: {s}", .{try std.mem.join(ctx.arena, ", ", plan.repo_deps)});
        var argv: std.ArrayList([]const u8) = .empty;
        try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-S", "--needed", "--noconfirm", "--asdeps" });
        try argv.appendSlice(ctx.arena, plan.repo_deps);
        p.runPacman(argv.items) catch |e| {
            p.fail();
            return e;
        };
    }
    for (todo.items) |b| {
        buildAndInstall(ctx, &p, b, conf) catch |e| {
            p.fail();
            return e;
        };
        for (b.names.items) |n| try w.origins.set(.{ .name = n, .source = .aur, .version = b.version });
        w.saveOrigins();
        p.finishStep();
    }
    p.end();
    var bases: std.ArrayList([]const u8) = .empty;
    for (todo.items) |b| try bases.append(ctx.arena, b.base);
    if (!ctx.dry_run) ui.success("built and installed {s}", .{try std.mem.join(ctx.arena, ", ", bases.items)});
}

pub fn pkgFileIsFor(file: []const u8, name: []const u8) bool {
    if (!std.mem.startsWith(u8, file, name) or file.len <= name.len + 1 or file[name.len] != '-') return false;
    const rest = file[name.len + 1 ..];
    const ext = std.mem.find(u8, rest, ".pkg.tar") orelse return false;
    return std.mem.countScalar(u8, rest[0..ext], '-') == 2;
}

test "parseResponse reads info results and fills PackageBase" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const body =
        \\{"resultcount":1,"results":[{"Name":"paru","PackageBase":"paru","Version":"2.0.4-1",
        \\"Description":"Feature packed AUR helper","NumVotes":900,"Popularity":30.5,"OutOfDate":null,
        \\"Maintainer":"Morganamilo","Depends":["git","pacman>=6.1"],"MakeDepends":["cargo"],
        \\"License":["GPL-3.0-or-later"],"Keywords":["aur"]},{"Name":"nobase"}],"type":"multiinfo","version":5}
    ;
    const r = try parseResponse(arena.allocator(), body);
    try std.testing.expectEqual(@as(usize, 2), r.len);
    try std.testing.expectEqualStrings("paru", r[0].Name);
    try std.testing.expectEqualStrings("pacman>=6.1", r[0].Depends[1]);
    try std.testing.expectEqualStrings("nobase", r[1].PackageBase);
}

test "parseResponse copies its results out of the body" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const body = try std.fmt.allocPrint(std.testing.allocator, "{{\"results\":[{{\"Name\":\"paru\",\"Version\":\"2.0.4-1\",\"Depends\":[\"git\"]}}]}}", .{});
    defer std.testing.allocator.free(body);
    const r = try parseResponse(arena.allocator(), body);
    @memset(body, 'x');
    try std.testing.expectEqualStrings("paru", r[0].Name);
    try std.testing.expectEqualStrings("2.0.4-1", r[0].Version);
    try std.testing.expectEqualStrings("git", r[0].Depends[0]);
}

test "infoUrl batches names and encodes plus signs" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const u = try infoUrl(arena.allocator(), "https://aur.archlinux.org", &.{ "paru", "libc++" });
    try std.testing.expectEqualStrings("https://aur.archlinux.org/rpc/v5/info?arg[]=paru&arg[]=libc%2B%2B", u);
}

test "buildIndex keeps the dump's packages, most popular first" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const gpa = arena.allocator();
    const json =
        \\[
        \\{"ID":1,"Name":"rare","PackageBase":"rare","Version":"1-1","Description":null,"NumVotes":0,"Popularity":0.0,"OutOfDate":null,"Maintainer":null,"Keywords":["x"]},
        \\{"ID":2,"Name":"paru","PackageBase":"paru","Version":"2.0.4-1","Description":"Feature packed AUR helper","NumVotes":2000,"Popularity":21.5,"OutOfDate":1700000000,"Maintainer":"Morganamilo"}
        \\]
    ;
    var gz: Io.Writer.Allocating = try .initCapacity(gpa, 4096);
    var window: [std.compress.flate.max_window_len]u8 = undefined;
    var z = try std.compress.flate.Compress.init(&gz.writer, &window, .gzip, .default);
    try z.writer.writeAll(json);
    try z.finish();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const path = try std.fmt.allocPrint(gpa, ".zig-cache/tmp/{s}/aur.idx", .{tmp.sub_path});
    var in: Io.Reader = .fixed(gz.written());
    try buildIndex(std.testing.io, std.testing.allocator, &in, path);
    const idx = alpmdb.openCache(std.testing.io, path, index_magic, null).?;
    var it = idx.lines();
    const first = alpmdb.parseLine(it.next().?).?;
    try std.testing.expectEqualStrings("paru", first.name);
    try std.testing.expectEqualStrings("(+2000 21.50) [out of date]", first.provides);
    try std.testing.expectEqualStrings("Feature packed AUR helper", first.desc);
    try std.testing.expectEqualStrings("rare", idx.get("rare").?.name);
}

test "parseSrcinfo reads versions, split packages and their own depends" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const text =
        \\pkgbase = tools
        \\    pkgver = 1.2
        \\    pkgrel = 3
        \\    epoch = 1
        \\    makedepends = cargo
        \\    depends = glibc
        \\    depends_x86_64 = lib32-glibc
        \\    depends_aarch64 = lib32-glibc
        \\
        \\pkgname = tools
        \\    provides = tool
        \\
        \\pkgname = tools-docs
        \\    depends =
        \\
    ;
    const si = try parseSrcinfo(arena.allocator(), text);
    try std.testing.expectEqualStrings("1:1.2-3", si.version);
    try std.testing.expectEqual(@as(usize, 2), si.pkgs.len);
    try std.testing.expectEqualStrings("tools", si.pkgs[0].PackageBase);
    try std.testing.expectEqual(@as(usize, 2), si.pkgs[0].Depends.len);
    try std.testing.expectEqualStrings("cargo", si.pkgs[0].MakeDepends[0]);
    try std.testing.expectEqualStrings("tool", si.pkgs[0].Provides[0]);
    try std.testing.expectEqualStrings("tools-docs", si.pkgs[1].Name);
    try std.testing.expectEqual(@as(usize, 0), si.pkgs[1].Depends.len);
    try std.testing.expectEqualStrings("1:1.2-3", si.pkgs[1].Version);
}

test "download names sources the way makepkg does" {
    const a = download("aurutils-23.tar.gz::https://github.com/AladW/aurutils/archive/23.tar.gz").?;
    try std.testing.expectEqualStrings("aurutils-23.tar.gz", a.file);
    try std.testing.expectEqualStrings("https://github.com/AladW/aurutils/archive/23.tar.gz", a.url);
    try std.testing.expectEqualStrings("foo-1.0.tar.xz", download("https://example.org/foo-1.0.tar.xz").?.file);
    try std.testing.expect(download("git+https://example.org/foo.git") == null);
    try std.testing.expect(download("local.patch") == null);
}

test "pkgFileIsFor tells foo from foo-git" {
    try std.testing.expect(pkgFileIsFor("foo-1.2-1-x86_64.pkg.tar.zst", "foo"));
    try std.testing.expect(pkgFileIsFor("foo-git-r12.abc-1-any.pkg.tar.zst", "foo-git"));
    try std.testing.expect(!pkgFileIsFor("foo-git-r12.abc-1-any.pkg.tar.zst", "foo"));
    try std.testing.expect(!pkgFileIsFor("foobar-1-1-any.pkg.tar.zst", "foo"));
    try std.testing.expect(pkgFileIsFor("foo-2:1.0-3-x86_64.pkg.tar.xz", "foo"));
}

test "topoSort puts dependencies first" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const gpa = arena.allocator();
    var a: Build = .{ .base = "app", .version = "1" };
    var lib: Build = .{ .base = "lib", .version = "1" };
    var tool: Build = .{ .base = "tool", .version = "1" };
    try a.deps.append(gpa, "lib");
    try a.deps.append(gpa, "tool");
    try tool.deps.append(gpa, "lib");
    const order = try topoSort(gpa, &.{ &a, &tool, &lib });
    try std.testing.expectEqualStrings("lib", order[0].base);
    try std.testing.expectEqualStrings("tool", order[1].base);
    try std.testing.expectEqualStrings("app", order[2].base);
}
