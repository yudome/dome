const std = @import("std");
const Io = std.Io;
const mem = std.mem;
const Allocator = mem.Allocator;
const builtin = @import("builtin");
const Ctx = @import("../ctx.zig").Ctx;
const isNo = @import("../ctx.zig").isNo;
const isFresh = @import("../ctx.zig").fresh;
const ui = @import("../ui/mod.zig");
const pgp = @import("../core/pgp.zig");
const unpack = @import("../core/unpack.zig");
const vercmp = @import("../core/vercmp.zig").vercmp;
const deb = @import("../core/deb.zig");
const rpm = @import("../core/rpm.zig");
const needs = @import("../translate/needs.zig");
const pkg = @import("../translate/pkg.zig");
const dbmod = @import("../translate/db.zig");
const apt = @import("apt.zig");
const dnf = @import("dnf.zig");

pub const Kind = enum { deb, rpm };

pub const Repo = struct {
    name: []const u8,
    kind: Kind,
    url: []const u8,
    suite: []const u8 = "",
    components: []const u8 = "",
    key: []const u8 = "",
    keydata: []const u8 = "",
    from: From = .added,
};

pub const From = enum { added, file, default, auto };

const default_list = @embedFile("defaults/repos");
const default_keys = .{ .{ "debian.asc", @embedFile("defaults/debian.asc") }, .{ "ubuntu.asc", @embedFile("defaults/ubuntu.asc") }, .{ "fedora.asc", @embedFile("defaults/fedora.asc") } };

fn defaultKey(name: []const u8) ?[]const u8 {
    inline for (default_keys) |k| if (mem.eql(u8, k[0], name)) return k[1];
    return null;
}

fn autoKey(repo_name: []const u8) ?[]const u8 {
    inline for ([_][]const u8{ "debian", "ubuntu", "fedora" }) |name| {
        if (mem.eql(u8, repo_name, name)) return defaultKey(name ++ ".asc");
    }
    return null;
}

const db_sig = "repo1";
const sep = "\x1f";
const list_sep = '\x1e';
const machine = @tagName(builtin.cpu.arch);

pub fn parseConfig(gpa: Allocator, text: []const u8) ![]Repo {
    return parseConfigFrom(gpa, text, .added);
}

pub fn parseConfigFrom(gpa: Allocator, text: []const u8, from: From) ![]Repo {
    var out: std.ArrayList(Repo) = .empty;
    var lines = mem.tokenizeScalar(u8, text, '\n');
    while (lines.next()) |l| {
        if (l.len == 0 or l[0] == '#') continue;
        var f = mem.splitScalar(u8, l, '\t');
        const name = f.next() orelse continue;
        const kind = std.meta.stringToEnum(Kind, f.next() orelse continue) orelse continue;
        const url = f.next() orelse continue;
        try out.append(gpa, .{ .name = name, .kind = kind, .url = url, .suite = f.next() orelse "", .components = f.next() orelse "", .from = from });
    }
    return out.items;
}

pub fn parseList(gpa: Allocator, text: []const u8, from: From, dir: []const u8) ![]Repo {
    var out: std.ArrayList(Repo) = .empty;
    var lines = mem.tokenizeScalar(u8, text, '\n');
    while (lines.next()) |raw| {
        const l = mem.trim(u8, raw, " \t\r");
        if (l.len == 0 or l[0] == '#') continue;
        var f = mem.tokenizeAny(u8, l, " \t");
        var words: std.ArrayList([]const u8) = .empty;
        var key: []const u8 = "";
        while (f.next()) |w| if (mem.startsWith(u8, w, "key=")) {
            key = w[4..];
        } else try words.append(gpa, w);
        if (words.items.len < 3 or key.len == 0 or !validName(words.items[0])) return error.BadRepoLine;
        const t = words.items[1];
        const kind: Kind = if (mem.eql(u8, t, "apt") or mem.eql(u8, t, "deb")) .deb else if (mem.eql(u8, t, "dnf") or mem.eql(u8, t, "rpm")) .rpm else return error.BadRepoLine;
        if (kind == .deb and words.items.len < 5) return error.BadRepoLine;
        var r: Repo = .{ .name = words.items[0], .kind = kind, .url = mem.trimEnd(u8, words.items[2], "/"), .from = from };
        if (kind == .deb) {
            r.suite = words.items[3];
            r.components = try mem.join(gpa, " ", words.items[4..]);
        }
        if (from == .default) {
            r.keydata = defaultKey(key) orelse return error.BadRepoLine;
        } else r.key = if (std.fs.path.isAbsolute(key)) key else try std.fs.path.join(gpa, &.{ dir, key });
        try out.append(gpa, r);
    }
    return out.items;
}

pub fn formatConfig(gpa: Allocator, repos: []const Repo) ![]const u8 {
    var out: std.ArrayList(u8) = .empty;
    for (repos) |r| try out.print(gpa, "{s}\t{s}\t{s}\t{s}\t{s}\n", .{ r.name, @tagName(r.kind), r.url, r.suite, r.components });
    return out.items;
}

pub fn validName(n: []const u8) bool {
    if (n.len == 0 or n.len > 64) return false;
    for (n) |c| if (!std.ascii.isAlphanumeric(c) and c != '-' and c != '_' and c != '.') return false;
    return n[0] != '.';
}

fn configPath(ctx: *const Ctx) ![]const u8 {
    return ctx.path("{s}/repos.tsv", .{ctx.state_dir});
}

pub fn keyPath(ctx: *const Ctx, name: []const u8) ![]const u8 {
    return ctx.path("{s}/repos/{s}.key", .{ ctx.state_dir, name });
}

fn dbPath(ctx: *const Ctx, name: []const u8) ![]const u8 {
    return ctx.path("{s}/repos/{s}.tdb", .{ ctx.cache_dir, name });
}

pub fn listPath(ctx: *const Ctx) ![]const u8 {
    return ctx.path("{s}/repos", .{ctx.config_dir});
}

fn latestPath(ctx: *const Ctx) ![]const u8 {
    return ctx.path("{s}/latest.tsv", .{ctx.config_dir});
}

pub fn defaultsOn(ctx: *const Ctx) bool {
    return if (ctx.setting("default_repos")) |v| !isNo(v) else true;
}

pub fn load(ctx: *const Ctx) ![]Repo {
    var out: std.ArrayList(Repo) = .empty;
    if (defaultsOn(ctx)) {
        try merge(ctx.arena, &out, try parseList(ctx.arena, default_list, .default, ""));
        if (Io.Dir.cwd().readFileAlloc(ctx.io, try latestPath(ctx), ctx.arena, .limited(1 << 20))) |text| {
            try merge(ctx.arena, &out, parseConfigFrom(ctx.arena, text, .auto) catch &[_]Repo{});
        } else |_| {}
    }
    if (Io.Dir.cwd().readFileAlloc(ctx.io, try listPath(ctx), ctx.arena, .limited(1 << 20))) |text| {
        const list = parseList(ctx.arena, text, .file, ctx.config_dir) catch {
            ui.err("{s} has a line malta can't read, e.g.  name apt <url> <suite> <components...> key=<file>", .{try listPath(ctx)});
            return error.BadArgs;
        };
        try merge(ctx.arena, &out, list);
    } else |_| {}
    if (Io.Dir.cwd().readFileAlloc(ctx.io, try configPath(ctx), ctx.arena, .limited(1 << 20))) |text| {
        try merge(ctx.arena, &out, try parseConfig(ctx.arena, text));
    } else |_| {}
    return out.items;
}

fn merge(gpa: Allocator, out: *std.ArrayList(Repo), more: []const Repo) !void {
    for (more) |r| {
        for (out.items) |*o| {
            if (mem.eql(u8, o.name, r.name)) {
                o.* = r;
                break;
            }
        } else try out.append(gpa, r);
    }
}

pub fn save(ctx: *const Ctx, repos: []const Repo) !void {
    var added: std.ArrayList(Repo) = .empty;
    for (repos) |r| if (r.from == .added) try added.append(ctx.arena, r);
    try Io.Dir.cwd().createDirPath(ctx.io, ctx.state_dir);
    try Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = try configPath(ctx), .data = try formatConfig(ctx.arena, added.items) });
}

pub fn readKey(ctx: *const Ctx, r: Repo) ![]const u8 {
    if (r.keydata.len > 0) return r.keydata;
    if (r.key.len == 0 and r.from == .auto) if (autoKey(r.name)) |k| return k;
    return Io.Dir.cwd().readFileAlloc(ctx.io, if (r.key.len > 0) r.key else try keyPath(ctx, r.name), ctx.arena, .limited(1 << 20));
}

const ubuntu_meta = "https://changelogs.ubuntu.com/meta-release-development";
const ubuntu_meta_old = "https://changelogs.ubuntu.com/meta-release";
const fedora_meta = "https://fedoraproject.org/releases.json";

pub fn refreshLatest(ctx: *const Ctx) void {
    if (ctx.dry_run or !defaultsOn(ctx)) return;
    var list: std.ArrayList(Repo) = .empty;
    const path = latestPath(ctx) catch return;
    const stamp = ctx.path("{s}/latest.checked", .{ctx.cache_dir}) catch return;
    if (isFresh(ctx.io, stamp, 24 * 3600)) return;
    if (Io.Dir.cwd().readFileAlloc(ctx.io, path, ctx.arena, .limited(1 << 20))) |text| {
        const parsed = parseConfigFrom(ctx.arena, text, .auto) catch &[_]Repo{};
        list.appendSlice(ctx.arena, parsed) catch return;
    } else |_| {}

    const ubuntu = ubuntuLatest(ctx);
    if (ubuntu) |suite| setLatest(ctx.arena, &list, .{ .name = "ubuntu", .kind = .deb, .url = "http://archive.ubuntu.com/ubuntu", .suite = suite, .components = "main universe", .from = .auto });
    const fedora = fedoraLatest(ctx);
    if (fedora) |ver| {
        const url = std.fmt.allocPrint(ctx.arena, "https://dl.fedoraproject.org/pub/fedora/linux/releases/{d}/Everything/x86_64/os", .{ver}) catch null;
        if (url) |u| setLatest(ctx.arena, &list, .{ .name = "fedora", .kind = .rpm, .url = u, .from = .auto });
    }
    if (list.items.len == 0) return;
    const text = formatConfig(ctx.arena, list.items) catch return;
    const tmp = ctx.path("{s}.tmp", .{path}) catch return;
    if (std.fs.path.dirname(path)) |d| Io.Dir.cwd().createDirPath(ctx.io, d) catch {};
    Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = tmp, .data = text }) catch return;
    Io.Dir.rename(Io.Dir.cwd(), tmp, Io.Dir.cwd(), path, ctx.io) catch {};
    if (ubuntu == null or fedora == null) return;
    Io.Dir.cwd().createDirPath(ctx.io, ctx.cache_dir) catch {};
    Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = stamp, .data = "" }) catch {};
}

fn setLatest(gpa: Allocator, list: *std.ArrayList(Repo), r: Repo) void {
    for (list.items) |*x| if (mem.eql(u8, x.name, r.name)) {
        x.* = r;
        return;
    };
    list.append(gpa, r) catch {};
}

fn ubuntuLatest(ctx: *const Ctx) ?[]const u8 {
    for ([_][]const u8{ ubuntu_meta, ubuntu_meta_old }) |url| {
        const tmp = ctx.path("{s}/ubuntu-meta", .{ctx.cache_dir}) catch return null;
        const text = fetchMem(ctx, url, tmp, 4 << 20) catch continue;
        if (ubuntuSuite(text)) |s| return s;
    }
    return null;
}

pub fn ubuntuSuite(text: []const u8) ?[]const u8 {
    var best: u32 = 0;
    var best_dist: []const u8 = "";
    var it = mem.splitSequence(u8, text, "\n\n");
    while (it.next()) |block| {
        const dist = metaField(block, "Dist") orelse continue;
        const ver = metaField(block, "Version") orelse continue;
        if (!mem.eql(u8, metaField(block, "Supported") orelse "", "1")) continue;
        const n = versionNum(ver) orelse continue;
        if (n > best) {
            best = n;
            best_dist = dist;
        }
    }
    return if (best_dist.len > 0) best_dist else null;
}

fn metaField(block: []const u8, name: []const u8) ?[]const u8 {
    var lines = mem.splitScalar(u8, block, '\n');
    while (lines.next()) |l| {
        if (!mem.startsWith(u8, l, name) or l.len <= name.len or l[name.len] != ':') continue;
        return mem.trim(u8, l[name.len + 1 ..], " \t\r");
    }
    return null;
}

fn versionNum(text: []const u8) ?u32 {
    var it = mem.splitScalar(u8, text, '.');
    const major = std.fmt.parseInt(u32, mem.trim(u8, it.next() orelse return null, " \t\r"), 10) catch return null;
    const rest = it.next() orelse return major * 100;
    var tok = mem.tokenizeScalar(u8, rest, ' ');
    const minor = std.fmt.parseInt(u32, tok.next() orelse "0", 10) catch 0;
    return major * 100 + minor;
}

fn fedoraLatest(ctx: *const Ctx) ?u32 {
    const tmp = ctx.path("{s}/fedora-releases.json", .{ctx.cache_dir}) catch return null;
    const text = fetchMem(ctx, fedora_meta, tmp, 16 << 20) catch return null;
    return fedoraNumber(text);
}

pub fn fedoraNumber(text: []const u8) ?u32 {
    const needle = "/releases/";
    var best: u32 = 0;
    var pos: usize = 0;
    while (mem.findPos(u8, text, pos, needle)) |at| {
        pos = at + needle.len;
        var i = pos;
        var n: u32 = 0;
        while (i < text.len and std.ascii.isDigit(text[i])) : (i += 1) n = n * 10 + (text[i] - '0');
        if (i > pos and i < text.len and text[i] == '/') best = @max(best, n);
    }
    return if (best > 0) best else null;
}

pub fn keyring(gpa: Allocator, data: []const u8) ![]const u8 {
    if (!pgp.armored(data)) return data;
    const out = try gpa.alloc(u8, data.len);
    return pgp.dearmor(out, data);
}

fn fetchInner(ctx: *const Ctx, url: []const u8, dest: []const u8, if_changed: bool) !void {
    try Io.Dir.cwd().createDirPath(ctx.io, std.fs.path.dirname(dest).?);
    const tmp = try ctx.path("{s}.part", .{dest});
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ "curl", "-fsSL", "--connect-timeout", "15", "--max-time", "600", "--retry", "2", "--proto", "=https,http,file", "--proto-redir", "=https,http", "-A", "malta/0.1" });
    if (if_changed) try argv.appendSlice(ctx.arena, &.{ "-z", dest, "-w", "%{http_code}" });
    try argv.appendSlice(ctx.arena, &.{ "-o", tmp, url });
    const r = ctx.capture(argv.items, null) catch return error.NetworkFailed;
    if (r.code != 0) {
        Io.Dir.cwd().deleteFile(ctx.io, tmp) catch {};
        return error.NetworkFailed;
    }
    if (if_changed and mem.eql(u8, mem.trim(u8, r.stdout, " \n"), "304")) {
        Io.Dir.cwd().deleteFile(ctx.io, tmp) catch {};
        return error.Unchanged;
    }
    try Io.Dir.rename(Io.Dir.cwd(), tmp, Io.Dir.cwd(), dest, ctx.io);
}

pub fn fetch(ctx: *const Ctx, url: []const u8, dest: []const u8) !void {
    try fetchInner(ctx, url, dest, false);
}

fn readLimited(ctx: *const Ctx, path: []const u8, limit: usize) ![]const u8 {
    return Io.Dir.cwd().readFileAlloc(ctx.io, path, ctx.arena, .limited(limit));
}

fn fetchMem(ctx: *const Ctx, url: []const u8, dest: []const u8, limit: usize) ![]const u8 {
    try fetch(ctx, url, dest);
    return readLimited(ctx, dest, limit);
}

fn cachedIndex(ctx: *const Ctx, r: Repo, path: []const u8) bool {
    Io.Dir.cwd().access(ctx.io, path, .{}) catch return false;
    Io.Dir.cwd().access(ctx.io, dbPath(ctx, r.name) catch return false, .{}) catch return false;
    return true;
}

fn verified(ctx: *const Ctx, path: []const u8, ring: []const u8, raw: []const u8, now: i64) ![]const u8 {
    return verifyRelease(ctx.arena, ring, raw, now) catch |e| {
        Io.Dir.cwd().deleteFile(ctx.io, path) catch {};
        return e;
    };
}

fn fetchIndex(ctx: *const Ctx, url: []const u8, dest: []const u8, limit: usize, if_changed: bool) ![]const u8 {
    const http = mem.startsWith(u8, url, "http://") or mem.startsWith(u8, url, "https://");
    if (if_changed and http) {
        fetchInner(ctx, url, dest, true) catch |e| switch (e) {
            error.Unchanged => {
                if (readLimited(ctx, dest, limit)) |text| return text else |_| {}
                try fetchInner(ctx, url, dest, false);
            },
            else => return e,
        };
    } else try fetchInner(ctx, url, dest, false);
    return readLimited(ctx, dest, limit);
}

fn hashFile(io: Io, path: []const u8, comptime H: type) ![H.digest_length * 2]u8 {
    const f = try Io.Dir.cwd().openFile(io, path, .{});
    defer f.close(io);
    var buf: [64 * 1024]u8 = undefined;
    var r = f.reader(io, &.{});
    var h = H.init(.{});
    while (true) {
        const n = r.interface.readSliceShort(&buf) catch return error.ReadFailed;
        if (n == 0) break;
        h.update(buf[0..n]);
    }
    var d: [H.digest_length]u8 = undefined;
    h.final(&d);
    return std.fmt.bytesToHex(d, .lower);
}

pub fn checkFile(io: Io, path: []const u8, sum: []const u8, size: u64) !void {
    if (size > 0) {
        const st = try Io.Dir.cwd().statFile(io, path, .{});
        if (st.size != size) return error.BadChecksum;
    }
    if (sum.len == 128) {
        const got = try hashFile(io, path, std.crypto.hash.sha2.Sha512);
        if (!std.ascii.eqlIgnoreCase(&got, sum)) return error.BadChecksum;
    } else {
        const got = try hashFile(io, path, std.crypto.hash.sha2.Sha256);
        if (!std.ascii.eqlIgnoreCase(&got, sum)) return error.BadChecksum;
    }
}

pub fn fetchChecked(ctx: *const Ctx, url: []const u8, dest: []const u8, sum: []const u8, size: u64) !void {
    if (checkFile(ctx.io, dest, sum, size)) |_| return else |_| {}
    try fetch(ctx, url, dest);
    checkFile(ctx.io, dest, sum, size) catch |e| {
        Io.Dir.cwd().deleteFile(ctx.io, dest) catch {};
        return e;
    };
}

fn decompress(gpa: Allocator, data: []const u8) ![]u8 {
    var in: Io.Reader = .fixed(data);
    var st: unpack.Stream = undefined;
    try st.init(gpa, &in);
    defer st.deinit();
    return st.reader.allocRemaining(gpa, .limited(1 << 30));
}

pub const Rec = struct {
    repo: []const u8,
    kind: Kind,
    name: []const u8,
    version: []const u8,
    arch: []const u8,
    url: []const u8,
    sha256: []const u8,
    size: u64,
    desc: []const u8,
    deps: []const u8,
};

pub fn encode(gpa: Allocator, r: Rec) ![]const u8 {
    const desc = try gpa.dupe(u8, r.desc);
    for (desc) |*c| if (c.* == '\t' or c.* == '\n' or c.* == '\x1f') {
        c.* = ' ';
    };
    const deps = try gpa.dupe(u8, r.deps);
    for (deps) |*c| if (c.* == '\t' or c.* == '\n' or c.* == '\x1f') {
        c.* = ' ';
    };
    return std.fmt.allocPrint(gpa, "{s}" ++ sep ++ "{s}" ++ sep ++ "{s}" ++ sep ++ "{s}" ++ sep ++ "{d}" ++ sep ++ "{s}" ++ sep ++ "{s}", .{ r.version, r.arch, r.url, r.sha256, r.size, desc, deps });
}

pub fn decode(repo: Repo, name: []const u8, v: []const u8) ?Rec {
    var f = mem.splitSequence(u8, v, sep);
    const version = f.next() orelse return null;
    const arch = f.next() orelse return null;
    const url = f.next() orelse return null;
    const sum = f.next() orelse return null;
    const size = std.fmt.parseInt(u64, f.next() orelse return null, 10) catch return null;
    return .{ .repo = repo.name, .kind = repo.kind, .name = name, .version = version, .arch = arch, .url = url, .sha256 = sum, .size = size, .desc = f.next() orelse "", .deps = f.next() orelse "" };
}

const Candidate = struct { rec: Rec, keys: []const []const u8 };

const Collect = struct {
    gpa: Allocator,
    best: std.StringArrayHashMapUnmanaged(Candidate) = .empty,

    fn add(self: *Collect, c: Candidate) !void {
        const gop = try self.best.getOrPut(self.gpa, c.rec.name);
        if (gop.found_existing and vercmp(gop.value_ptr.rec.version, c.rec.version) >= 0) return;
        gop.value_ptr.* = c;
    }

    fn build(self: *Collect, io: Io, path: []const u8) !dbmod.Db {
        var b: dbmod.Builder = .init(self.gpa);
        for (self.best.values()) |c| {
            try b.add(try std.fmt.allocPrint(self.gpa, "name:{s}", .{c.rec.name}), try encode(self.gpa, c.rec));
            for (c.keys) |k| try b.add(k, c.rec.name);
        }
        try Io.Dir.cwd().createDirPath(io, std.fs.path.dirname(path).?);
        return b.finish(io, self.gpa, path, db_sig);
    }
};

fn debProvides(gpa: Allocator, p: apt.Pkg) ![]const []const u8 {
    var keys: std.ArrayList([]const u8) = .empty;
    try keys.append(gpa, try std.fmt.allocPrint(gpa, "pkg:{s}", .{p.name}));
    if (mem.startsWith(u8, p.name, "lib") and !mem.endsWith(u8, p.name, "-dev")) try keys.append(gpa, try needs.normLib(gpa, p.name));
    var it = mem.splitScalar(u8, p.provides, ',');
    while (it.next()) |raw| {
        var n = mem.trim(u8, raw, " \t");
        if (mem.findAny(u8, n, " (")) |i| n = n[0..i];
        if (n.len > 0) try keys.append(gpa, try std.fmt.allocPrint(gpa, "pkg:{s}", .{n}));
    }
    return keys.items;
}

fn rpmProvides(gpa: Allocator, p: dnf.Pkg) ![]const []const u8 {
    var keys: std.ArrayList([]const u8) = .empty;
    try keys.append(gpa, try std.fmt.allocPrint(gpa, "pkg:{s}", .{p.name}));
    for (p.provides) |prov| if (try needs.rpmKeys(gpa, prov)) |ks| try keys.appendSlice(gpa, ks);
    for (p.files) |f| if (try needs.rpmKeys(gpa, f)) |ks| try keys.appendSlice(gpa, ks);
    return keys.items;
}

pub fn joinUrl(gpa: Allocator, base: []const u8, rel: []const u8) ![]const u8 {
    return std.fmt.allocPrint(gpa, "{s}/{s}", .{ mem.trimEnd(u8, base, "/"), mem.trimStart(u8, rel, "/") });
}

fn note(ctx: *const Ctx, loud: bool, comptime fmt: []const u8, args: anytype) void {
    const list = ctx.notes orelse {
        if (loud) ui.err(fmt, args) else ui.notice(fmt, args);
        return;
    };
    list.append(ctx.arena, ctx.path(fmt, args) catch return) catch {};
}

pub fn sync(ctx: *const Ctx, r: Repo) !usize {
    const ring = try keyring(ctx.arena, try readKey(ctx, r));
    const now = Io.Clock.real.now(ctx.io).toSeconds();
    const work = try ctx.path("{s}/repos/{s}", .{ ctx.cache_dir, r.name });
    var col: Collect = .{ .gpa = ctx.arena };
    var st: Stamp = .{ .ctx = ctx, .r = r, .work = work };
    (switch (r.kind) {
        .deb => syncDeb(ctx, r, ring, now, work, &col, &st),
        .rpm => syncRpm(ctx, r, ring, now, work, &col, &st),
    }) catch |e| return if (e == error.Unchanged) st.count else e;
    if (col.best.count() == 0) return error.EmptyRepo;
    _ = try col.build(ctx.io, try dbPath(ctx, r.name));
    try Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = try ctx.path("{s}/stamp", .{work}), .data = try ctx.path("{s} {d}", .{ &st.hash, col.best.count() }) });
    return col.best.count();
}

const Stamp = struct {
    ctx: *const Ctx,
    r: Repo,
    work: []const u8,
    hash: [64]u8 = undefined,
    count: usize = 0,

    fn check(self: *Stamp, signed: []const u8) !void {
        var h = std.crypto.hash.sha2.Sha256.init(.{});
        for ([_][]const u8{ db_sig, @tagName(self.r.kind), self.r.url, self.r.suite, self.r.components, signed }) |part| {
            h.update(part);
            h.update(sep);
        }
        var d: [32]u8 = undefined;
        h.final(&d);
        self.hash = std.fmt.bytesToHex(d, .lower);
        const old = Io.Dir.cwd().readFileAlloc(self.ctx.io, try self.ctx.path("{s}/stamp", .{self.work}), self.ctx.arena, .limited(256)) catch return;
        if (!mem.startsWith(u8, old, &self.hash) or old.len < 66) return;
        if (dbmod.Db.open(self.ctx.io, try dbPath(self.ctx, self.r.name), db_sig) == null) return;
        self.count = std.fmt.parseInt(usize, old[65..], 10) catch return;
        return error.Unchanged;
    }
};

pub fn verifyRelease(gpa: Allocator, ring: []const u8, inrelease: []const u8, now: i64) ![]const u8 {
    const buf = try gpa.alloc(u8, inrelease.len);
    const c = pgp.cleartext(buf, inrelease) catch return error.BadSignature;
    pgp.verify(ring, c.sig, c.text, now) catch return error.BadSignature;
    return c.text;
}

pub fn checkFresh(rel: apt.Release, now: i64) !void {
    if (rel.valid_until.len == 0) return;
    const until = apt.parseDate(rel.valid_until) orelse return error.BadRelease;
    if (until < now) return error.ExpiredRelease;
}

fn syncDeb(ctx: *const Ctx, r: Repo, ring: []const u8, now: i64, work: []const u8, col: *Collect, st: *Stamp) !void {
    const base = try ctx.path("{s}/dists/{s}", .{ mem.trimEnd(u8, r.url, "/"), r.suite });
    const text = blk: {
        const inrel = try ctx.path("{s}/InRelease", .{work});
        if (fetchIndex(ctx, try ctx.path("{s}/InRelease", .{base}), inrel, 64 << 20, cachedIndex(ctx, r, inrel))) |raw| {
            break :blk try verified(ctx, inrel, ring, raw, now);
        } else |_| {}
        const rel = try ctx.path("{s}/Release", .{work});
        const raw = try fetchIndex(ctx, try ctx.path("{s}/Release", .{base}), rel, 64 << 20, cachedIndex(ctx, r, rel));
        const sig = try keyring(ctx.arena, try fetchMem(ctx, try ctx.path("{s}/Release.gpg", .{base}), try ctx.path("{s}/Release.gpg", .{work}), 1 << 20));
        pgp.verify(ring, sig, raw, now) catch {
            Io.Dir.cwd().deleteFile(ctx.io, rel) catch {};
            return error.BadSignature;
        };
        break :blk raw;
    };
    const rel = try apt.parseRelease(ctx.arena, text);
    try checkFresh(rel, now);
    try st.check(text);
    const arches = [_][]const u8{ apt.archOf(machine), "all" };
    var comps = mem.tokenizeScalar(u8, r.components, ' ');
    while (comps.next()) |comp| {
        var found = false;
        for (arches) |a| {
            const idx = for ([_][]const u8{ ".xz", ".gz", "" }) |ext| {
                if (rel.find(try ctx.path("{s}/binary-{s}/Packages{s}", .{ comp, a, ext }))) |i| break i;
            } else continue;
            found = true;
            const dest = try ctx.path("{s}/{s}", .{ work, try mem.replaceOwned(u8, ctx.arena, idx.path, "/", "_") });
            try fetchChecked(ctx, try ctx.path("{s}/{s}", .{ base, idx.path }), dest, if (idx.sha512.len > 0) idx.sha512 else idx.sha256, idx.size);
            const raw = try Io.Dir.cwd().readFileAlloc(ctx.io, dest, ctx.arena, .limited(1 << 30));
            const plain = try decompress(ctx.arena, raw);
            var it: apt.Stanzas = .{ .text = plain };
            while (it.next()) |s| {
                const p = apt.pkg(s) orelse continue;
                if (!mem.eql(u8, p.arch, a) and !mem.eql(u8, p.arch, "all")) continue;
                const deps = if (p.pre_depends.len > 0 and p.depends.len > 0) try ctx.path("{s}, {s}", .{ p.pre_depends, p.depends }) else if (p.pre_depends.len > 0) p.pre_depends else p.depends;
                try col.add(.{ .rec = .{ .repo = r.name, .kind = .deb, .name = p.name, .version = p.version, .arch = p.arch, .url = try joinUrl(ctx.arena, r.url, p.filename), .sha256 = p.sha256, .size = p.size, .desc = p.desc, .deps = deps }, .keys = try debProvides(ctx.arena, p) });
            }
        }
        if (!found) {
            note(ctx, true, "{s}: the signed index lists no packages for {s} on {s}", .{ r.name, comp, apt.archOf(machine) });
            return error.MissingIndex;
        }
    }
}

fn syncRpm(ctx: *const Ctx, r: Repo, ring: []const u8, now: i64, work: []const u8, col: *Collect, st: *Stamp) !void {
    const mdp = try ctx.path("{s}/repomd.xml", .{work});
    const raw = try fetchIndex(ctx, try joinUrl(ctx.arena, r.url, "repodata/repomd.xml"), mdp, 16 << 20, cachedIndex(ctx, r, mdp));
    if (fetchMem(ctx, try joinUrl(ctx.arena, r.url, "repodata/repomd.xml.asc"), try ctx.path("{s}/repomd.xml.asc", .{work}), 1 << 20)) |asc| {
        pgp.verify(ring, try keyring(ctx.arena, asc), raw, now) catch {
            Io.Dir.cwd().deleteFile(ctx.io, mdp) catch {};
            return error.BadSignature;
        };
    } else |_| note(ctx, false, "{s} doesn't sign its index, so every package's own signature is checked before install", .{r.name});
    try st.check(raw);
    const primary = try dnf.parseRepomd(raw, "primary");
    const dest = try ctx.path("{s}/primary.xml", .{work});
    try fetchChecked(ctx, try joinUrl(ctx.arena, r.url, primary.href), dest, primary.sha256, primary.size);
    const xml = try decompress(ctx.arena, try Io.Dir.cwd().readFileAlloc(ctx.io, dest, ctx.arena, .limited(1 << 30)));
    var it: dnf.Packages = .{ .xml = xml };
    while (try it.next(ctx.arena)) |p| {
        if (!dnf.archOk(machine, p.arch) or mem.endsWith(u8, p.name, "-debuginfo") or mem.endsWith(u8, p.name, "-debugsource")) continue;
        const version = if (!mem.eql(u8, p.epoch, "0") and p.epoch.len > 0) try ctx.path("{s}:{s}-{s}", .{ p.epoch, p.ver, p.rel }) else try ctx.path("{s}-{s}", .{ p.ver, p.rel });
        var deps: std.ArrayList(u8) = .empty;
        for (p.requires, 0..) |q, i| {
            if (i > 0) try deps.append(ctx.arena, list_sep);
            try deps.appendSlice(ctx.arena, q);
        }
        try col.add(.{ .rec = .{ .repo = r.name, .kind = .rpm, .name = p.name, .version = version, .arch = p.arch, .url = try joinUrl(ctx.arena, r.url, p.href), .sha256 = p.sha256, .size = p.size, .desc = p.summary, .deps = deps.items }, .keys = try rpmProvides(ctx.arena, p) });
    }
}

pub const Opened = struct {
    repo: Repo,
    db: dbmod.Db,

    pub fn get(o: Opened, name: []const u8) ?Rec {
        var buf: [512]u8 = undefined;
        const k = std.fmt.bufPrint(&buf, "name:{s}", .{name}) catch return null;
        return decode(o.repo, name, o.db.get(k) orelse return null);
    }
};

pub fn openAll(ctx: *const Ctx) ![]Opened {
    var out: std.ArrayList(Opened) = .empty;
    var unsynced: std.ArrayList([]const u8) = .empty;
    for (try load(ctx)) |r| {
        const db = dbmod.Db.open(ctx.io, try dbPath(ctx, r.name), db_sig) orelse {
            try unsynced.append(ctx.arena, r.name);
            continue;
        };
        try out.append(ctx.arena, .{ .repo = r, .db = db });
    }
    if (unsynced.items.len > 0) ui.warn("not synced yet: {s} (run: mt repo sync)", .{try mem.join(ctx.arena, ", ", unsynced.items)});
    return out.items;
}

pub fn find(opened: []const Opened, target: []const u8) ?Rec {
    if (mem.findScalar(u8, target, '/')) |slash| {
        for (opened) |o| if (mem.eql(u8, o.repo.name, target[0..slash])) return o.get(target[slash + 1 ..]);
        return null;
    }
    for (opened) |o| if (o.get(target)) |r| return r;
    return null;
}

pub fn names(o: Opened, i: *usize) ?Rec {
    if (i.* == 0) i.* = o.db.lower("name:");
    while (i.* < o.db.len()) {
        const k = o.db.key(i.*);
        if (!mem.startsWith(u8, k, "name:")) return null;
        defer i.* += 1;
        return decode(o.repo, k["name:".len..], o.db.value(i.*)) orelse continue;
    }
    return null;
}

pub fn clausesOf(gpa: Allocator, r: Rec) ![]const pkg.Clause {
    return switch (r.kind) {
        .deb => deb.clauses(gpa, r.deps),
        .rpm => blk: {
            var list: std.ArrayList([]const u8) = .empty;
            var it = mem.tokenizeScalar(u8, r.deps, list_sep);
            while (it.next()) |d| try list.append(gpa, d);
            break :blk rpm.clausesOf(gpa, list.items, &.{});
        },
    };
}

pub fn archNameOf(gpa: Allocator, r: Rec) ![]const u8 {
    return pkg.archName(gpa, r.name);
}

test "config round trip and records" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const repos = try parseConfig(a, "microsoft\tdeb\thttps://packages.microsoft.com/ubuntu/24.04/prod\tnoble\tmain\n# note\nfedora\trpm\thttps://example.invalid/43\t\t\nbad\tzip\tx\n");
    try std.testing.expectEqual(@as(usize, 2), repos.len);
    try std.testing.expectEqual(Kind.rpm, repos[1].kind);
    try std.testing.expectEqualStrings("main", repos[0].components);
    try std.testing.expectEqualStrings(try formatConfig(a, repos), "microsoft\tdeb\thttps://packages.microsoft.com/ubuntu/24.04/prod\tnoble\tmain\nfedora\trpm\thttps://example.invalid/43\t\t\n");
    try std.testing.expect(validName("docker-ce") and !validName("../x") and !validName("") and !validName(".hidden"));

    const rec: Rec = .{ .repo = "fedora", .kind = .rpm, .name = "htop", .version = "3.3.0-5.fc43", .arch = "x86_64", .url = "https://example.invalid/43/Packages/h/htop.rpm", .sha256 = "ab", .size = 10, .desc = "viewer\twith\ttabs", .deps = "libc.so.6()(64bit)\x1elibncursesw.so.6()(64bit)" };
    const back = decode(repos[1], "htop", try encode(a, rec)).?;
    try std.testing.expectEqualStrings("viewer with tabs", back.desc);
    try std.testing.expectEqual(@as(u64, 10), back.size);
    const cl = try clausesOf(a, back);
    try std.testing.expectEqual(@as(usize, 2), cl.len);
    try std.testing.expectEqualStrings("so:libncursesw.so.6", cl[1].alts[0].keys[0]);
    const dr: Rec = .{ .repo = "microsoft", .kind = .deb, .name = "dotnet-sdk-8.0", .version = "8.0.404-1", .arch = "amd64", .url = "", .sha256 = "", .size = 0, .desc = "", .deps = "dotnet-runtime-8.0 (>= 8.0.11), dotnet-targeting-pack-8.0" };
    try std.testing.expectEqual(@as(usize, 2), (try clausesOf(a, dr)).len);
    try std.testing.expectEqualStrings("https://x/a/pool/f.deb", try joinUrl(a, "https://x/a/", "/pool/f.deb"));
    try std.testing.expectError(error.ExpiredRelease, checkFresh(.{ .suite = "", .codename = "", .date = "", .valid_until = "Fri, 02 May 2025 00:00:00 UTC", .files = &.{} }, 1800000000));
    try checkFresh(.{ .suite = "", .codename = "", .date = "", .valid_until = "", .files = &.{} }, 1800000000);
}

test "default repos and the repos file" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const defs = try parseList(a, default_list, .default, "");
    try std.testing.expectEqual(@as(usize, 3), defs.len);
    const fprs = [_][]const u8{ "04B54C3CDCA79751B16BC6B5225629DF75B188BD", "F6ECB3762474EDA9D21B7022871920D1991BC93C", "C6E7F081CF80E13146676E88829B606631645531" };
    for (defs, fprs) |d, f| {
        const sum = try pgp.summary(try keyring(a, d.keydata));
        try std.testing.expectEqualStrings(f, &std.fmt.bytesToHex(sum.fpr, .upper));
    }
    try std.testing.expectEqual(@as(usize, 4), (try pgp.summary(try keyring(a, defs[2].keydata))).keys);
    try std.testing.expectEqualStrings("main universe", defs[1].components);
    try std.testing.expectEqual(Kind.rpm, defs[2].kind);
    const mine = try parseList(a, "# mine\nms apt https://packages.microsoft.com/ubuntu/24.04/prod/ noble main key=ms.asc\nrpmfusion dnf https://x.invalid/os key=/etc/k.asc\n", .file, "/home/u/.config/malta");
    try std.testing.expectEqualStrings("/home/u/.config/malta/ms.asc", mine[0].key);
    try std.testing.expectEqualStrings("https://packages.microsoft.com/ubuntu/24.04/prod", mine[0].url);
    try std.testing.expectEqualStrings("/etc/k.asc", mine[1].key);
    try std.testing.expectError(error.BadRepoLine, parseList(a, "ms apt https://x noble main\n", .file, "/"));
    try std.testing.expectError(error.BadRepoLine, parseList(a, "ms apt https://x noble key=k\n", .file, "/"));
    try std.testing.expectError(error.BadRepoLine, parseList(a, "ms zip https://x key=k\n", .file, "/"));
    var all: std.ArrayList(Repo) = .empty;
    try merge(a, &all, defs);
    try merge(a, &all, try parseList(a, "debian apt https://deb.debian.org/debian bookworm main key=d.asc\n", .file, "/c"));
    try std.testing.expectEqual(@as(usize, 3), all.items.len);
    try std.testing.expectEqualStrings("bookworm", all.items[0].suite);
    try std.testing.expectEqual(From.file, all.items[0].from);
}

test "signed releases from the real Microsoft repo" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const ring = try keyring(a, @embedFile("../core/testdata/pgp/ms.asc"));
    const text = try verifyRelease(a, ring, @embedFile("../core/testdata/pgp/ms-InRelease"), 1795680000);
    const rel = try apt.parseRelease(a, text);
    try std.testing.expect(rel.find("main/binary-amd64/Packages.gz") != null);
    const tampered = try mem.replaceOwned(u8, a, @embedFile("../core/testdata/pgp/ms-InRelease"), "879751", "879752");
    try std.testing.expectError(error.BadSignature, verifyRelease(a, ring, tampered, 1795680000));
    try std.testing.expectError(error.BadSignature, verifyRelease(a, try keyring(a, @embedFile("../core/testdata/pgp/clear.asc")), @embedFile("../core/testdata/pgp/ms-InRelease"), 1795680000));
}

test "latest release discovery" {
    const meta =
        \\Dist: resolute
        \\Version: 26.04.1 LTS
        \\Supported: 1
        \\
        \\Dist: stonking
        \\Version: 26.10
        \\Supported: 1
        \\
        \\Dist: tenacious
        \\Version: 27.04
        \\Supported: 0
        \\
    ;
    try std.testing.expectEqualStrings("stonking", ubuntuSuite(meta).?);
    try std.testing.expect(ubuntuSuite("Dist: x\nVersion: 1\nSupported: 0\n") == null);
    const fedora = "[{\"link\":\".../releases/44/Everything/x86_64/os\"},{\"link\":\".../releases/test/45_Beta/x\"},{\"link\":\".../releases/45/Everything/x86_64/os\"}]";
    try std.testing.expectEqual(@as(u32, 45), fedoraNumber(fedora).?);
    try std.testing.expect(fedoraNumber("no release links") == null);
}

test "a cached index is only trusted once its signature checks out" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const ring = try keyring(a, @embedFile("../core/testdata/pgp/ms.asc"));
    const now = 1795680000;
    const original = @embedFile("../core/testdata/pgp/ms-InRelease");
    var c: Ctx = undefined;
    c.io = std.testing.io;
    c.arena = a;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const path = try std.fmt.allocPrint(std.testing.allocator, ".zig-cache/tmp/{s}/InRelease", .{tmp.sub_path});
    defer std.testing.allocator.free(path);
    const tampered = try mem.replaceOwned(u8, a, original, "Suite: noble", "Suite: nobla");
    try Io.Dir.cwd().writeFile(c.io, .{ .sub_path = path, .data = tampered });
    try std.testing.expectError(error.BadSignature, verified(&c, path, ring, tampered, now));
    try std.testing.expectError(error.FileNotFound, Io.Dir.cwd().statFile(c.io, path, .{}));
    try Io.Dir.cwd().writeFile(c.io, .{ .sub_path = path, .data = original });
    try std.testing.expect((try verified(&c, path, ring, original, now)).len > 0);
}

test {
    std.testing.refAllDecls(@This());
}
