const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const temp = @import("../core/temp.zig");
const ctr = @import("../core/container.zig");
const ui = @import("../ui/mod.zig");

const usage =
    \\  mt temp install NAME <pkg...>    create if needed and install through malta inside it
    \\  mt temp run NAME <cmd...>        run a command in the environment, exact exit code
    \\  mt temp shell NAME               interactive shell in the environment
    \\  mt temp list                     malta-managed temp environments and their state
    \\  mt temp rm NAME [NAME...]        remove containers, homes and metadata
    \\  mt temp env NAME                 show an environment's paths, image and state
    \\  mt temp base [--refresh]         show, refresh or prune the cached base image
    \\  mt temp run NAME -- mt list      see what is installed inside
    \\  environments are unsandboxed; they isolate package files and package-manager state only
;

pub fn run(ctx: *const Ctx, args: []const []const u8) !u8 {
    if (args.len == 0) {
        ui.err("what should temp do?", .{});
        ui.plain("{s}", .{usage});
        return error.BadArgs;
    }
    const sub = args[0];
    const rest = args[1..];
    if (std.mem.eql(u8, sub, "help") or std.mem.eql(u8, sub, "--help") or std.mem.eql(u8, sub, "-h")) {
        ui.plain("{s}", .{usage});
        return 0;
    }
    try ctr.checkPrereqs(ctx);
    if (std.mem.eql(u8, sub, "install") or std.mem.eql(u8, sub, "add") or std.mem.eql(u8, sub, "i")) return cmdInstall(ctx, rest);
    if (std.mem.eql(u8, sub, "run") or std.mem.eql(u8, sub, "exec")) return cmdRun(ctx, rest);
    if (std.mem.eql(u8, sub, "shell")) return cmdShell(ctx, rest);
    if (std.mem.eql(u8, sub, "list") or std.mem.eql(u8, sub, "ls")) return cmdList(ctx);
    if (std.mem.eql(u8, sub, "rm") or std.mem.eql(u8, sub, "remove")) return cmdRm(ctx, rest);
    if (std.mem.eql(u8, sub, "env")) return cmdEnv(ctx, rest);
    if (std.mem.eql(u8, sub, "base")) return cmdBase(ctx, rest);
    ui.err("unknown temp command: {s}", .{sub});
    ui.plain("{s}", .{usage});
    return error.BadArgs;
}

fn checkName(name: []const u8) !void {
    if (temp.validName(name)) return;
    ui.err("temp environment names use letters, digits, '-', '_' and '.', starting with a letter or digit: {s}", .{name});
    return error.BadArgs;
}

fn workdir(ctx: *const Ctx) ![]const u8 {
    const cwd = try std.process.currentPathAlloc(ctx.io, ctx.arena);
    const home = ctx.env.get("HOME") orelse "/";
    return ctr.workdir(ctx.arena, cwd, home);
}

fn execOptions(ctx: *const Ctx, p: temp.Paths, tty: bool) !ctr.ExecOptions {
    const env = try temp.buildEnvItems(ctx, ctx.arena, p);
    return .{
        .uid = std.os.linux.getuid(),
        .gid = std.os.linux.getgid(),
        .workdir = try workdir(ctx),
        .env = env,
        .interactive = true,
        .tty = tty,
    };
}

fn loadMeta(ctx: *const Ctx, p: temp.Paths, name: []const u8) !temp.Meta {
    const meta = temp.readMeta(ctx, p) catch {
        ui.err("can't read metadata for '{s}'", .{name});
        return error.TempFailed;
    } orelse {
        ui.err("no temp environment called '{s}'", .{name});
        return error.TempFailed;
    };
    return meta;
}

fn ensureContainer(ctx: *const Ctx, meta: temp.Meta, name: []const u8) !bool {
    const states = temp.stateMap(ctx) catch {
        ui.err("couldn't read podman container state", .{});
        return error.TempFailed;
    };
    const state = states.get(meta.container) orelse {
        ui.err("'{s}' has metadata but its container is missing; remove it with: mt temp rm {s}", .{ name, name });
        return error.TempFailed;
    };
    return std.mem.eql(u8, state, "running");
}

fn startEnv(ctx: *const Ctx, meta: temp.Meta, name: []const u8) !void {
    temp.startAndWait(ctx, meta.container) catch {
        ui.err("couldn't start temp environment '{s}'", .{name});
        return error.TempFailed;
    };
}

fn buildInner(ctx: *const Ctx, p: temp.Paths, meta: temp.Meta, cmd: []const []const u8, tty: bool) ![]const []const u8 {
    const opts = try execOptions(ctx, p, tty);
    return ctr.execArgv(ctx.arena, meta.container, cmd, opts);
}

fn cmdInstall(ctx: *const Ctx, args: []const []const u8) !u8 {
    var pos: std.ArrayList([]const u8) = .empty;
    var skip_review = false;
    for (args) |a| {
        if (std.mem.eql(u8, a, "--skip-review")) {
            skip_review = true;
        } else try pos.append(ctx.arena, a);
    }
    if (pos.items.len == 0) {
        ui.err("what should the temp environment install?  e.g.  mt temp install dev firefox", .{});
        return error.BadArgs;
    }
    const name = pos.items[0];
    try checkName(name);
    const packages = pos.items[1..];
    if (packages.len == 0) {
        ui.err("what should '{s}' install?  e.g.  mt temp install {s} firefox", .{ name, name });
        return error.BadArgs;
    }
    temp.gc(ctx);
    const p = try temp.rootPaths(ctx, name);
    var lock = temp.acquireLock(ctx, name, true) catch |e| switch (e) {
        error.Busy => {
            ui.err("temp environment '{s}' is busy with another operation", .{name});
            return error.TempFailed;
        },
        else => return e,
    };
    defer lock.release();

    var meta = temp.readMeta(ctx, p) catch {
        ui.err("can't read metadata for '{s}'", .{name});
        return error.TempFailed;
    };
    var created = false;
    if (meta == null) {
        if (!ctx.dry_run) {
            try temp.createEnv(ctx, name);
            ui.success("created temp environment {s}", .{name});
            meta = temp.readMeta(ctx, p) catch null;
            if (meta == null) {
                ui.err("metadata for '{s}' is missing after creation", .{name});
                return error.TempFailed;
            }
            created = true;
        }
    }

    var inner: std.ArrayList([]const u8) = .empty;
    try inner.append(ctx.arena, "/usr/local/bin/mt");
    if (ctx.yes) try inner.append(ctx.arena, "-y");
    if (ctx.verbose) try inner.append(ctx.arena, "-v");
    if (skip_review) try inner.append(ctx.arena, "--skip-review");
    try inner.append(ctx.arena, "install");
    try inner.appendSlice(ctx.arena, packages);

    if (ctx.dry_run) {
        if (meta == null) {
            const spec = try temp.baseSpec(ctx);
            const create = try temp.createEnvArgv(ctx, name, spec.reference, p.home);
            ctr.printCommand(ctx.arena, create);
        }
        const opts = try execOptions(ctx, p, ui.stdinIsInteractive() and ui.stdoutIsInteractive());
        const argv = try ctr.execArgv(ctx.arena, try temp.containerName(ctx.arena, name), inner.items, opts);
        ctr.printCommand(ctx.arena, argv);
        return 0;
    }

    var m = meta.?;
    if (!created) {
        if (!try ensureContainer(ctx, m, name)) try startEnv(ctx, m, name);
        temp.preparePacmanConf(ctx, p, m.container);
    }
    temp.touch(ctx, p, &m);
    const tty = ui.stdinIsInteractive() and ui.stdoutIsInteractive();
    const opts = try execOptions(ctx, p, tty);
    const argv = try ctr.execArgv(ctx.arena, m.container, inner.items, opts);
    var env_map = try ctr.setupEnvMap(ctx, ctx.arena);
    const code = ctr.spawnInherit(ctx, argv, &env_map, null) catch |e| {
        ui.err("couldn't run install in '{s}' ({s})", .{ name, @errorName(e) });
        return error.TempFailed;
    };
    if (code == 0) temp.exportEntries(ctx, name, m.container);
    return code;
}

fn cmdRun(ctx: *const Ctx, args: []const []const u8) !u8 {
    if (args.len == 0) {
        ui.err("which temp environment?  e.g.  mt temp run dev <command...>", .{});
        return error.BadArgs;
    }
    const name = args[0];
    try checkName(name);
    var cmd = args[1..];
    if (cmd.len > 0 and std.mem.eql(u8, cmd[0], "--")) cmd = cmd[1..];
    if (cmd.len == 0) {
        ui.err("what should run in '{s}'?  e.g.  mt temp run {s} sh", .{ name, name });
        return error.BadArgs;
    }
    temp.gc(ctx);
    const p = try temp.rootPaths(ctx, name);
    var lock = temp.acquireLock(ctx, name, false) catch |e| switch (e) {
        error.Busy => {
            ui.err("temp environment '{s}' is busy with a package change", .{name});
            return error.TempFailed;
        },
        else => return e,
    };
    defer lock.release();
    var meta = try loadMeta(ctx, p, name);
    if (ctx.dry_run) {
        const tty = ui.stdinIsInteractive() and ui.stdoutIsInteractive();
        const argv = try buildInner(ctx, p, meta, cmd, tty);
        ctr.printCommand(ctx.arena, argv);
        return 0;
    }
    if (!try ensureContainer(ctx, meta, name)) try startEnv(ctx, meta, name);
    temp.touch(ctx, p, &meta);
    const tty = ui.stdinIsInteractive() and ui.stdoutIsInteractive();
    const argv = try buildInner(ctx, p, meta, cmd, tty);
    var env_map = try ctr.setupEnvMap(ctx, ctx.arena);
    return ctr.spawnInherit(ctx, argv, &env_map, null) catch |e| {
        ui.err("couldn't run in '{s}' ({s})", .{ name, @errorName(e) });
        return error.TempFailed;
    };
}

fn cmdShell(ctx: *const Ctx, args: []const []const u8) !u8 {
    if (args.len != 1) {
        ui.err("usage: mt temp shell NAME", .{});
        return error.BadArgs;
    }
    const name = args[0];
    try checkName(name);
    if (!ui.stdinIsInteractive() or !ui.stdoutIsInteractive()) {
        ui.err("mt temp shell needs an interactive terminal; use mt temp run {s} sh", .{name});
        return error.BadArgs;
    }
    temp.gc(ctx);
    const p = try temp.rootPaths(ctx, name);
    var lock = temp.acquireLock(ctx, name, false) catch |e| switch (e) {
        error.Busy => {
            ui.err("temp environment '{s}' is busy with a package change", .{name});
            return error.TempFailed;
        },
        else => return e,
    };
    defer lock.release();
    var meta = try loadMeta(ctx, p, name);
    if (ctx.dry_run) {
        const argv = try buildInner(ctx, p, meta, &.{"bash"}, true);
        ctr.printCommand(ctx.arena, argv);
        return 0;
    }
    if (!try ensureContainer(ctx, meta, name)) try startEnv(ctx, meta, name);
    temp.touch(ctx, p, &meta);
    const argv = try buildInner(ctx, p, meta, &.{"bash"}, true);
    var env_map = try ctr.setupEnvMap(ctx, ctx.arena);
    return ctr.spawnInherit(ctx, argv, &env_map, null) catch |e| {
        ui.err("couldn't start shell in '{s}' ({s})", .{ name, @errorName(e) });
        return error.TempFailed;
    };
}

fn padRight(allocator: std.mem.Allocator, s: []const u8, width: usize) ![]const u8 {
    if (s.len >= width) return s;
    const out = try allocator.alloc(u8, width);
    @memcpy(out[0..s.len], s);
    @memset(out[s.len..], ' ');
    return out;
}

fn cmdList(ctx: *const Ctx) !u8 {
    temp.gc(ctx);
    const states = temp.stateMap(ctx) catch {
        ui.err("couldn't read podman container state", .{});
        return error.TempFailed;
    };
    var names: std.ArrayList([]const u8) = .empty;
    try names.appendSlice(ctx.arena, try temp.envNames(ctx, ctx.arena));
    var it = states.iterator();
    while (it.next()) |e| {
        if (temp.nameFromContainer(e.key_ptr.*)) |n| {
            var present = false;
            for (names.items) |x| if (std.mem.eql(u8, x, n)) {
                present = true;
                break;
            };
            if (!present) try names.append(ctx.arena, try ctx.arena.dupe(u8, n));
        }
    }
    std.mem.sort([]const u8, names.items, {}, struct {
        fn lt(_: void, a: []const u8, b: []const u8) bool {
            return std.mem.order(u8, a, b) == .lt;
        }
    }.lt);
    if (names.items.len == 0) {
        ui.dim("no temp environments", .{});
        return 0;
    }
    var out = Out.init(ctx.arena);
    out.styled(.bold, try padRight(ctx.arena, "NAME", 20));
    out.print("  ", .{});
    out.styled(.bold, try padRight(ctx.arena, "STATE", 12));
    out.print("  ", .{});
    out.styled(.bold, "CONTAINER");
    out.print("\n", .{});
    for (names.items) |name| {
        const container = try temp.containerName(ctx.arena, name);
        const state = states.get(container) orelse "missing";
        out.styled(.bold, try padRight(ctx.arena, name, 20));
        out.print("  ", .{});
        const style: ui.Style = if (std.mem.eql(u8, state, "running")) .green else if (std.mem.eql(u8, state, "missing")) .red else .dim;
        out.styled(style, try padRight(ctx.arena, state, 12));
        out.print("  {s}\n", .{container});
    }
    out.flush();
    return 0;
}

fn cmdRm(ctx: *const Ctx, args: []const []const u8) !u8 {
    if (args.len == 0) {
        ui.err("which temp environment?  e.g.  mt temp rm dev", .{});
        return error.BadArgs;
    }
    var failed = false;
    const states = temp.stateMap(ctx) catch {
        ui.err("couldn't read podman container state", .{});
        return error.TempFailed;
    };
    for (args) |name| {
        try checkName(name);
        const p = try temp.rootPaths(ctx, name);
        var lock = temp.acquireLock(ctx, name, true) catch |e| switch (e) {
            error.Busy => {
                ui.err("temp environment '{s}' is busy with an active operation; close it first", .{name});
                failed = true;
                continue;
            },
            else => return e,
        };
        defer lock.release();
        const container = try temp.containerName(ctx.arena, name);
        const has_container = states.get(container) != null;
        const has_dir = ctr.exists(ctx.io, p.env);
        if (!has_container and !has_dir) {
            ui.err("no temp environment called '{s}'", .{name});
            failed = true;
            continue;
        }
        temp.removeEnvironment(ctx, name) catch {
            failed = true;
            continue;
        };
        if (!ctx.dry_run) ui.success("removed temp environment {s}", .{name});
    }
    if (failed) return error.TempFailed;
    return 0;
}

fn kv(key: []const u8, value: []const u8) !void {
    const pad = if (key.len < 14) 14 - key.len else 2;
    const spaces = "              ";
    ui.plain("{s}{s}{s}", .{ key, spaces[0..pad], value });
}

fn cmdBase(ctx: *const Ctx, args: []const []const u8) !u8 {
    var refresh = false;
    var prune = false;
    for (args) |a| {
        if (std.mem.eql(u8, a, "--refresh")) {
            refresh = true;
        } else if (std.mem.eql(u8, a, "--prune")) {
            prune = true;
        } else if (std.mem.eql(u8, a, "help") or std.mem.eql(u8, a, "--help") or std.mem.eql(u8, a, "-h")) {
            ui.plain("usage: mt temp base [--refresh] [--prune]", .{});
            return 0;
        } else {
            ui.err("usage: mt temp base [--refresh] [--prune]", .{});
            return error.BadArgs;
        }
    }
    var spec = try temp.baseSpec(ctx);
    var image_id = if (refresh) "" else temp.baseImageId(ctx, spec.reference);
    if (refresh) {
        const refreshed = try temp.refreshBaseImage(ctx);
        spec = refreshed;
        image_id = refreshed.image_id;
    }
    try kv("source", spec.source);
    try kv("recipe", spec.recipe_hash);
    try kv("image", spec.reference);
    if (image_id.len > 0) {
        try kv("image_id", image_id);
    } else if (!ctx.dry_run) {
        ui.dim("not built yet; the first mt temp install prepares it", .{});
    }
    if (refresh and !ctx.dry_run) {
        ui.success("refreshed base image {s}", .{spec.reference});
        ui.dim("new temp environments use it; existing environments keep their filesystem", .{});
    }
    if (prune) {
        const removed = try temp.pruneOldBases(ctx, spec.reference);
        if (removed > 0 and !ctx.dry_run) ui.dim("pruned {d} unused base image(s)", .{removed});
    }
    return 0;
}

fn cmdEnv(ctx: *const Ctx, args: []const []const u8) !u8 {
    if (args.len != 1) {
        ui.err("usage: mt temp env NAME", .{});
        return error.BadArgs;
    }
    const name = args[0];
    try checkName(name);
    const p = try temp.rootPaths(ctx, name);
    const meta = try loadMeta(ctx, p, name);
    const states: ?std.StringHashMapUnmanaged([]const u8) = temp.stateMap(ctx) catch null;
    const state = if (states) |s| (s.get(meta.container) orelse "missing") else "unknown";
    try kv("name", meta.name);
    try kv("container", meta.container);
    try kv("state", state);
    try kv("image", meta.image);
    if (meta.image_id.len > 0) try kv("image_id", meta.image_id);
    if (meta.base_source.len > 0) try kv("base_source", meta.base_source);
    if (meta.recipe_hash.len > 0) try kv("recipe_hash", meta.recipe_hash);
    try kv("home", p.home);
    try kv("xdg_state_home", p.state);
    try kv("xdg_cache_home", p.cache);
    try kv("xdg_config_home", p.config);
    try kv("xdg_data_home", p.data);
    var cbuf: [32]u8 = undefined;
    try kv("created_ms", try std.fmt.bufPrint(&cbuf, "{d}", .{meta.created_ms}));
    var lbuf: [32]u8 = undefined;
    try kv("last_used_ms", try std.fmt.bufPrint(&lbuf, "{d}", .{meta.last_used_ms}));
    return 0;
}
