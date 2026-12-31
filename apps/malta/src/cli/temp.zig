const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const writeJson = @import("../ctx.zig").writeJson;
const mf = @import("../core/manifest.zig");
const apply = @import("../core/apply.zig");
const files = @import("../core/files.zig");
const ui = @import("../ui/mod.zig");
const packages = @import("packages.zig");
const bad = packages.bad;

const usage =
    \\  mt temp install NAME <pkg...>    make the environment if needed and add packages to it
    \\  mt temp run NAME <cmd...>        run a command with them on PATH: same folder, exact exit code
    \\  mt temp shell NAME               open a shell with them on PATH
    \\  mt temp list                     environments and when they expire
    \\  mt temp env NAME                 its packages and folders
    \\  mt temp rm NAME...               remove environments
    \\  An environment is removed after 24 hours without use or at the next boot (MALTA_TEMP_TTL_HOURS, 0 = keep until reboot).
    \\  This is NOT a sandbox: programs run as you and can read and change all your files.
    \\  For code you don't trust use a Dome VM: yudae vm create
;

const Meta = struct { created_ms: i64, last_used_ms: i64, boot_id: []const u8 };

const Env = struct {
    name: []const u8,
    dir: []const u8,
    target: apply.Target,

    fn init(ctx: *const Ctx, name: []const u8) !Env {
        if (!validName(name)) return bad("environment names use letters, digits, '-', '_' and '.', starting with a letter or digit: {s}", .{name});
        const dir = try ctx.path("{s}/{s}", .{ try root(ctx), name });
        return .{ .name = name, .dir = dir, .target = .{
            .dir = dir,
            .manifest = try ctx.path("{s}/manifest.json", .{dir}),
            .profile = try ctx.path("{s}/profile", .{dir}),
        } };
    }

    fn meta(self: Env, ctx: *const Ctx) !?Meta {
        const text = try files.read(ctx, try ctx.path("{s}/meta.json", .{self.dir})) orelse return null;
        return std.json.parseFromSliceLeaky(Meta, ctx.arena, text, .{}) catch null;
    }

    fn touch(self: Env, ctx: *const Ctx) !void {
        const now = nowMs(ctx);
        const old = try self.meta(ctx);
        const m: Meta = .{ .created_ms = if (old) |o| o.created_ms else now, .last_used_ms = now, .boot_id = try bootId(ctx) };
        try files.write(ctx, try ctx.path("{s}/meta.json", .{self.dir}), try ctx.path("{f}\n", .{std.json.fmt(m, .{})}));
    }

    fn lock(self: Env, ctx: *const Ctx, kind: Io.File.Lock) !files.Lock {
        const l = files.tryLockDir(ctx, self.dir, kind) catch |e| switch (e) {
            error.FileNotFound => return self.missing(),
            else => return e,
        };
        return l orelse {
            ui.err("temp environment '{s}' is in use; close what runs in it first", .{self.name});
            return error.Failed;
        };
    }

    fn missing(self: Env) error{Failed} {
        ui.err("there is no temp environment called '{s}'; make it with: mt temp install {s} <pkg...>", .{ self.name, self.name });
        return error.Failed;
    }
};

const Verb = enum { install, run, shell, list, env, rm, help };

const verbs = std.StaticStringMap(Verb).initComptime(.{
    .{ "install", .install }, .{ "add", .install }, .{ "i", .install },
    .{ "run", .run },         .{ "exec", .run },    .{ "shell", .shell },
    .{ "list", .list },       .{ "ls", .list },     .{ "env", .env },
    .{ "rm", .rm },           .{ "remove", .rm },   .{ "help", .help },
    .{ "--help", .help },     .{ "-h", .help },
});

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len == 0) {
        ui.err("what should temp do?", .{});
        ui.plain("{s}", .{usage});
        return error.BadArgs;
    }
    const rest = args[1..];
    switch (verbs.get(args[0]) orelse {
        ui.err("unknown temp command: {s}", .{args[0]});
        ui.plain("{s}", .{usage});
        return error.BadArgs;
    }) {
        .help => ui.plain("{s}", .{usage}),
        .install => try install(ctx, rest),
        .run => {
            const cmd = if (rest.len > 1 and std.mem.eql(u8, rest[1], "--")) rest[2..] else rest[@min(rest.len, 1)..];
            if (cmd.len == 0) return bad("use: mt temp run NAME <command...>", .{});
            try enter(ctx, rest[0], cmd);
        },
        .shell => {
            if (rest.len != 1) return bad("use: mt temp shell NAME", .{});
            try enter(ctx, rest[0], &.{ctx.env.get("SHELL") orelse "bash"});
        },
        .list => try list(ctx),
        .env => {
            if (rest.len != 1) return bad("use: mt temp env NAME", .{});
            try describe(ctx, try .init(ctx, rest[0]));
        },
        .rm => {
            if (rest.len == 0) return bad("which temp environment?  e.g.  mt temp rm dev", .{});
            for (rest) |name| {
                const e: Env = try .init(ctx, name);
                const l = try e.lock(ctx, .exclusive);
                defer l.release(ctx);
                if (ctx.dry_run) {
                    ui.info("would remove {s}", .{name});
                    continue;
                }
                try Io.Dir.cwd().deleteTree(ctx.io, e.dir);
                ui.success("removed temp environment {s}", .{name});
            }
        },
    }
}

fn install(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len < 2) return bad("use: mt temp install NAME <pkg...>  e.g.  mt temp install dev nodejs", .{});
    const e: Env = try .init(ctx, args[0]);
    for (args[1..]) |p| if (!mf.validPackage(p)) return bad("'{s}' isn't a nixpkgs package name; temp environments hold only nixpkgs packages", .{p});
    try ctx.needEtc();
    try gc(ctx, e.name);
    const edit: mf.Edit = .{ .add = .{ .packages = args[1..] } };
    if (ctx.dry_run) {
        for (args[1..]) |p| ui.plain("  + {s}  (nixpkgs, temp {s})", .{ p, e.name });
        return ui.info("dry run, nothing changed", .{});
    }
    try Io.Dir.cwd().createDirPath(ctx.io, e.dir);
    const l = try e.lock(ctx, .exclusive);
    defer l.release(ctx);
    const fresh = try e.meta(ctx) == null;
    errdefer if (fresh) Io.Dir.cwd().deleteTree(ctx.io, e.dir) catch {};
    apply.commit(ctx, e.target, try edit.apply(ctx.arena, try apply.load(ctx, e.target.manifest))) catch |err| {
        if (err != error.BuildFailed) return err;
        try packages.suggest(ctx, args[1..]);
        return error.Failed;
    };
    try e.touch(ctx);
    ui.success("{s} is ready: mt temp run {s} <command>", .{ e.name, e.name });
    ui.dim("    not a sandbox: programs in it run as you", .{});
}

fn enter(ctx: *const Ctx, name: []const u8, cmd: []const []const u8) !void {
    const e: Env = try .init(ctx, name);
    try gc(ctx, null);
    const l = try e.lock(ctx, .shared);
    if (try e.meta(ctx) == null) return e.missing();
    if (ctx.dry_run) return ui.command("$ {s}", .{try std.mem.join(ctx.arena, " ", cmd)});
    try e.touch(ctx);
    const env = ctx.env;
    try env.put("PATH", try ctx.path("{s}/bin:{s}", .{ e.target.profile, env.get("PATH") orelse "/run/current-system/sw/bin:/usr/bin:/bin" }));
    try env.put("XDG_DATA_DIRS", try ctx.path("{s}/share:{s}", .{ e.target.profile, env.get("XDG_DATA_DIRS") orelse "/usr/local/share:/usr/share" }));
    try env.put("MALTA_TEMP", name);
    const argv = try ctx.arena.dupe([]const u8, cmd);
    argv[0] = ctx.which(cmd[0]) orelse {
        ui.err("{s}: command not found in '{s}' or on PATH", .{ cmd[0], name });
        std.process.exit(127);
    };
    try l.keepAcrossExec();
    const err = std.process.replace(ctx.io, .{ .argv = argv, .environ_map = env });
    ui.err("couldn't run {s}: {t}", .{ cmd[0], err });
    std.process.exit(126);
}

const Row = struct { name: []const u8, packages: []const []const u8, created_ms: i64, last_used_ms: i64, expires_ms: ?i64 };

fn list(ctx: *const Ctx) !void {
    try gc(ctx, null);
    var out_rows: std.ArrayList(Row) = .empty;
    for (try names(ctx)) |n| {
        const e: Env = try .init(ctx, n);
        const m = try e.meta(ctx) orelse continue;
        const ttl = ttlMs(ctx);
        try out_rows.append(ctx.arena, .{ .name = n, .packages = (try apply.load(ctx, e.target.manifest)).packages, .created_ms = m.created_ms, .last_used_ms = m.last_used_ms, .expires_ms = if (ttl > 0) m.last_used_ms + ttl else null });
    }
    if (ctx.json) return writeJson(ctx, out_rows.items);
    if (out_rows.items.len == 0) return ui.dim("no temp environments", .{});
    var out: Out = .init(ctx);
    for (out_rows.items) |r| {
        try out.styled(.bold, r.name, 20);
        const left = if (r.expires_ms) |x| try ctx.path("{d}h left", .{@divFloor(@max(x - nowMs(ctx), 0), std.time.ms_per_hour)}) else "until reboot";
        try out.styled(.dim, left, 14);
        try out.print("{s}\n", .{try std.mem.join(ctx.arena, " ", r.packages)});
    }
    try out.flush();
}

fn describe(ctx: *const Ctx, e: Env) !void {
    const m = try e.meta(ctx) orelse return e.missing();
    const pkgs = (try apply.load(ctx, e.target.manifest)).packages;
    if (ctx.json) return writeJson(ctx, .{ .name = e.name, .packages = pkgs, .manifest = e.target.manifest, .profile = e.target.profile, .created_ms = m.created_ms, .last_used_ms = m.last_used_ms });
    var out: Out = .init(ctx);
    try out.field("Name", e.name);
    try out.field("Packages", try std.mem.join(ctx.arena, " ", pkgs));
    try out.field("Manifest", e.target.manifest);
    try out.field("Profile", e.target.profile);
    try out.field("Sandbox", "no, programs run as you");
    try out.flush();
}

fn root(ctx: *const Ctx) ![]const u8 {
    return ctx.path("{s}/temp", .{ctx.state_dir});
}

fn names(ctx: *const Ctx) ![][]const u8 {
    var out: std.ArrayList([]const u8) = .empty;
    var dir = Io.Dir.cwd().openDir(ctx.io, try root(ctx), .{ .iterate = true }) catch |e| switch (e) {
        error.FileNotFound => return out.items,
        else => return e,
    };
    defer dir.close(ctx.io);
    var it = dir.iterate();
    while (try it.next(ctx.io)) |entry| if (entry.kind == .directory and validName(entry.name)) try out.append(ctx.arena, try ctx.arena.dupe(u8, entry.name));
    std.mem.sort([]const u8, out.items, {}, struct {
        fn lt(_: void, a: []const u8, b: []const u8) bool {
            return std.mem.order(u8, a, b) == .lt;
        }
    }.lt);
    return out.items;
}

fn gc(ctx: *const Ctx, keep: ?[]const u8) !void {
    if (ctx.dry_run) return;
    const boot = try bootId(ctx);
    for (try names(ctx)) |n| {
        if (keep) |k| if (std.mem.eql(u8, k, n)) continue;
        const e: Env = try .init(ctx, n);
        const l = (files.tryLockDir(ctx, e.dir, .exclusive) catch continue) orelse continue;
        defer l.release(ctx);
        const m = try e.meta(ctx) orelse continue;
        if (!expired(nowMs(ctx), m, ttlMs(ctx), boot)) continue;
        try Io.Dir.cwd().deleteTree(ctx.io, e.dir);
        ui.dim("    temp environment {s} expired and was removed", .{n});
    }
}

fn expired(now: i64, m: Meta, ttl: i64, boot: []const u8) bool {
    if (m.boot_id.len > 0 and boot.len > 0 and !std.mem.eql(u8, m.boot_id, boot)) return true;
    return ttl > 0 and now - m.last_used_ms > ttl;
}

fn ttlMs(ctx: *const Ctx) i64 {
    const hours = std.fmt.parseInt(i32, ctx.env.get("MALTA_TEMP_TTL_HOURS") orelse "24", 10) catch 24;
    return @as(i64, @max(hours, 0)) * std.time.ms_per_hour;
}

fn bootId(ctx: *const Ctx) ![]const u8 {
    const raw = try files.read(ctx, "/proc/sys/kernel/random/boot_id") orelse return "";
    return std.mem.trim(u8, raw, " \n");
}

fn nowMs(ctx: *const Ctx) i64 {
    return Io.Timestamp.now(ctx.io, .real).toMilliseconds();
}

fn validName(name: []const u8) bool {
    if (name.len == 0 or name.len > 48 or !std.ascii.isAlphanumeric(name[0])) return false;
    for (name) |c| if (!(std.ascii.isAlphanumeric(c) or c == '-' or c == '_' or c == '.')) return false;
    return std.mem.find(u8, name, "..") == null;
}

test validName {
    for ([_][]const u8{ "dev", "a-b_c.1" }) |n| try std.testing.expect(validName(n));
    for ([_][]const u8{ "", ".x", "a..b", "a/b", "../x", "-a" }) |n| try std.testing.expect(!validName(n));
}

test expired {
    const m: Meta = .{ .created_ms = 0, .last_used_ms = 1000, .boot_id = "a" };
    try std.testing.expect(!expired(1500, m, 1000, "a"));
    try std.testing.expect(expired(2500, m, 1000, "a"));
    try std.testing.expect(!expired(2500, m, 0, "a"));
    try std.testing.expect(expired(1500, m, 1000, "b"));
}
