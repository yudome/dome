const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const World = @import("world.zig").World;
const alpmdb = @import("../core/alpmdb.zig");
const aur = @import("../core/aur.zig");
const flatpak = @import("../core/flatpak.zig");
const proc = @import("../run.zig");
const ui = @import("../ui.zig");
const tui = @import("../tui.zig");
const install = @import("install.zig");

const Bg = struct {
    io: std.Io,
    gpa: std.mem.Allocator,
    argv: []const []const u8,
    result: ?proc.Report = null,
    thread: ?std.Thread = null,

    fn work(self: *Bg) void {
        self.result = proc.capture(self.io, self.gpa, self.argv, null, 32 * 1024 * 1024) catch null;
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
    var want_repo = true;
    var want_aur = true;
    var want_flatpak = true;
    var only = false;
    var menu = true;
    for (args) |a| {
        if (std.mem.eql(u8, a, "--repo") or std.mem.eql(u8, a, "--aur") or std.mem.eql(u8, a, "--flatpak")) {
            if (!only) {
                want_repo = false;
                want_aur = false;
                want_flatpak = false;
                only = true;
            }
            if (std.mem.eql(u8, a, "--repo")) want_repo = true;
            if (std.mem.eql(u8, a, "--aur")) want_aur = true;
            if (std.mem.eql(u8, a, "--flatpak")) want_flatpak = true;
        } else if (std.mem.eql(u8, a, "--no-aur")) {
            want_aur = false;
        } else if (std.mem.eql(u8, a, "--no-flatpak")) {
            want_flatpak = false;
        } else if (std.mem.eql(u8, a, "--plain") or std.mem.eql(u8, a, "--no-menu")) {
            menu = false;
        } else if (a.len > 0 and a[0] == '-') {
            ui.err("unknown option for search: {s}", .{a});
            return error.BadArgs;
        } else try terms.append(ctx.arena, a);
    }
    if (terms.items.len == 0) {
        ui.err("what should I search for?  e.g.  malta search firefox", .{});
        return error.BadArgs;
    }
    if (ctx.env.get("MALTA_NO_FLATPAK") != null or !flatpak.available(ctx)) want_flatpak = false;

    var longest = terms.items[0];
    for (terms.items) |t| if (t.len > longest.len) {
        longest = t;
    };

    var aur_bg: Bg = .{ .io = ctx.io, .gpa = ctx.gpa, .argv = &.{} };
    if (want_aur and longest.len >= 2) {
        aur_bg.argv = try aur.curlArgv(ctx.gpa, try aur.searchUrl(ctx.gpa, ctx.aur_url, longest, "name-desc"));
        aur_bg.start();
    } else want_aur = false;
    var fp_bg: Bg = .{ .io = ctx.io, .gpa = ctx.gpa, .argv = &.{} };
    if (want_flatpak) {
        const a = flatpak.searchArgv(terms.items[0]);
        fp_bg.argv = try ctx.gpa.dupe([]const u8, &a);
        fp_bg.start();
    }

    const w = try World.load(ctx);
    var hits: std.ArrayList(Hit) = .empty;
    var n_repo: usize = 0;
    var n_aur: usize = 0;
    var n_fp: usize = 0;

    if (want_repo) {
        var it = w.sync.lines();
        while (it.next()) |line| {
            const p = alpmdb.parseLine(line) orelse continue;
            if (!alpmdb.matches(p, terms.items)) continue;
            n_repo += 1;
            try hits.append(ctx.arena, .{ .source = p.repo, .name = p.name, .version = p.version, .desc = p.desc, .installed = w.local_names.get(p.name) });
        }
    }

    if (want_aur) {
        if (aur_bg.join()) |body| {
            const results: []aur.Pkg = aur.parseResponse(ctx.arena, body) catch &[_]aur.Pkg{};
            std.mem.sort(aur.Pkg, results, {}, struct {
                fn gt(_: void, a: aur.Pkg, b: aur.Pkg) bool {
                    return a.Popularity > b.Popularity;
                }
            }.gt);
            for (results) |p| {
                const ap: alpmdb.Pkg = .{ .name = p.Name, .desc = p.Description orelse "" };
                if (!alpmdb.matches(ap, terms.items)) continue;
                n_aur += 1;
                const extra = try std.fmt.allocPrint(ctx.arena, "(+{d} {d:.2}){s}", .{ p.NumVotes, p.Popularity, if (p.OutOfDate != null) " [out of date]" else "" });
                try hits.append(ctx.arena, .{ .source = "aur", .name = p.Name, .version = p.Version, .desc = p.Description orelse "", .installed = w.local_names.get(p.Name), .extra = extra });
            }
        } else ui.warn("couldn't reach the AUR, showing repo results only", .{});
    }

    if (want_flatpak) {
        if (fp_bg.join()) |body| {
            const apps = flatpak.parseColumns(ctx.arena, body, true) catch &.{};
            for (apps) |a| {
                n_fp += 1;
                const desc = try std.fmt.allocPrint(ctx.arena, "{s}{s}{s}", .{ a.name, if (a.desc.len > 0) " - " else "", a.desc });
                try hits.append(ctx.arena, .{ .source = "flatpak", .name = a.id, .version = a.version, .desc = desc });
            }
        }
    }

    const total = n_repo + n_aur + n_fp;
    if (total == 0) {
        ui.warn("nothing found for \"{s}\"", .{terms.items[0]});
        return error.NotFound;
    }

    if (menu and tui.available(ctx)) {
        const items = try ctx.arena.alloc(tui.Item, hits.items.len);
        for (hits.items, items) |h, *it| it.* = .{
            .label = h.name,
            .tag = h.source,
            .tag_color = if (std.mem.eql(u8, h.source, "aur")) 3 else if (std.mem.eql(u8, h.source, "flatpak")) 4 else 6,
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
    for (hits.items) |h| printEntry(&out, h.source, h.name, h.version, h.desc, h.installed, h.extra);
    out.flush();
    ui.dim("{d} found (repos {d}, AUR {d}, Flathub {d}). Install with: malta install <name>", .{ total, n_repo, n_aur, n_fp });
}

const Hit = struct {
    source: []const u8,
    name: []const u8,
    version: []const u8,
    desc: []const u8,
    installed: ?alpmdb.Pkg = null,
    extra: ?[]const u8 = null,
};

fn printEntry(out: *Out, source: []const u8, name: []const u8, version: []const u8, desc: []const u8, installed: ?alpmdb.Pkg, extra: ?[]const u8) void {
    const src_style: ui.Style = if (std.mem.eql(u8, source, "aur")) .yellow else if (std.mem.eql(u8, source, "flatpak")) .blue else .cyan;
    out.styled(src_style, source);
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
