const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const writeJson = @import("../ctx.zig").writeJson;
const apply = @import("../core/apply.zig");
const files = @import("../core/files.zig");
const system = @import("../core/system.zig");
const ui = @import("../ui/mod.zig");
const packages = @import("packages.zig");
const bad = packages.bad;

const Policy = struct {
    keepGenerations: u32 = 5,
    keepDays: u32 = 14,
    schedule: []const u8 = "weekly",
    minFree: u64 = 5 * 1024 * 1024 * 1024,
    maxFree: u64 = 20 * 1024 * 1024 * 1024,
    bootEntries: u32 = 10,
    buildCacheGb: u32 = 40,
    vmIdleHours: u32 = 24,
};

fn policy(ctx: *const Ctx) !?Policy {
    const text = try files.read(ctx, "/etc/dome/maintenance.json") orelse return null;
    return std.json.parseFromSliceLeaky(Policy, ctx.arena, text, .{ .ignore_unknown_fields = true }) catch null;
}

fn output(ctx: *const Ctx, argv: []const []const u8, missing: []const u8) []const u8 {
    const r = ctx.capture(argv) catch return missing;
    const text = std.mem.trim(u8, r.stdout, " \r\n");
    return if (r.code == 0 and text.len > 0) text else missing;
}

fn unitState(ctx: *const Ctx, unit: []const u8, property: []const u8) []const u8 {
    return output(ctx, &.{ "systemctl", "show", unit, "-p", property, "--value" }, "unknown");
}

fn bytesText(ctx: *const Ctx, n: u64) ![]const u8 {
    return ctx.path("{d:.1} GiB", .{@as(f64, @floatFromInt(n)) / (1 << 30)});
}

fn countRuns(ctx: *const Ctx, runs: []const u8) !usize {
    var count: usize = 0;
    var dir = Io.Dir.cwd().openDir(ctx.io, runs, .{ .iterate = true }) catch return 0;
    defer dir.close(ctx.io);
    var it = dir.iterate();
    while (try it.next(ctx.io)) |entry| if (entry.kind == .directory) {
        count += 1;
    };
    return count;
}

pub fn storage(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len > 0) return bad("use: mt storage [--json]", .{});
    const pol = try policy(ctx);
    const p = pol orelse Policy{};
    const gens = try apply.generations(ctx, ctx.system_profile, system.active_in_generation);
    const runs = ctx.env.get("DOTFILES_VM_RUNS") orelse try ctx.path("{s}/.local/state/yudae/vms", .{ctx.env.get("HOME") orelse "/root"});
    const rows = [_]struct { name: []const u8, detail: []const u8 }{
        .{ .name = "policy", .detail = if (pol == null) "no /etc/dome/maintenance.json; automatic maintenance is off" else try ctx.path(
            "keep {d} generations / {d} days; {s}; min-free {s}, max-free {s}; boot entries {d}",
            .{ p.keepGenerations, p.keepDays, p.schedule, try bytesText(ctx, p.minFree), try bytesText(ctx, p.maxFree), p.bootEntries },
        ) },
        .{ .name = "filesystem", .detail = output(ctx, &.{ "df", "-h", "/", "/nix" }, "df unavailable") },
        .{ .name = "generations", .detail = if (gens.len == 0) "no system generations" else try ctx.path("{d} system generations, {d} to {d}", .{ gens.len, gens[0].generation, gens[gens.len - 1].generation }) },
        .{ .name = "journal", .detail = output(ctx, &.{ "journalctl", "--disk-usage" }, "journalctl unavailable") },
        .{ .name = "vm artifacts", .detail = try ctx.path("{d} folders in {s}; idle ones expire after {d}h", .{ try countRuns(ctx, runs), runs, p.vmIdleHours }) },
        .{ .name = "build cache", .detail = try ctx.path("~/.cache/dome/buck2, at most {d} GB; nix run .#cache -- stats", .{p.buildCacheGb}) },
        .{ .name = "flatpak", .detail = output(ctx, &.{ "flatpak", "list", "--system", "--columns=application" }, "no system Flatpak apps") },
        .{ .name = "cleanup", .detail = try ctx.path("nh-clean result {s}, last {s}, next {s}", .{ unitState(ctx, "nh-clean.service", "Result"), unitState(ctx, "nh-clean.service", "ExecMainExitTimestamp"), unitState(ctx, "nh-clean.timer", "NextElapseUSecRealtime") }) },
    };
    if (ctx.json) return writeJson(ctx, rows);
    var out: Out = .init(ctx);
    for (rows) |r| {
        try out.styled(.bold, r.name, 14);
        try out.print("{s}\n", .{r.detail});
    }
    try out.flush();
}

fn asRoot(ctx: *const Ctx, argv: []const []const u8) !void {
    try ctx.must(if (ctx.is_root) argv else try std.mem.concat(ctx.arena, []const u8, &.{ &.{"sudo"}, argv }), .{});
}

pub fn clean(ctx: *const Ctx, args: []const []const u8) !void {
    const Part = enum { @"--generations", @"--cache", @"--vms", @"--all" };
    var parts: std.EnumSet(Part) = .empty;
    for (args) |a| parts.insert(std.meta.stringToEnum(Part, a) orelse return bad("use: mt clean [--generations] [--cache] [--vms] [--all] [--dry-run]", .{}));
    if (parts.contains(.@"--all")) parts = .full;
    const p = try policy(ctx) orelse Policy{};
    if (args.len == 0 or parts.contains(.@"--generations")) {
        const base = [_][]const u8{ "nh", "clean", "all", "--keep", try ctx.path("{d}", .{p.keepGenerations}), "--keep-since", try ctx.path("{d}d", .{p.keepDays}) };
        if (ctx.dry_run) {
            const r = try ctx.capture(&(base ++ .{"--dry"}));
            ui.plain("{s}{s}", .{ r.stdout, r.stderr });
            if (r.code != 0) ui.warn("nh could not preview; nothing changed", .{});
        } else {
            if (!ctx.confirm("Remove old generations beyond {d} / {d} days and garbage-collect the store?", .{ p.keepGenerations, p.keepDays })) return;
            try asRoot(ctx, &base);
            ui.success("generation cleanup finished", .{});
        }
    }
    if (parts.contains(.@"--cache")) ui.info("the build cache keeps itself under {d} GB; to empty it: nix run .#cache -- clean", .{p.buildCacheGb});
    if (parts.contains(.@"--vms")) ui.info("disposable VMs expire after {d}h idle; to remove one now: yudae vm destroy NAME", .{p.vmIdleHours});
}

pub fn optimize(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len > 0) return bad("use: mt optimize [--dry-run]", .{});
    if (ctx.dry_run) return ui.info("would run: sudo nix-store --optimise", .{});
    if (!ctx.confirm("Deduplicate identical files in the Nix store? This can take a while.", .{})) return;
    try asRoot(ctx, &.{ "nix-store", "--optimise" });
    ui.success("store optimization finished", .{});
}
