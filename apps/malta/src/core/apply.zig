const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;
const files = @import("files.zig");
const mf = @import("manifest.zig");
const catalog = @import("catalog.zig");
const ui = @import("../ui/mod.zig");

pub const Target = struct {
    dir: []const u8,
    manifest: []const u8,
    profile: []const u8,

    pub fn user(ctx: *const Ctx) !Target {
        return .{
            .dir = ctx.config_dir,
            .manifest = try ctx.path("{s}/manifest.json", .{ctx.config_dir}),
            .profile = try ctx.path("{s}/profile", .{ctx.state_dir}),
        };
    }

    pub fn active(self: Target, ctx: *const Ctx) !mf.Manifest {
        return load(ctx, try ctx.path("{s}/share/malta/manifest.json", .{self.profile}));
    }
};

pub fn parse(ctx: *const Ctx, path: []const u8, text: []const u8) !mf.Manifest {
    const m = mf.parse(ctx.arena, text) catch |e| switch (e) {
        error.NewerManifest => {
            ui.err("{s} was written by a newer malta (only version {d} is known here); update Dome first", .{ path, mf.version });
            return error.Failed;
        },
        error.BadManifest => {
            ui.err("{s} isn't a valid manifest: it holds only version, packages, flatpaks and features, with valid names and values", .{path});
            return error.Failed;
        },
        else => return e,
    };
    try catalog.validate(ctx, m);
    return m;
}

pub fn load(ctx: *const Ctx, path: []const u8) !mf.Manifest {
    const text = try files.read(ctx, path) orelse return .{};
    return parse(ctx, path, text);
}

pub fn stage(ctx: *const Ctx, t: Target, e: mf.Edit) !void {
    const lock = try files.lockDir(ctx, t.dir, .exclusive);
    defer lock.release(ctx);
    const wanted = try e.apply(ctx.arena, try load(ctx, t.manifest));
    try files.write(ctx, t.manifest, try mf.format(ctx.arena, wanted));
}

pub fn edit(ctx: *const Ctx, t: Target, e: mf.Edit) !void {
    const lock = try files.lockDir(ctx, t.dir, .exclusive);
    defer lock.release(ctx);
    try commit(ctx, t, try e.apply(ctx.arena, try load(ctx, t.manifest)));
}

pub fn commit(ctx: *const Ctx, t: Target, wanted: mf.Manifest) !void {
    const cwd = Io.Dir.cwd();
    const old = try files.read(ctx, t.manifest);
    const candidate = try ctx.path("{s}/.candidate.json", .{t.dir});
    const built = try ctx.path("{s}.candidate", .{t.profile});
    try cwd.createDirPath(ctx.io, std.fs.path.dirname(t.profile).?);
    try files.write(ctx, candidate, try mf.format(ctx.arena, wanted));
    defer cwd.deleteFile(ctx.io, candidate) catch {};
    defer cwd.deleteFile(ctx.io, built) catch {};

    const code = try ctx.run(try buildArgv(ctx, candidate, &.{ "--out-link", built }), .{});
    if (code != 0) {
        ui.err("the build failed (exit code {d}); nothing changed", .{code});
        return error.BuildFailed;
    }
    const out = files.link(ctx, built) orelse {
        ui.err("nix built nothing; nothing changed", .{});
        return error.BuildFailed;
    };

    files.ignoreSignals();
    try cwd.rename(candidate, cwd, t.manifest, ctx.io);
    errdefer files.restore(ctx, t.manifest, old) catch ui.err("couldn't put {s} back", .{t.manifest});
    try ctx.must(try ctx.nix(&.{ "build", out, "--no-link", "--profile", t.profile }), .{});
}

pub fn buildArgv(ctx: *const Ctx, manifest: []const u8, extra: []const []const u8) ![]const []const u8 {
    const env_nix = try ctx.path("{s}/env.nix", .{ctx.etc});
    const head = try ctx.nix(&.{ "build", "--impure", "-f", env_nix, "--argstr", "manifest", manifest, "--arg", "nixpkgs", try ctx.path("{s}/nixpkgs", .{ctx.etc}), "--arg", "resolve", try ctx.path("{s}/resolve.nix", .{ctx.etc}) });
    return std.mem.concat(ctx.arena, []const u8, &.{ head, extra });
}

pub fn rollback(ctx: *const Ctx, t: Target) !void {
    const lock = try files.lockDir(ctx, t.dir, .exclusive);
    defer lock.release(ctx);
    files.ignoreSignals();
    try ctx.must(try ctx.nix(&.{ "profile", "rollback", "--profile", t.profile }), .{});
    try files.write(ctx, t.manifest, try mf.format(ctx.arena, try t.active(ctx)));
}

pub const FeatureRow = struct { key: []const u8, value: []const u8 };

pub const Generation = struct {
    generation: u32,
    date: []const u8,
    current: bool,
    packages: []const []const u8,
    flatpaks: []const []const u8,
    features: []const FeatureRow,
};

pub fn generations(ctx: *const Ctx, profile: []const u8, manifest_in: []const u8) ![]Generation {
    var out: std.ArrayList(Generation) = .empty;
    const parent = std.fs.path.dirname(profile).?;
    const now = files.link(ctx, profile) orelse return out.items;
    var dir = try Io.Dir.cwd().openDir(ctx.io, parent, .{ .iterate = true });
    defer dir.close(ctx.io);
    var it = dir.iterate();
    while (try it.next(ctx.io)) |entry| {
        const n = number(std.fs.path.basename(profile), entry.name) orelse continue;
        const st = try dir.statFile(ctx.io, entry.name, .{ .follow_symlinks = false });
        const m = load(ctx, try ctx.path("{s}/{s}/{s}", .{ parent, entry.name, manifest_in })) catch mf.Manifest{};
        var rows: std.ArrayList(FeatureRow) = .empty;
        for (m.features) |f| try rows.append(ctx.arena, .{ .key = f.key, .value = try mf.featureText(ctx.arena, f.value) });
        try out.append(ctx.arena, .{
            .generation = n,
            .date = try day(ctx, st.mtime.toSeconds()),
            .current = std.mem.eql(u8, std.fs.path.basename(now), entry.name),
            .packages = m.packages,
            .flatpaks = m.flatpaks,
            .features = rows.items,
        });
    }
    std.mem.sort(Generation, out.items, {}, struct {
        fn lt(_: void, a: Generation, b: Generation) bool {
            return a.generation < b.generation;
        }
    }.lt);
    return out.items;
}

fn number(base: []const u8, name: []const u8) ?u32 {
    const rest = std.mem.cutPrefix(u8, name, base) orelse return null;
    const mid = std.mem.cutPrefix(u8, rest, "-") orelse return null;
    return std.fmt.parseInt(u32, std.mem.cutSuffix(u8, mid, "-link") orelse return null, 10) catch null;
}

fn day(ctx: *const Ctx, seconds: i64) ![]const u8 {
    const e: std.time.epoch.EpochSeconds = .{ .secs = @intCast(@max(seconds, 0)) };
    const y = e.getEpochDay().calculateYearDay();
    const m = y.calculateMonthDay();
    const s = e.getDaySeconds();
    return ctx.path("{d}-{d:0>2}-{d:0>2} {d:0>2}:{d:0>2} UTC", .{ y.year, m.month.numeric(), m.day_index + 1, s.getHoursIntoDay(), s.getMinutesIntoHour() });
}

test number {
    try std.testing.expectEqual(12, number("profile", "profile-12-link"));
    try std.testing.expectEqual(null, number("profile", "profile"));
    try std.testing.expectEqual(null, number("system", "system-profiles"));
}
