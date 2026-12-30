const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;
const files = @import("files.zig");
const mf = @import("manifest.zig");
const apply = @import("apply.zig");
const ui = @import("../ui/mod.zig");

pub const stale: u8 = 75;

const Action = enum { apply, update, rollback };

const Request = struct {
    action: Action,
    base: mf.Manifest = .{},
    candidate: mf.Manifest = .{},
};

pub fn manifestPath(ctx: *const Ctx) ![]const u8 {
    return ctx.path("{s}/malta.json", .{try ctx.flakeDir()});
}

pub fn active(ctx: *const Ctx) !mf.Manifest {
    return apply.load(ctx, try ctx.path("{s}/active.json", .{ctx.etc}));
}

pub fn edit(ctx: *const Ctx, e: mf.Edit) !void {
    const path = try manifestPath(ctx);
    while (true) {
        const base = try apply.load(ctx, path);
        const code = try send(ctx, .{ .action = .apply, .base = base, .candidate = try e.apply(ctx.arena, base) });
        if (code == 0) return;
        if (code != stale) return error.Failed;
        ui.info("the system manifest changed meanwhile, trying again", .{});
    }
}

pub fn ask(ctx: *const Ctx, action: Action) !void {
    if (try send(ctx, .{ .action = action }) != 0) return error.Failed;
}

fn send(ctx: *const Ctx, req: Request) !u8 {
    const self = files.link(ctx, "/proc/self/exe") orelse return error.FileNotFound;
    const argv: []const []const u8 = if (ctx.is_root) &.{ self, "system-apply" } else &.{ "sudo", self, "system-apply" };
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
    return switch (req.action) {
        .rollback => rollback(ctx, dir),
        .apply => blk: {
            const now = try apply.load(ctx, try ctx.path("{s}/malta.json", .{dir}));
            if (!now.eql(req.base)) break :blk stale;
            break :blk switchTo(ctx, dir, "malta.json", try mf.format(ctx.arena, req.candidate));
        },
        .update => switchTo(ctx, dir, "flake.lock", null),
    };
}

fn parseRequest(arena: std.mem.Allocator, text: []const u8) !Request {
    const root = try std.json.parseFromSliceLeaky(std.json.Value, arena, text, .{ .allocate = .alloc_always });
    const obj = switch (root) {
        .object => |o| o,
        else => return error.BadRequest,
    };
    var req: Request = .{ .action = undefined };
    var got: u8 = 0;
    var it = obj.iterator();
    while (it.next()) |entry| {
        const key = entry.key_ptr.*;
        const value = entry.value_ptr.*;
        if (std.mem.eql(u8, key, "action")) {
            const name = switch (value) {
                .string => |s| s,
                else => return error.BadRequest,
            };
            req.action = std.meta.stringToEnum(Action, name) orelse return error.BadRequest;
            got |= 1;
        } else if (std.mem.eql(u8, key, "base")) {
            req.base = mf.fromValue(arena, value) catch return error.BadRequest;
        } else if (std.mem.eql(u8, key, "candidate")) {
            req.candidate = mf.fromValue(arena, value) catch return error.BadRequest;
        } else return error.BadRequest;
    }
    if (got != 1) return error.BadRequest;
    try mf.check(req.base);
    try mf.check(req.candidate);
    return req;
}

fn switchTo(ctx: *const Ctx, dir: []const u8, file: []const u8, text: ?[]const u8) !u8 {
    const cwd = Io.Dir.cwd();
    const work = try ctx.path("{s}/{s}", .{ dir, files.build_dir });
    const copy = try ctx.path("{s}/flake", .{work});
    const out = try ctx.path("{s}/out", .{work});
    try cwd.deleteTree(ctx.io, work);
    defer cwd.deleteTree(ctx.io, work) catch {};
    try files.copyFlake(ctx, dir, copy);
    try cwd.createDirPath(ctx.io, out);
    const staged = try ctx.path("{s}/{s}", .{ copy, file });
    if (text) |new| try files.write(ctx, staged, new) else try updateLock(ctx, copy);

    const ref = try ctx.path("path:{s}#default", .{copy});
    const opt: Ctx.Spawn = .{ .cwd = .{ .path = out } };
    if (try ctx.run(&.{ "nixos-rebuild", "build", "--flake", ref }, opt) != 0) {
        ui.err("the system build failed; nothing changed", .{});
        return error.Failed;
    }

    files.ignoreSignals();
    const path = try ctx.path("{s}/{s}", .{ dir, file });
    const old = try files.read(ctx, path);
    const profile = files.link(ctx, ctx.system_profile);
    const new = try files.read(ctx, staged) orelse return error.FileNotFound;
    try files.write(ctx, path, new);
    if (try ctx.run(&.{ "nixos-rebuild", "switch", "--flake", ref }, opt) == 0) {
        try saveRevision(ctx, dir);
        return 0;
    }

    try files.restore(ctx, path, old);
    const after = files.link(ctx, ctx.system_profile);
    if (profile != null and after != null and !std.mem.eql(u8, profile.?, after.?)) {
        ui.warn("the switch failed halfway, going back to the generation before it", .{});
        _ = try ctx.run(&.{ "nixos-rebuild", "switch", "--rollback" }, opt);
    }
    ui.err("the switch failed; {s} is back to what it was", .{path});
    return error.Failed;
}

pub fn updateLock(ctx: *const Ctx, copy: []const u8) !void {
    try ctx.must(try ctx.nix(&.{ "flake", "update", "--flake", try ctx.path("path:{s}", .{copy}) }), .{});
}

fn revisionOf(ctx: *const Ctx, gen: []const u8) ![]const u8 {
    const base = ctx.env.get("MALTA_REVISIONS") orelse (if (ctx.is_root) "/var/lib/dome/malta/revisions" else try ctx.path("{s}/revisions", .{ctx.state_dir}));
    return ctx.path("{s}/{s}", .{ base, gen });
}

fn generationOf(ctx: *const Ctx) []const u8 {
    const link = files.link(ctx, ctx.system_profile) orelse return "";
    const base = std.fs.path.basename(link);
    if (!std.mem.startsWith(u8, base, "system-") or !std.mem.endsWith(u8, base, "-link")) return base;
    return base["system-".len .. base.len - "-link".len];
}

fn saveRevision(ctx: *const Ctx, dir: []const u8) !void {
    const gen = generationOf(ctx);
    if (gen.len == 0) return;
    const to = try revisionOf(ctx, gen);
    try Io.Dir.cwd().createDirPath(ctx.io, to);
    for ([_][]const u8{ "malta.json", "flake.lock" }) |name| {
        const text = try files.read(ctx, try ctx.path("{s}/{s}", .{ dir, name })) orelse continue;
        try files.write(ctx, try ctx.path("{s}/{s}", .{ to, name }), text);
    }
}

fn rollback(ctx: *const Ctx, dir: []const u8) !u8 {
    files.ignoreSignals();
    try ctx.must(&.{ "nixos-rebuild", "switch", "--rollback" }, .{ .cwd = .{ .path = "/" } });
    const gen = generationOf(ctx);
    if (gen.len > 0) {
        const from = try revisionOf(ctx, gen);
        const manifest = try files.read(ctx, try ctx.path("{s}/malta.json", .{from}));
        if (manifest) |text| {
            const lock = try files.read(ctx, try ctx.path("{s}/flake.lock", .{from}));
            if (lock) |body| try files.write(ctx, try ctx.path("{s}/flake.lock", .{dir}), body);
            try files.write(ctx, try ctx.path("{s}/malta.json", .{dir}), try mf.format(ctx.arena, try mf.parse(ctx.arena, text)));
            return 0;
        }
    }
    if (!files.exists(ctx, try ctx.path("{s}/active.json", .{ctx.etc}))) {
        ui.warn("that generation has no malta revision; {s}/malta.json stays as it is", .{dir});
        return 0;
    }
    try files.write(ctx, try ctx.path("{s}/malta.json", .{dir}), try mf.format(ctx.arena, try active(ctx)));
    return 0;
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
    }) |bad| if (parseRequest(a, bad)) |_| return error.TestUnexpectedResult else |_| {};
}
