const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;
const writeJson = @import("../ctx.zig").writeJson;
const apply = @import("../core/apply.zig");
const files = @import("../core/files.zig");
const mf = @import("../core/manifest.zig");
const system = @import("../core/system.zig");
const ui = @import("../ui/mod.zig");
const packages = @import("packages.zig");
const bad = packages.bad;

const shown = 12;

fn folder(ctx: *const Ctx) ![]const u8 {
    return ctx.path("{s}/plan", .{ctx.state_dir});
}

fn saved(ctx: *const Ctx, id: []const u8) !system.Request {
    if (id.len < shown) return bad("a plan is named by at least {d} characters of its id; make one with: mt plan", .{shown});
    const text = try files.read(ctx, try ctx.path("{s}/plan.json", .{try folder(ctx)})) orelse {
        ui.err("there is no saved plan; make one with: mt plan", .{});
        return error.Failed;
    };
    const req = system.parseRequest(ctx.arena, text) catch null;
    if (req == null or req.?.plan == null or !std.mem.startsWith(u8, &try system.identity(ctx, req.?), id)) {
        ui.err("the saved plan is not {s}; look at it again with: mt plan", .{id});
        return error.Failed;
    }
    return req.?;
}

pub fn create(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len > 0) return bad("mt plan takes no names; it plans the whole system manifest", .{});
    try ctx.needEtc();
    if (ctx.dry_run) return ui.info("dry run: would build the system and save a plan; nothing would be activated", .{});
    const cwd = Io.Dir.cwd();
    const current = try apply.load(ctx, try system.manifestPath(ctx));
    const wanted = try system.staged(ctx) orelse current;
    const dir = try folder(ctx);
    const copy = try ctx.path("{s}/flake", .{dir});
    const link = try ctx.path("{s}/system", .{dir});
    try cwd.deleteTree(ctx.io, dir);
    errdefer cwd.deleteTree(ctx.io, dir) catch {};
    try files.copyFlake(ctx, try ctx.flakeDir(), copy);
    try files.write(ctx, try ctx.path("{s}/malta.json", .{copy}), try mf.format(ctx.arena, wanted));
    try system.needLock(ctx, copy);
    const ref = try ctx.path("path:{s}#nixosConfigurations.default.config.system.build.toplevel", .{copy});
    try ctx.must(try ctx.nix(&.{ "build", ref, "--out-link", link }), .{});
    try cwd.deleteTree(ctx.io, copy);

    const before = files.real(ctx, ctx.system_profile) orelse "";
    const after = files.real(ctx, link) orelse return error.Failed;
    const req: system.Request = .{
        .action = .apply,
        .base = current,
        .candidate = wanted,
        .plan = .{ .base = before, .system = after },
    };
    try files.write(ctx, try ctx.path("{s}/plan.json", .{dir}), try ctx.path("{f}", .{std.json.fmt(req, .{})}));
    const id = try system.identity(ctx, req);
    const reboot = needsReboot(ctx, before, after);
    if (ctx.json) return writeJson(ctx, .{ .id = &id, .base = before, .system = after, .reboot = reboot });
    packages.printEdit(try mf.diff(ctx.arena, try system.active(ctx), wanted), "system", "");
    if (before.len > 0) try ctx.must(try ctx.nix(&.{ "store", "diff-closures", before, after }), .{});
    if (reboot) ui.info("the kernel or its first stage changes; that part needs a reboot", .{});
    ui.success("plan {s} is built and not active; test it with: mt try {s}, activate exactly this with: mt apply {s}", .{ id[0..shown], id[0..shown], id[0..shown] });
}

fn needsReboot(ctx: *const Ctx, before: []const u8, after: []const u8) bool {
    for ([_][]const u8{ "kernel", "initrd", "kernel-modules" }) |part| {
        const old = files.real(ctx, ctx.path("{s}/{s}", .{ before, part }) catch return true) orelse "";
        const new = files.real(ctx, ctx.path("{s}/{s}", .{ after, part }) catch return true) orelse "";
        if (!std.mem.eql(u8, old, new)) return true;
    }
    return false;
}

pub fn attempt(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len != 1) return bad("use: mt try <plan>; make one with: mt plan", .{});
    try ctx.needEtc();
    const req = try saved(ctx, args[0]);
    const cwd = Io.Dir.cwd();
    const dir = try folder(ctx);
    const copy = try ctx.path("{s}/flake", .{dir});
    const link = try ctx.path("{s}/receipt", .{dir});
    if (ctx.dry_run) return ui.info("dry run: would start the plan in a throwaway guest", .{});
    try cwd.deleteTree(ctx.io, copy);
    defer cwd.deleteTree(ctx.io, copy) catch {};
    try files.copyFlake(ctx, try ctx.flakeDir(), copy);
    try files.write(ctx, try ctx.path("{s}/malta.json", .{copy}), try mf.format(ctx.arena, req.candidate));
    try system.needLock(ctx, copy);
    ui.info("starting the plan in a throwaway guest: same system, but another kernel, disk and graphics, and no network", .{});
    if (try ctx.run(try ctx.nix(&.{ "build", "--print-build-logs", "--impure", "--expr", try system.trial(ctx, copy), "--out-link", link }), .{}) != 0) {
        ui.err("the plan did not pass; what failed is above, nothing was activated", .{});
        return error.Failed;
    }
    const receipt = try files.read(ctx, link) orelse return error.Failed;
    if (std.mem.find(u8, receipt, req.plan.?.system) == null) {
        ui.err("the machine's flake changed since the plan was made; run mt plan again", .{});
        return error.Failed;
    }
    if (ctx.json) return ui.writeStdout(receipt);
    ui.success("the plan starts cleanly in a guest; this says nothing about this machine's hardware or a graphical login", .{});
    ui.plain("  activate it with: mt apply {s}", .{args[0]});
}

pub fn activate(ctx: *const Ctx, id: []const u8) !void {
    try ctx.needEtc();
    const req = try saved(ctx, id);
    if (ctx.dry_run) return ui.info("dry run, nothing changed", .{});
    if (!ctx.confirm("Activate plan {s}?", .{id})) return;
    switch (try system.send(ctx, req)) {
        0 => {},
        system.stale => {
            ui.err("the system or its flake changed since the plan was made; nothing was activated, run mt plan again", .{});
            return error.Failed;
        },
        else => return error.Failed,
    }
    try system.setStage(ctx, null);
    try Io.Dir.cwd().deleteTree(ctx.io, try folder(ctx));
    ui.success("applied", .{});
}
