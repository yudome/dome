const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const World = @import("world.zig").World;
const aur = @import("../core/aur.zig");
const flatpak = @import("../core/flatpak.zig");
const ui = @import("../ui.zig");

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len == 0) {
        ui.err("which package?  e.g.  malta info firefox", .{});
        return error.BadArgs;
    }
    const w = try World.load(ctx);
    var out = Out.init(ctx.arena);
    var failed = false;

    for (args) |name| {
        if (flatpak.looksLikeAppId(name) and flatpak.available(ctx)) {
            out.flush();
            ctx.run(&.{ "flatpak", "info", name }) catch ctx.run(&.{ "flatpak", "remote-info", flatpak.remote(ctx), name }) catch {
                failed = true;
            };
            continue;
        }
        const inst = w.local_names.get(name);
        const origin = w.origins.get(name);
        if (w.sync_names.get(name)) |p| {
            field(&out, "Name", p.name);
            field(&out, "Version", p.version);
            field(&out, "Source", try ctx.path("repo ({s})", .{p.repo}));
            installedField(&out, ctx, inst);
            field(&out, "Description", p.desc);
            if (p.provides.len > 0) field(&out, "Provides", p.provides);
        } else if (origin != null and origin.?.source == .appimage) {
            field(&out, "Name", name);
            field(&out, "Source", "appimage");
            field(&out, "File", origin.?.path);
        } else {
            const hits = aur.info(ctx, &.{name}) catch &.{};
            if (hits.len == 0 and inst == null) {
                ui.err("'{s}' not found in the repos or the AUR", .{name});
                failed = true;
                continue;
            }
            if (hits.len > 0) {
                const p = hits[0];
                field(&out, "Name", p.Name);
                field(&out, "Version", p.Version);
                field(&out, "Source", "aur");
                installedField(&out, ctx, inst);
                field(&out, "Description", p.Description orelse "");
                field(&out, "Votes", try ctx.path("{d} (popularity {d:.2})", .{ p.NumVotes, p.Popularity }));
                field(&out, "Maintainer", p.Maintainer orelse "none (orphaned)");
                if (p.URL) |u| field(&out, "URL", u);
                if (p.OutOfDate != null) field(&out, "Out of date", "yes, flagged by users");
                if (p.Depends.len > 0) field(&out, "Depends on", try std.mem.join(ctx.arena, " ", p.Depends));
            } else {
                field(&out, "Name", name);
                field(&out, "Version", inst.?.version);
                field(&out, "Source", if (origin) |o| o.source.label() else "foreign (not in repos or AUR)");
                installedField(&out, ctx, inst);
                field(&out, "Description", inst.?.desc);
            }
        }
        out.print("\n", .{});
    }
    out.flush();
    if (failed) return error.NotFound;
}

fn field(out: *Out, key: []const u8, val: []const u8) void {
    out.styled(.bold, key);
    var pad: usize = 12 -| key.len;
    while (pad > 0) : (pad -= 1) out.print(" ", .{});
    out.print(": {s}\n", .{val});
}

fn installedField(out: *Out, ctx: *const Ctx, inst: anytype) void {
    if (inst) |i| {
        field(out, "Installed", ctx.path("yes, {s}{s}", .{ i.version, if (i.as_dep) " (as a dependency)" else "" }) catch "yes");
    } else field(out, "Installed", "no");
}
