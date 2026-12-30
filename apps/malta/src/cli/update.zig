const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const apply = @import("../core/apply.zig");
const system = @import("../core/system.zig");
const files = @import("../core/files.zig");
const ui = @import("../ui/mod.zig");
const packages = @import("packages.zig");

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    var check = ctx.dry_run;
    for (args) |a| {
        if (std.mem.eql(u8, a, "--check")) check = true else if (a.len > 0 and a[0] == '-') return packages.bad("unknown option for update: {s}", .{a}) else return packages.bad("packages come from one pinned nixpkgs and move together, so mt update takes no names", .{});
    }
    try ctx.needEtc();
    if (check) {
        if (ctx.system) return checkSystem(ctx);
        try checkUser(ctx);
        return ui.info("to see what a newer nixpkgs brings: mt update --system --check", .{});
    }
    if (ctx.system) {
        ui.info("this moves the machine's flake to the newest inputs, builds it and switches to it", .{});
        if (!ctx.confirm("Update the system?", .{})) return;
        try system.ask(ctx, .update);
        ui.success("the system is up to date", .{});
    }
    const t: apply.Target = try .user(ctx);
    if (!files.exists(ctx, t.manifest)) return if (!ctx.system) ui.info("you have no user packages; mt update --system updates the machine", .{});
    try packages.userEdit(ctx, .{});
    ui.success("your packages match the current nixpkgs", .{});
    if (!ctx.system) ui.info("mt update --system moves the machine to a newer one", .{});
}

fn checkUser(ctx: *const Ctx) !void {
    const t: apply.Target = try .user(ctx);
    if (!files.exists(ctx, t.manifest)) return ui.info("you have no user packages", .{});
    _ = try apply.load(ctx, t.manifest);
    const env_nix = try ctx.path("{s}/env.nix", .{ctx.etc});
    const r = try ctx.capture(try ctx.nix(&.{ "eval", "--impure", "--raw", "-f", env_nix, "--argstr", "manifest", t.manifest, "--arg", "nixpkgs", try ctx.path("{s}/nixpkgs", .{ctx.etc}), "--arg", "resolve", try ctx.path("{s}/resolve.nix", .{ctx.etc}), "outPath" }));
    if (r.code != 0) {
        ui.err("your manifest doesn't evaluate:\n{s}", .{r.stderr});
        return error.Failed;
    }
    if (files.real(ctx, t.profile)) |now| if (std.mem.eql(u8, now, std.mem.trim(u8, r.stdout, "\n"))) return ui.success("your packages are up to date", .{});
    ui.info("mt update would rebuild your packages:", .{});
    try ctx.must(try apply.buildArgv(ctx, t.manifest, &.{ "--no-link", "--dry-run" }), .{});
}

fn checkSystem(ctx: *const Ctx) !void {
    const dir = try ctx.flakeDir();
    const copy = try ctx.path("{s}/check-{d}", .{ ctx.cache_dir, std.os.linux.getpid() });
    defer std.Io.Dir.cwd().deleteTree(ctx.io, copy) catch {};
    try files.copyFlake(ctx, dir, copy);
    const before = try files.read(ctx, try ctx.path("{s}/flake.lock", .{copy})) orelse "";
    try system.updateLock(ctx, copy);
    const after = try files.read(ctx, try ctx.path("{s}/flake.lock", .{copy})) orelse "";
    if (std.mem.eql(u8, before, after)) return ui.success("the system is up to date", .{});
    ui.info("the inputs above are newer; get them with: mt update --system", .{});
}
