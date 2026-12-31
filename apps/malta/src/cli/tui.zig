const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const index = @import("../core/index.zig");
const ui = @import("../ui/mod.zig");
const screen = @import("../tui/screen.zig");
const show = @import("show.zig");
const packages = @import("packages.zig");

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len > 0) return packages.bad("tui takes no arguments", .{});
    if (!screen.available(ctx)) return packages.bad("mt tui needs an interactive terminal", .{});
    var tabs = [_]screen.Tab{
        .{ .name = "Installed", .action = "uninstall", .empty = "nothing installed through malta yet" },
        .{ .name = "Search", .action = "install", .empty = "search nixpkgs and Flathub", .remote = true },
    };
    var b: screen.Browser = .{ .tabs = &tabs };
    defer b.query.deinit(ctx.gpa);
    defer b.view.deinit(ctx.gpa);
    const idx = try index.load(ctx, null);
    while (true) {
        tabs[0].items = try show.items(ctx);
        for (tabs[1].items) |*it| it.on = false;

        var s: screen.Session = undefined;
        try s.open(ctx);
        const act = while (true) switch (s.browse(&b) catch |e| {
            s.close();
            return e;
        }) {
            .quit => return s.close(),
            .query => |q| try find(ctx, idx, &b, q),
            .act => |i| break i,
        };
        s.close();

        var names: std.ArrayList([]const u8) = .empty;
        for (tabs[act].items) |it| if (it.on) try names.append(ctx.arena, try ctx.path("{s}/{s}", .{ it.tag, it.label }));
        const done = if (act == 0) packages.uninstall(ctx, names.items) else packages.install(ctx, names.items);
        done catch |e| if (e != error.Failed) ui.err("stopped: {t}", .{e});
        if (!ctx.confirm("back to malta?", .{})) return;
    }
}

fn find(ctx: *const Ctx, idx: index.Index, b: *screen.Browser, q: []const u8) !void {
    const t = &b.tabs[b.tab];
    t.cursor = 0;
    t.top = 0;
    t.items = &.{};
    b.status = "";
    if (q.len < 2) return;
    var terms: std.ArrayList([]const u8) = .empty;
    var it = std.mem.tokenizeScalar(u8, q, ' ');
    while (it.next()) |term| try terms.append(ctx.arena, try ctx.arena.dupe(u8, term));
    t.items = try show.toItems(ctx, try show.find(ctx, idx, terms.items, null));
    b.status = if (t.items.len == 0) try ctx.path("nothing found for \"{s}\"", .{q}) else try ctx.path("{d} found", .{t.items.len});
}
