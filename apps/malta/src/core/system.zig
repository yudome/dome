const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;
const files = @import("files.zig");
const mf = @import("manifest.zig");
const apply = @import("apply.zig");
const catalog = @import("catalog.zig");
const ui = @import("../ui/mod.zig");

pub const stale: u8 = 75;
const in_generation = "etc/dome/malta";
pub const active_in_generation = in_generation ++ "/active.json";

const Action = enum { apply, update, rollback };

pub const Plan = struct {
    base: []const u8,
    system: []const u8,
};

pub const Request = struct {
    action: Action,
    base: mf.Manifest = .{},
    candidate: mf.Manifest = .{},
    plan: ?Plan = null,
};

pub fn identity(ctx: *const Ctx, req: Request) ![64]u8 {
    var digest: [32]u8 = undefined;
    std.crypto.hash.sha2.Sha256.hash(try ctx.path("{f}", .{std.json.fmt(req, .{})}), &digest, .{});
    return std.fmt.bytesToHex(digest, .lower);
}

pub fn trial(ctx: *const Ctx, copy: []const u8) ![]const u8 {
    return ctx.path("(({s}) (builtins.getFlake {f}).nixosConfigurations.default)", .{ @embedFile("try.nix"), std.json.fmt(try ctx.path("path:{s}", .{copy}), .{}) });
}

pub fn manifestPath(ctx: *const Ctx) ![]const u8 {
    return ctx.path("{s}/malta.json", .{try ctx.flakeDir()});
}

pub fn active(ctx: *const Ctx) !mf.Manifest {
    return apply.load(ctx, try ctx.path("{s}/active.json", .{ctx.etc}));
}

pub fn stagePath(ctx: *const Ctx) ![]const u8 {
    return ctx.path("{s}/stage.json", .{ctx.state_dir});
}

pub fn staged(ctx: *const Ctx) !?mf.Manifest {
    const path = try stagePath(ctx);
    if (!files.exists(ctx, path)) return null;
    return try apply.load(ctx, path);
}

pub fn desired(ctx: *const Ctx) !mf.Manifest {
    return try staged(ctx) orelse apply.load(ctx, try manifestPath(ctx));
}

pub fn setStage(ctx: *const Ctx, m: ?mf.Manifest) !void {
    const path = try stagePath(ctx);
    const base = apply.load(ctx, try manifestPath(ctx)) catch mf.Manifest{};
    if (m == null or m.?.eql(base)) return files.restore(ctx, path, null);
    try files.write(ctx, path, try mf.format(ctx.arena, m.?));
}

pub fn edit(ctx: *const Ctx, e: mf.Edit) !void {
    const path = try manifestPath(ctx);
    while (true) {
        const base = try apply.load(ctx, path);
        const extra = try staged(ctx) orelse base;
        const code = try send(ctx, .{ .action = .apply, .base = base, .candidate = try e.apply(ctx.arena, extra) });
        if (code == 0) return;
        if (code != stale) return error.Failed;
        ui.info("the machine's flake changed meanwhile, trying again", .{});
    }
}

pub fn ask(ctx: *const Ctx, action: Action) !void {
    while (true) {
        const code = try send(ctx, .{ .action = action });
        if (code == 0) return;
        if (code != stale) return error.Failed;
        ui.info("the machine's flake changed meanwhile, trying again", .{});
    }
}

pub fn send(ctx: *const Ctx, req: Request) !u8 {
    const self = files.link(ctx, "/proc/self/exe") orelse return error.FileNotFound;
    const argv: []const []const u8 = if (ctx.is_root) &.{ self, "system-apply" } else if (ctx.polkit) &.{ "pkexec", self, "system-apply" } else &.{ "sudo", self, "system-apply" };
    return ctx.run(argv, .{ .input = try ctx.path("{f}", .{std.json.fmt(req, .{})}) });
}

pub fn serve(ctx: *Ctx) !u8 {
    if (ctx.is_root) {
        var clean: std.process.Environ.Map = .init(ctx.gpa);
        try clean.put("PATH", "/run/current-system/sw/bin:/nix/var/nix/profiles/default/bin:/usr/bin:/bin");
        try clean.put("HOME", "/root");
        for ([_][]const u8{ "TERM", "NO_COLOR", "LANG" }) |k| if (ctx.env.get(k)) |v| try clean.put(k, v);
        ctx.env.deinit();
        ctx.env.* = clean;
        ctx.etc = "/etc/dome/malta";
        ctx.system_profile = "/nix/var/nix/profiles/system";
    } else if (ctx.env.get("MALTA_ETC") == null) {
        ui.err("system-apply is the root step malta runs by itself; use mt install --system", .{});
        return error.Failed;
    }
    var buf: [4096]u8 = undefined;
    var stdin = Io.File.stdin().readerStreaming(ctx.io, &buf);
    const text = try stdin.interface.allocRemaining(ctx.arena, .limited(2 * mf.max_bytes));
    const req = parseRequest(ctx.arena, text) catch {
        ui.err("the system step got a request it doesn't accept; nothing changed", .{});
        return error.Failed;
    };
    const dir = try ctx.flakeDir();
    if (!files.exists(ctx, try ctx.path("{s}/flake.nix", .{dir}))) {
        ui.err("{s}/flake.nix is missing; the system scope needs the machine's flake there", .{dir});
        return error.Failed;
    }
    const lock = try files.lockDir(ctx, dir, .exclusive);
    defer lock.release(ctx);
    const pair: Pair = try .read(ctx, dir);
    return switch (req.action) {
        .rollback => rollback(ctx, dir, pair),
        .apply => blk: {
            const now = if (pair.manifest) |body| apply.parse(ctx, try manifestPath(ctx), body) catch return error.Failed else mf.Manifest{};
            if (!now.eql(req.base)) return stale;
            try catalog.validate(ctx, req.candidate);
            break :blk switchTo(ctx, dir, pair, try mf.format(ctx.arena, req.candidate), req.plan);
        },
        .update => switchTo(ctx, dir, pair, null, null),
    };
}

pub fn parseRequest(arena: std.mem.Allocator, text: []const u8) !Request {
    const root = try std.json.parseFromSliceLeaky(std.json.Value, arena, text, .{ .allocate = .alloc_always });
    const obj = switch (root) {
        .object => |o| o,
        else => return error.BadRequest,
    };
    const Field = enum { action, base, candidate, plan };
    var req: Request = .{ .action = .apply };
    var action: ?Action = null;
    var it = obj.iterator();
    while (it.next()) |entry| {
        const key = entry.key_ptr.*;
        const value = entry.value_ptr.*;
        switch (std.meta.stringToEnum(Field, key) orelse return error.BadRequest) {
            .action => action = switch (value) {
                .string => |s| std.meta.stringToEnum(Action, s) orelse return error.BadRequest,
                else => return error.BadRequest,
            },
            .base => req.base = mf.fromValue(arena, value) catch return error.BadRequest,
            .candidate => req.candidate = mf.fromValue(arena, value) catch return error.BadRequest,
            .plan => req.plan = std.json.parseFromValueLeaky(?Plan, arena, value, .{}) catch return error.BadRequest,
        }
    }
    req.action = action orelse return error.BadRequest;
    if (req.plan != null and req.action != .apply) return error.BadRequest;
    return req;
}

const Pair = struct {
    manifest: ?[]const u8,
    lock: ?[]const u8,

    fn read(ctx: *const Ctx, dir: []const u8) !Pair {
        return .{
            .manifest = try files.read(ctx, try ctx.path("{s}/malta.json", .{dir})),
            .lock = try files.read(ctx, try ctx.path("{s}/flake.lock", .{dir})),
        };
    }

    fn eql(a: Pair, b: Pair) bool {
        return same(a.manifest, b.manifest) and same(a.lock, b.lock);
    }

    fn replace(ctx: *const Ctx, dir: []const u8, from: Pair, to: Pair) !void {
        const now: Pair = try .read(ctx, dir);
        if (!same(from.manifest, to.manifest) and same(now.manifest, from.manifest)) try files.restore(ctx, try ctx.path("{s}/malta.json", .{dir}), to.manifest);
        if (!same(from.lock, to.lock) and same(now.lock, from.lock)) try files.restore(ctx, try ctx.path("{s}/flake.lock", .{dir}), to.lock);
    }
};

fn same(a: ?[]const u8, b: ?[]const u8) bool {
    return if (a) |x| if (b) |y| std.mem.eql(u8, x, y) else false else b == null;
}

fn switchTo(ctx: *const Ctx, dir: []const u8, old: Pair, manifest: ?[]const u8, plan: ?Plan) !u8 {
    if (plan) |p| if (!same(p.base, files.real(ctx, ctx.system_profile) orelse "")) return stale;
    const cwd = Io.Dir.cwd();
    const work = try ctx.path("{s}/{s}", .{ dir, files.build_dir });
    const copy = try ctx.path("{s}/flake", .{work});
    const out = try ctx.path("{s}/out", .{work});
    try cwd.deleteTree(ctx.io, work);
    defer cwd.deleteTree(ctx.io, work) catch {};
    try files.copyFlake(ctx, dir, copy);
    try cwd.createDirPath(ctx.io, out);
    if (manifest) |new| try files.write(ctx, try ctx.path("{s}/malta.json", .{copy}), new) else try updateLock(ctx, copy);
    try needLock(ctx, copy);

    const ref = try ctx.path("path:{s}#default", .{copy});
    const opt: Ctx.Spawn = .{ .cwd = .{ .path = out } };
    if (try ctx.run(&.{ "nixos-rebuild", "build", "--flake", ref }, opt) != 0) {
        ui.err("the system build failed; nothing changed", .{});
        return error.Failed;
    }
    if (plan) |p| if (!same(p.system, files.real(ctx, try ctx.path("{s}/result", .{out})))) return stale;

    files.ignoreSignals();
    const new: Pair = try .read(ctx, copy);
    if (!old.eql(try .read(ctx, dir))) return stale;
    const profile = files.link(ctx, ctx.system_profile);
    try Pair.replace(ctx, dir, old, new);
    if (try ctx.run(&.{ "nixos-rebuild", "switch", "--flake", ref }, opt) == 0) return 0;

    try Pair.replace(ctx, dir, new, old);
    const after = files.link(ctx, ctx.system_profile);
    if (profile != null and after != null and !std.mem.eql(u8, profile.?, after.?)) {
        ui.warn("the switch failed halfway, going back to the generation before it", .{});
        if (try ctx.run(&.{ "nixos-rebuild", "switch", "--no-reexec", "--rollback" }, opt) != 0) ui.err("the generation before it is selected but didn't start cleanly; see the output above", .{});
    }
    ui.err("the switch failed; malta.json and flake.lock in {s} are back to what they were", .{dir});
    return error.Failed;
}

pub fn updateLock(ctx: *const Ctx, copy: []const u8) !void {
    try ctx.must(try ctx.nix(&.{ "flake", "update", "--flake", try ctx.path("path:{s}", .{copy}) }), .{});
}

pub fn needLock(ctx: *const Ctx, copy: []const u8) !void {
    if (files.exists(ctx, try ctx.path("{s}/flake.lock", .{copy}))) return;
    try ctx.must(try ctx.nix(&.{ "flake", "lock", try ctx.path("path:{s}", .{copy}) }), .{});
}

fn rollback(ctx: *const Ctx, dir: []const u8, old: Pair) !u8 {
    const gens = try apply.generations(ctx, ctx.system_profile, active_in_generation);
    const to = (apply.step(gens) orelse {
        ui.err("there is no older system generation to go back to", .{});
        return error.Failed;
    }).to.generation;
    const from = try ctx.path("{s}-{d}-link/{s}", .{ ctx.system_profile, to, in_generation });
    var new = old;
    const active_path = try ctx.path("{s}/active.json", .{from});
    if (files.exists(ctx, active_path)) {
        const then = apply.load(ctx, active_path) catch mf.Manifest{};
        new.manifest = try mf.format(ctx.arena, then);
    } else ui.warn("that generation has no malta manifest; {s}/malta.json stays as it is", .{dir});
    if (try files.read(ctx, try ctx.path("{s}/flake.lock", .{from}))) |text| new.lock = text else ui.warn("that generation doesn't carry flake.lock; {s}/flake.lock stays as it is", .{dir});

    files.ignoreSignals();
    try Pair.replace(ctx, dir, old, new);
    if (try ctx.run(&.{ "nixos-rebuild", "switch", "--no-reexec", "--rollback" }, .{ .cwd = .{ .path = "/" } }) == 0) return 0;
    const now = files.link(ctx, ctx.system_profile) orelse "";
    if (std.mem.endsWith(u8, now, try ctx.path("-{d}-link", .{to}))) {
        ui.err("generation {d} is selected with its malta.json and flake.lock, but it didn't start cleanly; see the output above", .{to});
        return error.Failed;
    }
    try Pair.replace(ctx, dir, new, old);
    ui.err("the rollback failed; nothing changed", .{});
    return error.Failed;
}

test parseRequest {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const ok = try parseRequest(a, "{\"action\":\"apply\",\"base\":{\"version\":1},\"candidate\":{\"version\":1,\"features\":{\"features.gaming\":true}}}");
    try std.testing.expect(ok.candidate.features[0].value == .flag and ok.candidate.features[0].value.flag);
    for ([_][]const u8{
        "",
        "{\"action\":\"shell\"}",
        "{\"action\":\"update\",\"command\":\"sh\"}",
        "{\"action\":\"apply\",\"candidate\":{\"version\":2}}",
        "{\"action\":\"apply\",\"candidate\":{\"version\":1,\"packages\":[\"a;b\"]}}",
        "{\"action\":\"apply\",\"candidate\":{\"version\":1,\"path\":\"/x\"}}",
        "{\"action\":\"apply\",\"plan\":{\"base\":\"\"}}",
        "{\"action\":\"rollback\",\"plan\":{\"base\":\"\",\"system\":\"\"}}",
    }) |bad| if (parseRequest(a, bad)) |_| return error.TestUnexpectedResult else |_| {};
}
