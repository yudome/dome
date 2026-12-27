const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const World = @import("world.zig").World;
const alpmdb = @import("../core/alpmdb.zig");
const flatpak = @import("../core/flatpak.zig");
const repos = @import("../repos/repo.zig");
const ui = @import("../ui/mod.zig");

pub const Row = struct { name: []const u8, version: []const u8, source: []const u8, format: []const u8 = "" };

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    var all = false;
    var names_only = false;
    var filter: ?[]const u8 = null;
    var i: usize = 0;
    while (i < args.len) : (i += 1) {
        const a = args[i];
        if (std.mem.eql(u8, a, "--all") or std.mem.eql(u8, a, "-a")) {
            all = true;
        } else if (std.mem.eql(u8, a, "--names") or std.mem.eql(u8, a, "-n")) {
            names_only = true;
        } else if (std.mem.eql(u8, a, "--source") and i + 1 < args.len) {
            i += 1;
            filter = args[i];
        } else if (std.mem.startsWith(u8, a, "--source=")) {
            filter = a["--source=".len..];
        } else if (std.mem.startsWith(u8, a, "--")) {
            filter = a[2..];
        } else {
            ui.err("unknown option for list: {s}", .{a});
            return error.BadArgs;
        }
    }
    if (filter) |f| if (!validSource(ctx, f)) {
        ui.err("nothing installs from '{s}'; try --aur, --flatpak, --repo or a repo name (mt repo list)", .{f});
        return error.BadArgs;
    };

    const w = try World.load(ctx);
    const rows = try collect(ctx, &w, all, filter == null or std.mem.eql(u8, filter.?, "flatpak"));

    var out = Out.init(ctx.arena);
    var shown: usize = 0;
    var width: usize = 0;
    for (rows) |r| if (keep(r, filter)) {
        width = @max(width, r.name.len);
    };
    const fixed = ui.termWidth() >= 64;
    const ver_col: usize = 40;
    const src_col: usize = 56;
    for (rows) |r| {
        if (!keep(r, filter)) continue;
        shown += 1;
        if (names_only) {
            out.print("{s}\n", .{r.name});
            continue;
        }
        out.styled(.bold, r.name);
        const name_pad = if (fixed) (if (r.name.len + 2 >= ver_col) 2 else ver_col - r.name.len) else width - r.name.len + 2;
        out.print("{s:[1]}", .{ "", name_pad });
        const version = if (r.version.len > 0) r.version else "-";
        out.styled(.green, version);
        if (fixed) {
            const col = @max(r.name.len + name_pad, ver_col) + version.len;
            out.print("{s:[1]}", .{ "", if (col + 2 >= src_col) 2 else src_col - col });
        } else {
            out.print("  ", .{});
        }
        out.styled(ui.sourceStyle(r.source), r.source);
        out.print("\n", .{});
    }
    out.flush();
    if (!names_only) ui.dim("{d} packages{s}", .{ shown, if (all) "" else " (installed by you; --all to include dependencies)" });
}

pub fn collect(ctx: *const Ctx, w: *const World, all: bool, with_flatpak: bool) ![]Row {
    var rows: std.ArrayList(Row) = .empty;
    var it = w.local.lines();
    while (it.next()) |line| {
        const p = alpmdb.parseLine(line) orelse continue;
        if (p.as_dep and !all) continue;
        const format = if (w.origins.get(p.name)) |e| e.source.label() else "";
        try rows.append(ctx.arena, .{ .name = p.name, .version = p.version, .source = w.sourceOf(p.name), .format = format });
    }
    for (w.origins.entries.items) |e| if (e.source == .appimage) {
        try rows.append(ctx.arena, .{ .name = e.name, .version = e.version, .source = "appimage", .format = "appimage" });
    };
    if (with_flatpak and ctx.env.get("MALTA_NO_FLATPAK") == null) {
        for (try flatpak.list(ctx)) |a| try rows.append(ctx.arena, .{ .name = a.id, .version = a.version, .source = "flatpak", .format = "flatpak" });
    }
    std.mem.sort(Row, rows.items, {}, struct {
        fn lt(_: void, a: Row, b: Row) bool {
            return std.mem.order(u8, a.name, b.name) == .lt;
        }
    }.lt);
    return rows.items;
}

fn keep(r: Row, filter: ?[]const u8) bool {
    const f = filter orelse return true;
    if (std.mem.eql(u8, f, "repo")) return !isNonRepo(r.source);
    return std.mem.eql(u8, r.source, f) or std.mem.eql(u8, r.format, f);
}

fn isNonRepo(s: []const u8) bool {
    const non = [_][]const u8{ "aur", "flatpak", "appimage", "deb", "rpm", "pkg", "foreign" };
    for (non) |n| if (std.mem.eql(u8, s, n)) return true;
    return false;
}

fn validSource(ctx: *const Ctx, f: []const u8) bool {
    const builtin = [_][]const u8{ "repo", "aur", "flatpak", "appimage", "deb", "rpm", "pkg", "foreign" };
    for (builtin) |s| if (std.mem.eql(u8, s, f)) return true;
    for (repos.load(ctx) catch return false) |r| if (std.mem.eql(u8, r.name, f)) return true;
    return false;
}
