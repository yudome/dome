const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;
const files = @import("files.zig");
const mf = @import("manifest.zig");
const ui = @import("../ui/mod.zig");

pub const Source = enum {
    nixpkgs,
    flathub,

    pub fn scope(self: Source) []const u8 {
        return if (self == .nixpkgs) "user" else "system";
    }
};

pub const Hit = struct {
    name: []const u8,
    version: []const u8,
    description: []const u8,
    source: Source,
};

pub const Index = struct {
    nix: []const u8 = "",
    flathub: []const u8 = "",

    fn text(self: Index, s: Source) []const u8 {
        return if (s == .nixpkgs) self.nix else self.flathub;
    }

    pub fn find(self: Index, s: Source, name: []const u8) ?Hit {
        var it = std.mem.tokenizeScalar(u8, self.text(s), '\n');
        while (it.next()) |line| if (line.len > name.len and line[name.len] == '\t' and std.mem.startsWith(u8, line, name)) return parseLine(line, s);
        return null;
    }

    pub fn search(self: Index, arena: std.mem.Allocator, terms: []const []const u8, only: ?Source) ![]Hit {
        var longest = terms[0];
        for (terms) |t| if (t.len > longest.len) {
            longest = t;
        };
        var hits: std.ArrayList(Ranked) = .empty;
        for (std.enums.values(Source)) |s| {
            if (only) |o| if (o != s) continue;
            const body = self.text(s);
            var pos: usize = 0;
            while (findFold(body, pos, longest)) |at| {
                const start = if (std.mem.findScalarLast(u8, body[0..at], '\n')) |n| n + 1 else 0;
                const end = std.mem.findScalarPos(u8, body, at, '\n') orelse body.len;
                pos = end;
                const hit = parseLine(body[start..end], s) orelse continue;
                for (terms) |t| {
                    if (findFold(hit.name, 0, t) == null and findFold(hit.description, 0, t) == null) break;
                } else try hits.append(arena, .{ .hit = hit, .rank = rank(hit, terms) });
            }
        }
        std.mem.sort(Ranked, hits.items, {}, Ranked.before);
        const out = try arena.alloc(Hit, hits.items.len);
        for (hits.items, out) |h, *o| o.* = h.hit;
        return out;
    }

    pub fn closest(self: Index, s: Source, name: []const u8) ?[]const u8 {
        var best: ?[]const u8 = null;
        var limit: usize = @min(3, name.len / 3);
        var it = std.mem.tokenizeScalar(u8, self.text(s), '\n');
        while (it.next()) |line| {
            const other = line[0 .. std.mem.findScalar(u8, line, '\t') orelse continue];
            const last = if (s == .flathub) other[if (std.mem.findScalarLast(u8, other, '.')) |d| d + 1 else 0..] else other;
            const d = distance(name, last, limit) orelse continue;
            if (best != null and d == limit and other.len >= best.?.len) continue;
            best = other;
            limit = d;
        }
        return best;
    }
};

const Ranked = struct {
    hit: Hit,
    rank: u8,

    fn before(_: void, a: Ranked, b: Ranked) bool {
        if (a.rank != b.rank) return a.rank < b.rank;
        if (a.hit.name.len != b.hit.name.len) return a.hit.name.len < b.hit.name.len;
        return std.mem.order(u8, a.hit.name, b.hit.name) == .lt;
    }
};

fn rank(hit: Hit, terms: []const []const u8) u8 {
    const name = if (hit.source == .flathub) hit.name[if (std.mem.findScalarLast(u8, hit.name, '.')) |d| d + 1 else 0..] else hit.name;
    if (terms.len == 1 and std.ascii.eqlIgnoreCase(name, terms[0])) return 0;
    if (std.ascii.startsWithIgnoreCase(name, terms[0])) return 1;
    for (terms) |t| if (findFold(name, 0, t) == null) return 3;
    return 2;
}

fn parseLine(line: []const u8, source: Source) ?Hit {
    var f = std.mem.splitScalar(u8, line, '\t');
    return .{ .name = f.next() orelse return null, .version = f.next() orelse return null, .description = f.rest(), .source = source };
}

fn nixPath(ctx: *const Ctx) ![]const u8 {
    return files.real(ctx, try ctx.path("{s}/nixpkgs", .{ctx.etc})) orelse {
        ui.err("{s}/nixpkgs is missing, so there is no pinned package set", .{ctx.etc});
        return error.Failed;
    };
}

fn nixFile(ctx: *const Ctx, pin: []const u8) ![]const u8 {
    return ctx.path("{s}/nixpkgs-{s}.tsv", .{ ctx.cache_dir, std.fs.path.basename(pin) });
}

pub fn cached(ctx: *const Ctx) !Index {
    const pin = files.real(ctx, try ctx.path("{s}/nixpkgs", .{ctx.etc})) orelse return .{};
    return .{
        .nix = try files.read(ctx, try nixFile(ctx, pin)) orelse "",
        .flathub = try files.read(ctx, try ctx.path("{s}/flathub.tsv", .{ctx.cache_dir})) orelse "",
    };
}

pub fn load(ctx: *const Ctx, only: ?Source) !Index {
    var idx: Index = .{};
    if (only != .flathub) idx.nix = try loadNix(ctx);
    if (only != .nixpkgs) idx.flathub = try loadFlathub(ctx);
    return idx;
}

fn loadNix(ctx: *const Ctx) ![]const u8 {
    const pin = try nixPath(ctx);
    const path = try nixFile(ctx, pin);
    if (try files.read(ctx, path)) |text| return text;
    ui.info("making the package list for this nixpkgs; this happens once per update and can take a minute", .{});
    const r = try ctx.capture(try ctx.nix(&.{ "search", "--json", try ctx.path("path:{s}", .{pin}), "^" }));
    if (r.code != 0) {
        ui.err("nix search failed: {s}", .{lastLine(r.stderr)});
        return error.Failed;
    }
    const text = try convert(ctx.arena, r.stdout);
    try dropOld(ctx);
    try files.write(ctx, path, text);
    return text;
}

fn dropOld(ctx: *const Ctx) !void {
    try Io.Dir.cwd().createDirPath(ctx.io, ctx.cache_dir);
    var dir = try Io.Dir.cwd().openDir(ctx.io, ctx.cache_dir, .{ .iterate = true });
    defer dir.close(ctx.io);
    var it = dir.iterate();
    while (try it.next(ctx.io)) |e| {
        if (!std.mem.startsWith(u8, e.name, "nixpkgs-") or !std.mem.endsWith(u8, e.name, ".tsv")) continue;
        dir.deleteFile(ctx.io, e.name) catch |err| if (err != error.FileNotFound) return err;
    }
}

fn convert(arena: std.mem.Allocator, json: []const u8) ![]const u8 {
    const Entry = struct { version: []const u8 = "", description: []const u8 = "" };
    const all = try std.json.parseFromSliceLeaky(std.json.ArrayHashMap(Entry), arena, json, .{ .ignore_unknown_fields = true });
    var out: Io.Writer.Allocating = try .initCapacity(arena, json.len / 2);
    var it = all.map.iterator();
    while (it.next()) |e| {
        var parts = std.mem.splitScalar(u8, e.key_ptr.*, '.');
        _ = parts.next();
        _ = parts.next();
        const name = parts.rest();
        if (!mf.validPackage(name)) continue;
        try row(&out.writer, name, e.value_ptr.version, e.value_ptr.description);
    }
    return out.written();
}

fn row(w: *Io.Writer, name: []const u8, version: []const u8, description: []const u8) !void {
    try w.print("{s}\t", .{name});
    try plain(w, version);
    try w.writeByte('\t');
    try plain(w, description);
    try w.writeByte('\n');
}

fn plain(w: *Io.Writer, s: []const u8) !void {
    for (s) |c| try w.writeByte(if (c < 0x20 or c == 0x7f) ' ' else c);
}

const day = 24 * 60 * 60;

fn loadFlathub(ctx: *const Ctx) ![]const u8 {
    const path = try ctx.path("{s}/flathub.tsv", .{ctx.cache_dir});
    const st: ?Io.Dir.Stat = Io.Dir.cwd().statFile(ctx.io, path, .{}) catch null;
    const old = try files.read(ctx, path) orelse "";
    const now = Io.Timestamp.now(ctx.io, .real).toSeconds();
    if (st) |s| if (now - s.mtime.toSeconds() < day) return old;
    if (ctx.which("flatpak") == null) return "";
    const r = try ctx.capture(&.{ "flatpak", "search", "--columns=application,version,name,description", "" });
    if (r.code != 0) {
        ui.warn("flatpak search failed: {s}", .{lastLine(r.stderr)});
        return old;
    }
    var out: Io.Writer.Allocating = .init(ctx.arena);
    var it = std.mem.tokenizeScalar(u8, r.stdout, '\n');
    while (it.next()) |line| {
        var f = std.mem.splitScalar(u8, line, '\t');
        const id = f.next().?;
        const version = f.next() orelse continue;
        const name = f.next() orelse continue;
        if (!mf.validFlatpak(id)) continue;
        try row(&out.writer, id, version, try ctx.path("{s}: {s}", .{ name, f.rest() }));
    }
    try files.write(ctx, path, out.written());
    return out.written();
}

fn lastLine(s: []const u8) []const u8 {
    const t = std.mem.trimEnd(u8, s, " \n");
    return t[if (std.mem.findScalarLast(u8, t, '\n')) |n| n + 1 else 0..];
}

fn findFold(hay: []const u8, start: usize, needle: []const u8) ?usize {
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

fn distance(a: []const u8, b: []const u8, limit: usize) ?usize {
    if (a.len > 63 or b.len > 63) return null;
    if (@max(a.len, b.len) - @min(a.len, b.len) > limit) return null;
    var table: [3][64]usize = undefined;
    for (0..b.len + 1) |j| table[0][j] = j;
    for (a, 0..) |ca, i| {
        const cur = &table[(i + 1) % 3];
        const prev = &table[i % 3];
        cur[0] = i + 1;
        for (b, 0..) |cb, j| {
            const same = std.ascii.toLower(ca) == std.ascii.toLower(cb);
            cur[j + 1] = @min(prev[j + 1] + 1, cur[j] + 1, prev[j] + @intFromBool(!same));
            if (i > 0 and j > 0 and std.ascii.toLower(ca) == std.ascii.toLower(b[j - 1]) and std.ascii.toLower(a[i - 1]) == std.ascii.toLower(cb))
                cur[j + 1] = @min(cur[j + 1], table[(i + 2) % 3][j - 1] + 1);
        }
    }
    const d = table[a.len % 3][b.len];
    return if (d <= limit) d else null;
}

const testing = std.testing;
const sample: Index = .{
    .nix = "firefox\t133\tA web browser\nfirejail\t0.9\tSandbox\nlibreoffice\t24\tOffice suite with a browser\nGimp3\t3\timage\n",
    .flathub = "org.gimp.GIMP\t3.2\tGIMP: Image editor\norg.mozilla.firefox\t133\tFirefox: Browser\n",
};

test "search joins sources and puts names first" {
    var arena: std.heap.ArenaAllocator = .init(testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const hits = try sample.search(a, &.{"browser"}, null);
    try testing.expectEqual(3, hits.len);
    const fox = try sample.search(a, &.{"FIREFOX"}, null);
    try testing.expectEqualStrings("firefox", fox[0].name);
    try testing.expectEqual(Source.flathub, fox[1].source);
    try testing.expectEqual(1, (try sample.search(a, &.{ "office", "browser" }, null)).len);
    try testing.expectEqual(0, (try sample.search(a, &.{"fox"}, .flathub)).len -| 1);
}

test "find and closest" {
    try testing.expectEqualStrings("0.9", sample.find(.nixpkgs, "firejail").?.version);
    try testing.expect(sample.find(.nixpkgs, "fire") == null);
    try testing.expectEqualStrings("firefox", sample.closest(.nixpkgs, "firefix").?);
    try testing.expectEqualStrings("firefox", sample.closest(.nixpkgs, "fierfox").?);
    try testing.expectEqualStrings("org.gimp.GIMP", sample.closest(.flathub, "gmip").?);
    try testing.expect(sample.closest(.nixpkgs, "nothing-like-it") == null);
}

test convert {
    var arena: std.heap.ArenaAllocator = .init(testing.allocator);
    defer arena.deinit();
    const text = try convert(arena.allocator(), "{\"legacyPackages.x86_64-linux.nerd-fonts.meslo-lg\":{\"pname\":\"x\",\"version\":\"1\",\"description\":\"a\\tb\\n\\u001b[31m\"}}");
    try testing.expectEqualStrings("nerd-fonts.meslo-lg\t1\ta b  [31m\n", text);
}
