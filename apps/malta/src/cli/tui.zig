const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const World = @import("world.zig").World;
const ui = @import("../ui/mod.zig");
const tui = @import("../tui/mod.zig");
const search = @import("search.zig");
const update = @import("update.zig");
const remove = @import("remove.zig");
const install = @import("install.zig");
const list = @import("list.zig");

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len > 0) {
        ui.err("tui takes no arguments", .{});
        return error.BadArgs;
    }
    if (!tui.available(ctx)) {
        ui.err("mt tui needs an interactive terminal", .{});
        return error.BadArgs;
    }
    var tabs = [_]tui.Tab{
        .{ .name = "Updates", .action = "update", .empty = "everything is up to date (as of your last sync)" },
        .{ .name = "Installed", .action = "remove", .empty = "nothing installed" },
        .{ .name = "Search", .action = "install", .empty = "search repos, AUR and Flathub", .remote = true },
    };
    var b: tui.Browser = .{ .tabs = &tabs };
    defer b.query.deinit(ctx.gpa);
    defer b.view.deinit(ctx.gpa);
    while (true) {
        ui.info("loading packages", .{});
        var w = try World.load(ctx);
        tabs[0].items = try update.toItems(ctx, (try update.pending(ctx, &w, .{ .aur = true })).ups);
        for (tabs[0].items) |*it| it.on = false;
        const rows = try list.collect(ctx, &w, false, true);
        tabs[1].items = try ctx.arena.alloc(tui.Item, rows.len);
        for (rows, tabs[1].items) |r, *it| it.* = .{ .label = r.name, .tag = r.source, .detail = r.version };
        for (tabs[2].items) |*it| it.on = false;

        var s: tui.Session = undefined;
        try s.open(ctx);
        const act = while (true) switch (try s.browse(&b)) {
            .quit => {
                s.close();
                return;
            },
            .query => |q| try find(ctx, &s, &b, q),
            .act => |i| break i,
        };
        s.close();

        var names: std.ArrayList([]const u8) = .empty;
        for (tabs[act].items) |it| if (it.on) try names.append(ctx.arena, it.label);
        const r = switch (act) {
            0 => update.only(ctx, names.items),
            1 => remove.run(ctx, names.items),
            else => install.run(ctx, names.items),
        };
        r catch |e| ui.warn("stopped: {s}", .{@errorName(e)});
        if (!ctx.confirm("back to malta?", .{}, true)) return;
    }
}

fn find(ctx: *const Ctx, s: *tui.Session, b: *tui.Browser, q: []const u8) !void {
    const t = &b.tabs[b.tab];
    t.cursor = 0;
    t.top = 0;
    if (q.len < 2) {
        t.items = &.{};
        b.status = "";
        return;
    }
    b.status = "searching…";
    try s.paint(b);
    var terms: std.ArrayList([]const u8) = .empty;
    var it = std.mem.tokenizeScalar(u8, q, ' ');
    while (it.next()) |term| try terms.append(ctx.arena, try ctx.arena.dupe(u8, term));
    const f = try search.find(ctx, terms.items, .{});
    t.items = try ctx.arena.alloc(tui.Item, f.hits.len);
    for (f.hits, t.items) |h, *item| item.* = .{
        .label = h.name,
        .tag = h.source,
        .detail = try std.fmt.allocPrint(ctx.arena, "{s}{s}  {s}", .{ h.version, if (h.installed != null) " [installed]" else "", h.desc }),
    };
    b.status = if (f.aur_failed)
        "couldn't reach the AUR, showing repo results only"
    else if (f.hits.len == 0)
        try std.fmt.allocPrint(ctx.arena, "nothing found for \"{s}\"", .{q})
    else
        try std.fmt.allocPrint(ctx.arena, "{d} found (repos {d}, AUR {d}, Flathub {d})", .{ f.hits.len, f.n_repo, f.n_aur, f.n_fp });
}
