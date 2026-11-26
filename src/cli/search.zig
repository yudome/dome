const std = @import("std");
const proc = @import("../ctx.zig");
const Ctx = proc.Ctx;
const Out = proc.Out;
const World = @import("world.zig").World;
const Sources = @import("world.zig").Sources;
const alpmdb = @import("../core/alpmdb.zig");
const aur = @import("../core/aur.zig");
const flatpak = @import("../core/flatpak.zig");
const ui = @import("../ui/mod.zig");
const tui = @import("../tui/mod.zig");
const install = @import("install.zig");
const repos = @import("../repos/repo.zig");

const Bg = struct {
    io: std.Io,
    gpa: std.mem.Allocator,
    argv: []const []const u8,
    result: ?proc.Report = null,
    thread: ?std.Thread = null,

    fn work(self: *Bg) void {
        self.result = proc.runCapture(self.io, self.gpa, self.argv, null, 32 * 1024 * 1024) catch null;
    }

    fn start(self: *Bg) void {
        self.thread = std.Thread.spawn(.{}, work, .{self}) catch blk: {
            self.work();
            break :blk null;
        };
    }

    fn join(self: *Bg) ?[]const u8 {
        if (self.thread) |t| t.join();
        const r = self.result orelse return null;
        if (r.code != 0) return null;
        return r.stdout;
    }
};

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    var terms: std.ArrayList([]const u8) = .empty;
    var want: Sources = .{};
    var menu = true;
    for (args) |a| {
        if (want.parse(a)) {} else if (std.mem.eql(u8, a, "--no-aur")) {
            want.aur = false;
        } else if (std.mem.eql(u8, a, "--no-flatpak")) {
            want.flatpak = false;
        } else if (std.mem.eql(u8, a, "--plain") or std.mem.eql(u8, a, "--no-menu")) {
            menu = false;
        } else if (a.len > 0 and a[0] == '-') {
            ui.err("unknown option for search: {s}", .{a});
            return error.BadArgs;
        } else try terms.append(ctx.arena, a);
    }
    if (terms.items.len == 0) {
        ui.err("what should I search for?  e.g.  mt search firefox", .{});
        return error.BadArgs;
    }
    const f = try find(ctx, terms.items, want);
    if (f.aur_failed) ui.warn("couldn't reach the AUR, showing repo results only", .{});
    const hits = f.hits;
    const n_repo = f.n_repo;
    const n_aur = f.n_aur;
    const n_fp = f.n_fp;

    const total = n_repo + n_aur + n_fp;
    if (total == 0) {
        ui.warn("nothing found for \"{s}\"", .{terms.items[0]});
        return error.NotFound;
    }

    if (menu and tui.available(ctx)) {
        const items = try ctx.arena.alloc(tui.Item, hits.len);
        for (hits, items) |h, *it| it.* = .{
            .label = h.name,
            .tag = h.source,
            .detail = try std.fmt.allocPrint(ctx.arena, "{s}{s}  {s}", .{ h.version, if (h.installed != null) " [installed]" else "", h.desc }),
        };
        const title = try std.fmt.allocPrint(ctx.arena, "malta · search \"{s}\"", .{try std.mem.join(ctx.arena, " ", terms.items)});
        if (try tui.pick(ctx, title, "install", items) == .confirmed) {
            var names: std.ArrayList([]const u8) = .empty;
            for (items) |it| if (it.on) try names.append(ctx.arena, it.label);
            if (names.items.len > 0) return install.run(ctx, names.items);
        }
    }

    var out = Out.init(ctx.arena);
    for (hits) |h| printEntry(&out, h.source, h.name, h.version, h.desc, h.installed, h.extra);
    out.flush();
    ui.dim("    {d} found (repos {d}, AUR {d}, Flathub {d}). Install with: mt install <name>", .{ total, n_repo, n_aur, n_fp });
}

pub const Found = struct { hits: []Hit, n_repo: usize, n_aur: usize, n_fp: usize, aur_failed: bool };

pub fn find(ctx: *const Ctx, terms: []const []const u8, want_in: Sources) !Found {
    var want = want_in;
    if (ctx.env.get("MALTA_NO_FLATPAK") != null or !flatpak.available(ctx)) want.flatpak = false;

    var longest = terms[0];
    for (terms) |t| if (t.len > longest.len) {
        longest = t;
    };

    const aur_idx = if (want.aur) aur.loadIndex(ctx) else null;
    if (want.aur) aur.refreshInBackground(ctx);
    var aur_bg: Bg = .{ .io = ctx.io, .gpa = ctx.gpa, .argv = &.{} };
    if (want.aur and aur_idx == null and longest.len >= 2) {
        aur_bg.argv = try aur.curlArgv(ctx.gpa, try aur.searchUrl(ctx.gpa, ctx.aur_url, longest, "name-desc"));
        aur_bg.start();
    } else if (aur_idx == null) want.aur = false;
    const fp_idx = if (want.flatpak) flatpak.loadIndex(ctx) else null;
    var fp_bg: Bg = .{ .io = ctx.io, .gpa = ctx.gpa, .argv = &.{} };
    if (want.flatpak and fp_idx == null) {
        const a = flatpak.searchArgv(terms[0]);
        fp_bg.argv = try ctx.gpa.dupe([]const u8, &a);
        fp_bg.start();
    }

    const w = try World.load(ctx);
    var hits: std.ArrayList(Hit) = .empty;
    var n_repo = if (want.repo) try scan(ctx, &hits, w.sync, terms, longest, &w) else 0;
    if (want.repo) for (try repos.openAll(ctx)) |o| {
        var it: usize = 0;
        while (repos.names(o, &it)) |r| {
            if (!alpmdb.matches(.{ .name = r.name, .desc = r.desc }, terms)) continue;
            n_repo += 1;
            try hits.append(ctx.arena, .{ .source = r.repo, .name = r.name, .version = r.version, .desc = r.desc, .installed = w.local.get(r.name) });
        }
    };
    var n_aur: usize = 0;
    var n_fp: usize = 0;
    var aur_failed = false;

    if (aur_idx) |idx| {
        n_aur = try scan(ctx, &hits, idx, terms, longest, &w);
    } else if (want.aur) {
        if (aur_bg.join()) |body| {
            const results: []aur.Pkg = aur.parseResponse(ctx.arena, body) catch &[_]aur.Pkg{};
            std.mem.sort(aur.Pkg, results, {}, struct {
                fn gt(_: void, a: aur.Pkg, b: aur.Pkg) bool {
                    return a.Popularity > b.Popularity;
                }
            }.gt);
            for (results) |p| {
                const ap: alpmdb.Pkg = .{ .name = p.Name, .desc = p.Description orelse "" };
                if (!alpmdb.matches(ap, terms)) continue;
                n_aur += 1;
                const extra = try std.fmt.allocPrint(ctx.arena, "(+{d} {d:.2}){s}", .{ p.NumVotes, p.Popularity, if (p.OutOfDate != null) " [out of date]" else "" });
                try hits.append(ctx.arena, .{ .source = "aur", .name = p.Name, .version = p.Version, .desc = p.Description orelse "", .installed = w.local.get(p.Name), .extra = extra });
            }
        } else aur_failed = true;
    }

    if (fp_idx) |idx| {
        n_fp = try scan(ctx, &hits, idx, terms, longest, &w);
    } else if (want.flatpak) {
        if (fp_bg.join()) |body| {
            const apps = flatpak.parseColumns(ctx.arena, body, true) catch &.{};
            for (apps) |a| {
                n_fp += 1;
                const desc = try std.fmt.allocPrint(ctx.arena, "{s}{s}{s}", .{ a.name, if (a.desc.len > 0) " - " else "", a.desc });
                try hits.append(ctx.arena, .{ .source = "flatpak", .name = a.id, .version = a.version, .desc = desc });
            }
        }
    }

    return .{ .hits = hits.items, .n_repo = n_repo, .n_aur = n_aur, .n_fp = n_fp, .aur_failed = aur_failed };
}

fn scan(ctx: *const Ctx, hits: *std.ArrayList(Hit), idx: alpmdb.Index, terms: []const []const u8, longest: []const u8, w: *const World) !usize {
    const body = idx.lines().rest();
    const is_aur = std.mem.startsWith(u8, body, "aur\t");
    const is_fp = std.mem.startsWith(u8, body, "flatpak\t");
    var n: usize = 0;
    var pos: usize = 0;
    while (alpmdb.findFold(body, pos, longest)) |at| {
        const b = alpmdb.lineBounds(body, at);
        pos = b[1] + 1;
        const p = alpmdb.parseLine(body[b[0]..b[1]]) orelse continue;
        if (!alpmdb.matches(p, terms)) continue;
        n += 1;
        try hits.append(ctx.arena, .{ .source = p.repo, .name = p.name, .version = p.version, .desc = p.desc, .installed = if (is_fp) null else w.local.get(p.name), .extra = if (is_aur) p.provides else null });
    }
    return n;
}

pub const Hit = struct {
    source: []const u8,
    name: []const u8,
    version: []const u8,
    desc: []const u8,
    installed: ?alpmdb.Pkg = null,
    extra: ?[]const u8 = null,
};

fn printEntry(out: *Out, source: []const u8, name: []const u8, version: []const u8, desc: []const u8, installed: ?alpmdb.Pkg, extra: ?[]const u8) void {
    out.styled(ui.sourceStyle(source), source);
    out.print("/", .{});
    out.styled(.bold, name);
    out.print(" ", .{});
    out.styled(.green, version);
    if (extra) |e| {
        out.print(" ", .{});
        out.styled(.dim, e);
    }
    if (installed) |i| {
        if (std.mem.eql(u8, i.version, version) or version.len == 0) {
            out.styled(.cyan, " [installed]");
        } else {
            out.print(" ", .{});
            out.styled(.cyan, "[installed: ");
            out.styled(.cyan, i.version);
            out.styled(.cyan, "]");
        }
    }
    out.print("\n    {s}\n", .{desc});
}
