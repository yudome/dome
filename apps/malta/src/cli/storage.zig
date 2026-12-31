const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const writeJson = @import("../ctx.zig").writeJson;
const files = @import("../core/files.zig");
const ui = @import("../ui/mod.zig");
const packages = @import("packages.zig");
const bad = packages.bad;

const Policy = struct {
    enabled: bool = false,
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

fn toolOut(ctx: *const Ctx, args: []const []const u8) ?[]const u8 {
    const r = ctx.capture(args) catch return null;
    if (r.code != 0) return null;
    const text = std.mem.trim(u8, r.stdout, " \r\n");
    return if (text.len > 0) text else null;
}

fn out_first(ctx: *const Ctx, argv: []const []const u8) []const u8 {
    return toolOut(ctx, argv) orelse "";
}

fn out_err(ctx: *const Ctx, argv: []const []const u8) []const u8 {
    const r = ctx.capture(argv) catch return "";
    const body = if (r.code == 0) r.stdout else r.stderr;
    return std.mem.trim(u8, body, " \r\n");
}

fn bytesText(arena: std.mem.Allocator, n: u64) ![]const u8 {
    const units = [_][]const u8{ "B", "KiB", "MiB", "GiB", "TiB" };
    var value: f64 = @floatFromInt(n);
    var i: usize = 0;
    while (value >= 1024 and i + 1 < units.len) : (i += 1) value /= 1024;
    return std.fmt.allocPrint(arena, "{d:.1} {s}", .{ value, units[i] });
}

fn countGenerations(ctx: *const Ctx) !struct { count: usize, first: []const u8, last: []const u8 } {
    var count: usize = 0;
    var first: []const u8 = "";
    var last: []const u8 = "";
    var dir = Io.Dir.cwd().openDir(ctx.io, "/nix/var/nix/profiles", .{ .iterate = true }) catch return .{ .count = 0, .first = "", .last = "" };
    defer dir.close(ctx.io);
    var it = dir.iterate();
    while (try it.next(ctx.io)) |entry| {
        if (!std.mem.startsWith(u8, entry.name, "system-") or !std.mem.endsWith(u8, entry.name, "-link")) continue;
        count += 1;
        if (first.len == 0 or std.mem.order(u8, entry.name, first) == .lt) first = try ctx.arena.dupe(u8, entry.name);
        if (last.len == 0 or std.mem.order(u8, entry.name, last) == .gt) last = try ctx.arena.dupe(u8, entry.name);
    }
    return .{ .count = count, .first = first, .last = last };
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
    const gen = try countGenerations(ctx);
    const home = ctx.env.get("HOME") orelse "/home/user";
    const runs_dir = if (ctx.env.get("DOTFILES_VM_RUNS")) |v| v else try ctx.path("{s}/.local/state/yudae/vms", .{home});
    const runs = try countRuns(ctx, runs_dir);
    const df = out_err(ctx, &.{ "df", "-h", "/", "/nix" });
    const root_use = out_first(ctx, &.{ "df", "-h", "--output=used,avail,pcent", "/" });
    const nix_use = out_first(ctx, &.{ "df", "-h", "--output=used,avail,pcent", "/nix" });
    const journal = out_first(ctx, &.{ "journalctl", "--disk-usage" });
    const timer_next = out_first(ctx, &.{ "systemctl", "show", "nh-clean.timer", "-p", "NextElapseUSecRealtime", "--value" });
    const timer_last = out_first(ctx, &.{ "systemctl", "show", "nh-clean.service", "-p", "ExecMainExitTimestamp", "--value" });
    const timer_result = out_first(ctx, &.{ "systemctl", "show", "nh-clean.service", "-p", "Result", "--value" });
    const coredump = out_first(ctx, &.{ "systemctl", "show", "systemd-coredumpd.service", "-p", "Result", "--value" });
    const flatpak = out_err(ctx, &.{ "flatpak", "list", "--system", "--columns=application" });
    const rows = [_]struct { []const u8, []const u8 }{
        .{ "policy", if (pol) |p| try ctx.path(
            "enabled; keep {d} generations / {d} days; {s}; min-free {s}, max-free {s}; boot entries {d}; build cache {d} GB; VM idle {d}h",
            .{ p.keepGenerations, p.keepDays, p.schedule, try bytesText(ctx.arena, p.minFree), try bytesText(ctx.arena, p.maxFree), p.bootEntries, p.buildCacheGb, p.vmIdleHours },
        ) else "no /etc/dome/maintenance.json (not a Dome NixOS system or maintenance disabled)" },
        .{ "filesystem", if (root_use.len > 0) try ctx.path("root used/avail: {s}; /nix: {s}", .{ root_use, if (nix_use.len > 0) nix_use else "same filesystem" }) else if (df.len > 0) df else "df unavailable" },
        .{ "generations", if (gen.count > 0) try ctx.path("{d} system generations (oldest {s}, newest {s}); boot menu limit {d}", .{ gen.count, gen.first, gen.last, if (pol) |p| p.bootEntries else 0 }) else "no system generations found under /nix/var/nix/profiles" },
        .{ "nix store", "manual: nix-store --gc --print-dead / --print-roots; native GC keeps roots and VM bases" },
        .{ "journal", if (journal.len > 0) journal else "journalctl --disk-usage unavailable" },
        .{ "core dumps", if (coredump.len > 0) try ctx.path("systemd-coredump result: {s}; MaxUse is in /etc/systemd/coredump.conf", .{coredump}) else "systemd-coredump status unavailable" },
        .{ "vm artifacts", try ctx.path("{d} folders in {s}; idle policy {d}h; base roots live beside disks; use yudae vm list/destroy", .{ runs, runs_dir, if (pol) |p| p.vmIdleHours else 24 }) },
        .{ "build cache", if (pol) |p| try ctx.path("~/.cache/dome/buck2 bound {d} GB (DOME_BUILD_DISK_GB); nix run .#cache -- stats", .{p.buildCacheGb}) else "~/.cache/dome/buck2 (40 GB default); nix run .#cache -- stats" },
        .{ "flatpak", if (flatpak.len > 0) flatpak else "no system Flatpak apps, or flatpak unavailable" },
        .{ "timers", try ctx.path("nh-clean {s}: result {s}, last {s}, next {s}; dome-flatpak-unused.timer when Flatpak is on", .{ if (pol) |p| p.schedule else "weekly", if (timer_result.len > 0) timer_result else "unknown", if (timer_last.len > 0) timer_last else "never", if (timer_next.len > 0) timer_next else "unknown" }) },
        .{ "manual", "docs/maintenance.md: nh clean all --find, nix-store --gc --print-dead, nix-store --optimise, journalctl --disk-usage" },
    };
    if (ctx.json) {
        var list: std.ArrayList([]const u8) = .empty;
        for (rows) |r| try list.append(ctx.arena, try ctx.path("{s}: {s}", .{ r[0], r[1] }));
        return writeJson(ctx, list.items);
    }
    var out: Out = .init(ctx);
    for (rows) |r| {
        try out.styled(.bold, r[0], 22);
        try out.print("{s}\n", .{r[1]});
    }
    try out.flush();
}

fn retention(ctx: *const Ctx) Policy {
    return (policy(ctx) catch null) orelse .{};
}

pub fn clean(ctx: *const Ctx, args: []const []const u8) !void {
    var generations = false;
    var cache = false;
    var vms = false;
    for (args) |a| {
        if (std.mem.eql(u8, a, "--generations")) generations = true else if (std.mem.eql(u8, a, "--cache")) cache = true else if (std.mem.eql(u8, a, "--vms")) vms = true else if (std.mem.eql(u8, a, "--all")) {
            generations = true;
            cache = true;
            vms = true;
        } else return bad("use: mt clean [--generations] [--cache] [--vms] [--all] [--dry-run]", .{});
    }
    if (!generations and !cache and !vms) generations = true;
    const p = retention(ctx);
    var did = false;
    if (generations) {
        did = true;
        const keep = try ctx.path("{d}", .{p.keepGenerations});
        const since = try ctx.path("{d}d", .{p.keepDays});
        const base = [_][]const u8{ "nh", "clean", "all", "--keep", keep, "--keep-since", since };
        if (ctx.dry_run) {
            const dry = [_][]const u8{ "nh", "clean", "all", "--keep", keep, "--keep-since", since, "--dry" };
            ui.info("preview: nh clean all --keep {s} --keep-since {s} --dry", .{ keep, since });
            const r = try ctx.capture(&dry);
            ui.plain("{s}{s}", .{ r.stdout, r.stderr });
            if (r.code != 0) ui.warn("nh could not preview; nothing changed", .{});
        } else {
            if (!ctx.confirm("Remove old generations beyond {d} / {d} days and garbage-collect the store?", .{ p.keepGenerations, p.keepDays })) return;
            if (ctx.is_root) {
                try ctx.must(&base, .{});
            } else {
                const sudo = [_][]const u8{ "sudo", "nh", "clean", "all", "--keep", keep, "--keep-since", since };
                try ctx.must(&sudo, .{});
            }
            ui.success("generation cleanup finished", .{});
        }
    }
    if (cache) {
        if (!did) did = true;
        ui.info("cache: ~/.cache/dome/buck2 is bounded by DOME_BUILD_DISK_GB ({d} GB); cleanup is nix run .#cache -- clean", .{p.buildCacheGb});
        ui.plain("  it is not deleted here so active builds and shared workers are not interrupted.", .{});
    }
    if (vms) {
        ui.info("vms: disposable VMs expire through yudaemond's idle policy ({d}h); use yudae vm list and yudae vm destroy NAME", .{p.vmIdleHours});
        ui.plain("  persistent VMs, snapshots and base GC roots are never removed here.", .{});
    }
    if (!did) ui.info("nothing selected", .{});
}

pub fn optimize(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len > 0) return bad("use: mt optimize [--dry-run]", .{});
    const argv = [_][]const u8{ "nix-store", "--optimise" };
    if (ctx.dry_run) {
        ui.info("would run: sudo nix-store --optimise", .{});
        return ui.info("dry run, nothing changed", .{});
    }
    if (!ctx.confirm("Deduplicate identical files in the Nix store? This can take a while.", .{})) return;
    if (ctx.is_root) try ctx.must(&argv, .{}) else try ctx.must(&.{ "sudo", "nix-store", "--optimise" }, .{});
    ui.success("store optimization finished", .{});
}
