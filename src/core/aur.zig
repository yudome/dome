const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const Ctx = @import("../ctx.zig").Ctx;
const alpmdb = @import("alpmdb.zig");
const ui = @import("../ui.zig");
const tui = @import("../tui.zig");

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
    const r = std.json.parseFromSliceLeaky(Resp, arena, body, .{ .ignore_unknown_fields = true }) catch return error.BadAurResponse;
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
    var all: std.ArrayList(Pkg) = .empty;
    var i: usize = 0;
    while (i < names.len) : (i += 100) {
        const chunk = names[i..@min(names.len, i + 100)];
        const body = try fetch(ctx, try infoUrl(ctx.arena, ctx.aur_url, chunk));
        try all.appendSlice(ctx.arena, try parseResponse(ctx.arena, body));
    }
    return all.toOwnedSlice(ctx.arena);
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

pub fn resolve(ctx: *const Ctx, targets: []const Pkg, installed: *const Provided, repo: *const Provided) !Plan {
    const gpa = ctx.arena;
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

        const found = try info(ctx, wanted.keys());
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
    var state: std.StringHashMapUnmanaged(u2) = .empty;
    for (builds) |b| try visit(gpa, b, builds, &state, &out);
    return out.toOwnedSlice(gpa);
}

fn visit(gpa: Allocator, b: *Build, all: []const *Build, state: *std.StringHashMapUnmanaged(u2), out: *std.ArrayList(*Build)) !void {
    if (state.get(b.base)) |_| return;
    try state.put(gpa, b.base, 1);
    for (b.deps.items) |d| {
        for (all) |x| if (std.mem.eql(u8, x.base, d)) try visit(gpa, x, all, state, out);
    }
    try state.put(gpa, b.base, 2);
    try out.append(gpa, b);
}

pub fn fetchSnapshots(ctx: *const Ctx, order: []const *Build) !void {
    const dir = try ctx.path("{s}/aur", .{ctx.cache_dir});
    try Io.Dir.cwd().createDirPath(ctx.io, dir);
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ "curl", "-fsS", "-L", "--parallel", "--parallel-max", "8", "-A", "malta/0.1" });
    for (order) |b| {
        try argv.append(ctx.arena, "-o");
        try argv.append(ctx.arena, try ctx.path("{s}/{s}.tar.gz", .{ dir, b.base }));
        try argv.append(ctx.arena, try ctx.path("{s}/cgit/aur.git/snapshot/{s}.tar.gz", .{ ctx.aur_url, b.base }));
    }
    if (ctx.dry_run) {
        try ctx.run(argv.items);
        return;
    }
    const r = try ctx.capture(argv.items, null);
    if (r.code != 0) {
        ui.err("could not download AUR snapshots: {s}", .{std.mem.trimEnd(u8, r.stderr, "\n")});
        return error.NetworkFailed;
    }
    for (order) |b| {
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

pub fn buildAndInstall(ctx: *const Ctx, p: *tui.Progress, b: *const Build, asdeps_all: bool) ![]const []const u8 {
    if (ctx.is_root) {
        ui.err("AUR packages can't be built as root. Run malta as your normal user (it asks for sudo when it needs it).", .{});
        return error.RunningAsRoot;
    }
    const dir = try buildDir(ctx, b.base);

    var files: std.ArrayList([]const u8) = .empty;
    if (!ctx.dry_run) {
        const list = try ctx.capture(&.{ "makepkg", "--packagelist" }, dir);
        var it = std.mem.tokenizeScalar(u8, list.stdout, '\n');
        while (it.next()) |f| {
            const base = std.fs.path.basename(f);
            for (b.names.items) |n| if (pkgFileIsFor(base, n)) {
                try files.append(ctx.arena, f);
                break;
            };
        }
    }
    var cached = files.items.len > 0;
    for (files.items) |f| Io.Dir.cwd().access(ctx.io, f, .{}) catch {
        cached = false;
    };
    if (cached) {
        p.step("{s} {s} is already built, reusing it", .{ b.base, b.version });
    } else {
        p.step("building {s} {s}", .{ b.base, b.version });
        try p.run(&.{ "makepkg", "-sf", "--noconfirm", "--needed" }, dir);
    }
    if (ctx.dry_run) return &.{};

    var explicit_files: std.ArrayList([]const u8) = .empty;
    var dep_files: std.ArrayList([]const u8) = .empty;
    for (files.items) |f| {
        const base = std.fs.path.basename(f);
        var is_explicit = false;
        for (b.explicit.items) |n| if (pkgFileIsFor(base, n)) {
            is_explicit = true;
        };
        if (is_explicit and !asdeps_all) try explicit_files.append(ctx.arena, f) else try dep_files.append(ctx.arena, f);
    }
    p.note("installing {s} {s}", .{ b.base, b.version });
    if (explicit_files.items.len > 0) try pacmanU(ctx, p, explicit_files.items, false);
    if (dep_files.items.len > 0) try pacmanU(ctx, p, dep_files.items, true);
    return files.items;
}

fn pacmanU(ctx: *const Ctx, p: *tui.Progress, files: []const []const u8, asdeps: bool) !void {
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-U", "--noconfirm", "--needed" });
    if (asdeps) try argv.append(ctx.arena, "--asdeps");
    try argv.appendSlice(ctx.arena, files);
    try p.run(try ctx.rootArgv(argv.items), null);
}

pub fn buildAll(ctx: *const Ctx, w: anytype, order: []const *Build, skip_review: bool) !void {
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
    if (tui.available(ctx)) try ctx.cacheSudo();
    var p = tui.Progress.begin(ctx, "malta · building AUR packages", todo.items.len);
    defer p.end();
    for (todo.items) |b| {
        _ = buildAndInstall(ctx, &p, b, false) catch |e| {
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

test "infoUrl batches names and encodes plus signs" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const u = try infoUrl(arena.allocator(), "https://aur.archlinux.org", &.{ "paru", "libc++" });
    try std.testing.expectEqualStrings("https://aur.archlinux.org/rpc/v5/info?arg[]=paru&arg[]=libc%2B%2B", u);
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
