const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;
const ui = @import("../ui/mod.zig");
const local = @import("local.zig");
const ctr = @import("container.zig");

const runCapture = ctr.runCapture;
const spawnInherit = ctr.spawnInherit;
const printCommand = ctr.printCommand;
const exists = ctr.exists;
const setupEnvMap = ctr.setupEnvMap;
const nowMs = ctr.nowMs;

pub const image = "quay.io/toolbx/arch-toolbox:latest";
pub const prepared_image_prefix = "localhost/malta-temp-base";
pub const container_prefix = "malta-temp-";
pub const label = "malta.temp";
pub const name_label = "malta.temp.name";
pub const host_cache_in_container = "/run/host/var/cache/pacman/pkg";
pub const default_ttl_hours = 24;
pub const temp_filter = "label=malta.temp=1";

pub const Meta = struct {
    name: []const u8,
    container: []const u8,
    image: []const u8,
    image_id: []const u8 = "",
    created_ms: i64,
    last_used_ms: i64,
    boot_id: []const u8 = "",
    base_source: []const u8 = "",
    recipe_hash: []const u8 = "",
};

pub const Paths = struct {
    env: []const u8,
    home: []const u8,
    state: []const u8,
    cache: []const u8,
    config: []const u8,
    data: []const u8,
    meta: []const u8,
    pacman_conf: []const u8,
};

pub const EnvItem = ctr.EnvItem;
pub const Output = ctr.Output;
pub const Lock = ctr.Lock;

pub fn validName(name: []const u8) bool {
    if (name.len == 0 or name.len > 48) return false;
    if (!std.ascii.isAlphanumeric(name[0])) return false;
    for (name) |c| if (!(std.ascii.isAlphanumeric(c) or c == '-' or c == '_' or c == '.')) return false;
    if (std.mem.indexOf(u8, name, "..") != null) return false;
    return true;
}

pub fn containerName(allocator: std.mem.Allocator, name: []const u8) ![]const u8 {
    return std.fmt.allocPrint(allocator, "{s}{s}", .{ container_prefix, name });
}

pub fn nameFromContainer(name: []const u8) ?[]const u8 {
    if (!std.mem.startsWith(u8, name, container_prefix)) return null;
    const rest = name[container_prefix.len..];
    if (!validName(rest)) return null;
    return rest;
}

pub fn tempRoot(ctx: *const Ctx) ![]const u8 {
    return ctx.path("{s}/temp", .{ctx.state_dir});
}

pub fn paths(allocator: std.mem.Allocator, temp_root: []const u8, name: []const u8) !Paths {
    const env = try std.fmt.allocPrint(allocator, "{s}/envs/{s}", .{ temp_root, name });
    return .{
        .env = env,
        .home = try std.fmt.allocPrint(allocator, "{s}/home", .{env}),
        .state = try std.fmt.allocPrint(allocator, "{s}/state", .{env}),
        .cache = try std.fmt.allocPrint(allocator, "{s}/cache", .{env}),
        .config = try std.fmt.allocPrint(allocator, "{s}/config", .{env}),
        .data = try std.fmt.allocPrint(allocator, "{s}/data", .{env}),
        .meta = try std.fmt.allocPrint(allocator, "{s}/meta.json", .{env}),
        .pacman_conf = try std.fmt.allocPrint(allocator, "{s}/pacman-hostcache.conf", .{env}),
    };
}

pub fn rootPaths(ctx: *const Ctx, name: []const u8) !Paths {
    return paths(ctx.arena, try tempRoot(ctx), name);
}

pub fn parseMeta(allocator: std.mem.Allocator, data: []const u8) !Meta {
    return std.json.parseFromSliceLeaky(Meta, allocator, data, .{ .ignore_unknown_fields = true, .allocate = .alloc_always });
}

pub fn formatMeta(allocator: std.mem.Allocator, meta: Meta) ![]u8 {
    return std.fmt.allocPrint(allocator, "{f}\n", .{std.json.fmt(meta, .{})});
}

pub fn readBootId(io: Io, allocator: std.mem.Allocator) []const u8 {
    const raw = Io.Dir.cwd().readFileAlloc(io, "/proc/sys/kernel/random/boot_id", allocator, .limited(4096)) catch return "";
    return std.mem.trim(u8, raw, " \t\r\n");
}

pub fn expired(now_ms: i64, last_used_ms: i64, ttl_ms: i64, boot: []const u8, current_boot: []const u8) bool {
    if (boot.len > 0 and current_boot.len > 0 and !std.mem.eql(u8, boot, current_boot)) return true;
    if (ttl_ms <= 0) return false;
    return now_ms - last_used_ms > ttl_ms;
}

pub fn parseTtlHours(text: []const u8) i64 {
    const value = std.fmt.parseInt(i64, std.mem.trim(u8, text, " \t\r\n"), 10) catch return default_ttl_hours;
    return value;
}

pub fn ttlMs(ctx: *const Ctx) i64 {
    var hours: i64 = default_ttl_hours;
    if (ctx.setting("temp_ttl_hours")) |v| hours = parseTtlHours(v);
    if (ctx.env.get("MALTA_TEMP_TTL_HOURS")) |v| hours = parseTtlHours(v);
    return @max(hours, 0) * 3600 * 1000;
}

pub fn privateEnv(paths_: Paths) [4]EnvItem {
    return .{
        .{ .key = "XDG_STATE_HOME", .value = paths_.state },
        .{ .key = "XDG_CACHE_HOME", .value = paths_.cache },
        .{ .key = "XDG_CONFIG_HOME", .value = paths_.config },
        .{ .key = "XDG_DATA_HOME", .value = paths_.data },
    };
}

pub fn buildEnvItems(ctx: *const Ctx, arena: std.mem.Allocator, p: Paths) ![]EnvItem {
    var list: std.ArrayList(EnvItem) = .empty;
    const priv = privateEnv(p);
    try list.appendSlice(arena, &priv);
    const path_value = try std.fmt.allocPrint(arena, "{s}/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", .{p.home});
    try ctr.addEnv(&list, arena, "PATH", path_value);
    try ctr.addSessionEnv(ctx, arena, &list);
    if (ctx.env.get("TERM")) |v| try ctr.addEnv(&list, arena, "TERM", v);
    try ctr.addEnv(&list, arena, "USER", ctr.hostIdentity(ctx).name);
    if (exists(ctx.io, p.pacman_conf)) try ctr.addEnv(&list, arena, "MALTA_PACMAN_CONF", p.pacman_conf);
    return list.items;
}

pub fn createArgv(allocator: std.mem.Allocator, name: []const u8, image_name: []const u8, home: []const u8, host_home: []const u8, runtime_dir: []const u8, self_exe: []const u8, device_volumes: []const []const u8) ![]const []const u8 {
    const container = try containerName(allocator, name);
    const mt_vol = try std.fmt.allocPrint(allocator, "{s}:/usr/local/bin/mt:ro", .{self_exe});
    const malta_vol = try std.fmt.allocPrint(allocator, "{s}:/usr/local/bin/malta:ro", .{self_exe});
    const home_vol = try std.fmt.allocPrint(allocator, "{s}:{s}:rslave", .{ host_home, host_home });
    var mounts: std.ArrayList([]const u8) = .empty;
    try mounts.appendSlice(allocator, &.{ "/tmp:/tmp:rslave", home_vol, "/:/run/host/:rslave", "/sys:/sys:rslave" });
    if (runtime_dir.len > 0) try mounts.append(allocator, try std.fmt.allocPrint(allocator, "{s}:{s}:rslave", .{ runtime_dir, runtime_dir }));
    try mounts.appendSlice(allocator, &.{
        "/etc/hosts:/etc/hosts:ro",
        "/etc/resolv.conf:/etc/resolv.conf:ro",
        "/etc/hostname:/etc/hostname:ro",
        mt_vol,
        malta_vol,
    });
    const labels = [_]ctr.Label{
        .{ .key = label, .value = "1" },
        .{ .key = name_label, .value = name },
    };
    const env = [_]ctr.EnvItem{
        .{ .key = "HOME", .value = home },
        .{ .key = "SHELL", .value = "/bin/bash" },
        .{ .key = "container", .value = "podman" },
        .{ .key = "CONTAINER_ID", .value = container },
        .{ .key = "TERMINFO_DIRS", .value = "/usr/share/terminfo:/run/host/usr/share/terminfo" },
    };
    return ctr.createArgv(allocator, .{
        .name = container,
        .image = image_name,
        .labels = &labels,
        .env = &env,
        .mounts = mounts.items,
        .device_volumes = device_volumes,
        .privileged = true,
        .unconfined = true,
        .host_ipc = true,
        .host_network = true,
        .host_pid = true,
        .unlimited_pids = true,
        .host_ulimits = true,
        .keep_groups = true,
        .userns_keep_id = true,
        .runtime = "crun",
        .entrypoint = "/bin/sleep",
        .command = &.{"infinity"},
    });
}

pub fn createEnvArgv(ctx: *const Ctx, name: []const u8, image_ref: []const u8, home: []const u8) ![]const []const u8 {
    const host_home = ctx.env.get("HOME") orelse "/root";
    const runtime = (try ctr.userRuntimeDir(ctx, ctx.arena)) orelse "";
    const devices = try ctr.hostDeviceVolumes(ctx, ctx.arena);
    return createArgv(ctx.arena, name, image_ref, home, host_home, runtime, ctr.selfPath(ctx), devices);
}

pub fn hostCacheConf(allocator: std.mem.Allocator, text: []const u8, cache_dir: []const u8) ![]u8 {
    const replacement = try std.fmt.allocPrint(allocator, "CacheDir = {s}/", .{std.mem.trimEnd(u8, cache_dir, "/")});
    var active = false;
    var it = std.mem.splitScalar(u8, text, '\n');
    while (it.next()) |raw| {
        const line = std.mem.trim(u8, raw, " \t\r");
        if (line.len == 0 or line[0] == '#') continue;
        const eq = std.mem.findScalar(u8, line, '=') orelse continue;
        if (std.mem.eql(u8, std.mem.trim(u8, line[0..eq], " \t"), "CacheDir")) active = true;
    }
    var out: std.ArrayList(u8) = .empty;
    var inserted = false;
    it = std.mem.splitScalar(u8, text, '\n');
    var first = true;
    while (it.next()) |raw| {
        if (!first) try out.append(allocator, '\n');
        first = false;
        const line = std.mem.trim(u8, raw, " \t\r");
        var replaced = false;
        if (line.len > 0 and line[0] != '#') {
            if (std.mem.findScalar(u8, line, '=')) |eq| {
                if (std.mem.eql(u8, std.mem.trim(u8, line[0..eq], " \t"), "CacheDir")) {
                    try out.appendSlice(allocator, replacement);
                    replaced = true;
                }
            }
        }
        if (!replaced) try out.appendSlice(allocator, raw);
        if (line.len > 0 and std.mem.eql(u8, line, "[options]") and !active and !inserted) {
            try out.append(allocator, '\n');
            try out.appendSlice(allocator, replacement);
            inserted = true;
        }
    }
    return out.toOwnedSlice(allocator);
}

pub fn acquireLock(ctx: *const Ctx, name: []const u8, exclusive: bool) !ctr.Lock {
    const root = try tempRoot(ctx);
    const path = try ctx.path("{s}/locks/{s}.lock", .{ root, name });
    return ctr.acquireLock(ctx, path, exclusive);
}

pub fn readMeta(ctx: *const Ctx, p: Paths) !?Meta {
    const data = Io.Dir.cwd().readFileAlloc(ctx.io, p.meta, ctx.arena, .limited(1 << 20)) catch |e| switch (e) {
        error.FileNotFound => return null,
        else => return error.ReadFailed,
    };
    return parseMeta(ctx.arena, data) catch return error.BadMeta;
}

pub fn writeMeta(ctx: *const Ctx, p: Paths, meta: Meta) !void {
    if (std.fs.path.dirname(p.meta)) |d| try Io.Dir.cwd().createDirPath(ctx.io, d);
    const body = try formatMeta(ctx.arena, meta);
    const tmp = try ctx.path("{s}.{d}.tmp", .{ p.meta, std.os.linux.getpid() });
    try Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = tmp, .data = body });
    try Io.Dir.rename(Io.Dir.cwd(), tmp, Io.Dir.cwd(), p.meta, ctx.io);
}

pub fn stateMap(ctx: *const Ctx) !std.StringHashMapUnmanaged([]const u8) {
    return ctr.stateMap(ctx, temp_filter);
}

pub fn startAndWait(ctx: *const Ctx, container: []const u8) !void {
    return ctr.startAndWait(ctx, container, temp_filter);
}

pub fn baseContainerfile(allocator: std.mem.Allocator, source: []const u8, user: []const u8, uid: u32, gid: u32) ![]u8 {
    return std.fmt.allocPrint(allocator,
        \\FROM {s}
        \\LABEL malta.base.source="{s}"
        \\RUN pacman -Syu --noconfirm && pacman -S --needed --noconfirm sudo base-devel git mesa vulkan-intel vulkan-radeon ttf-dejavu fuse2 && (getent group {d} >/dev/null || groupadd -g {d} {s}) && (getent passwd {d} >/dev/null || useradd -m -u {d} -g {d} -s /bin/bash {s}) && printf '%s ALL=(ALL) NOPASSWD: ALL\n' "{s}" > /etc/sudoers.d/malta-temp && chmod 440 /etc/sudoers.d/malta-temp && rm -rf /var/cache/pacman/pkg/*
        \\
    , .{ source, source, gid, gid, user, uid, uid, gid, user, user });
}

pub const Base = struct {
    source: []const u8,
    recipe: []const u8,
    recipe_hash: []const u8,
    reference: []const u8,
    image_id: []const u8 = "",
};

pub fn baseSpec(ctx: *const Ctx) !Base {
    const source = ctx.env.get("MALTA_TEMP_IMAGE") orelse image;
    const id = ctr.hostIdentity(ctx);
    const recipe = try baseContainerfile(ctx.arena, source, id.name, id.uid, id.gid);
    const hash = try ctr.recipeHash(ctx.arena, recipe);
    const reference = try ctr.imageReference(ctx.arena, prepared_image_prefix, hash);
    return .{ .source = source, .recipe = recipe, .recipe_hash = hash, .reference = reference };
}

fn prepareBase(ctx: *const Ctx, force: bool) !Base {
    const b = try baseSpec(ctx);
    if (force) try ctr.pullImage(ctx, b.source);
    const root = try tempRoot(ctx);
    const built = try ctr.ensurePreparedImage(ctx, .{
        .tag_prefix = prepared_image_prefix,
        .recipe = b.recipe,
        .work_dir = try ctx.path("{s}/base", .{root}),
        .lock_path = try ctx.path("{s}/locks/base.lock", .{root}),
        .force = force,
    });
    return .{ .source = b.source, .recipe = b.recipe, .recipe_hash = built.recipe_hash, .reference = built.reference, .image_id = built.image_id };
}

pub fn ensureBaseImage(ctx: *const Ctx) !Base {
    return prepareBase(ctx, false);
}

pub fn refreshBaseImage(ctx: *const Ctx) !Base {
    return prepareBase(ctx, true);
}

pub fn baseImageId(ctx: *const Ctx, reference: []const u8) []const u8 {
    return ctr.imageId(ctx, reference);
}

pub fn pruneOldBases(ctx: *const Ctx, keep_ref: []const u8) !usize {
    const prefix = prepared_image_prefix ++ ":";
    const refs = try ctr.imageRefs(ctx, prefix);
    var used: std.ArrayList([]const u8) = .empty;
    for (try envNames(ctx, ctx.arena)) |name| {
        const p = rootPaths(ctx, name) catch continue;
        const meta = (readMeta(ctx, p) catch continue) orelse continue;
        if (meta.image_id.len > 0) try used.append(ctx.arena, meta.image_id);
        if (meta.image.len > 0) try used.append(ctx.arena, meta.image);
    }
    const keep_id = ctr.imageId(ctx, keep_ref);
    if (keep_id.len > 0) try used.append(ctx.arena, keep_id);
    var removed: usize = 0;
    for (refs) |ref| {
        if (std.mem.eql(u8, ref, keep_ref)) continue;
        var referenced = false;
        for (used.items) |u| if (std.mem.eql(u8, u, ref)) {
            referenced = true;
            break;
        };
        if (referenced) continue;
        const id = ctr.imageId(ctx, ref);
        if (id.len == 0) continue;
        for (used.items) |u| if (std.mem.eql(u8, u, id)) {
            referenced = true;
            break;
        };
        if (referenced) continue;
        if (ctr.removeImage(ctx, ref)) removed += 1;
    }
    return removed;
}

pub fn makeDirs(ctx: *const Ctx, p: Paths) !void {
    for ([_][]const u8{ p.env, p.home, p.state, p.cache, p.config, p.data }) |d| try Io.Dir.cwd().createDirPath(ctx.io, d);
}

pub fn preparePacmanConf(ctx: *const Ctx, p: Paths, container: []const u8) void {
    if (exists(ctx.io, p.pacman_conf)) return;
    var env_map = setupEnvMap(ctx, ctx.arena) catch return;
    const r = runCapture(ctx, ctx.arena, &.{ "podman", "exec", container, "cat", "/etc/pacman.conf" }, &env_map, null, 1 << 20) catch return;
    if (r.code != 0 or r.stdout.len == 0) return;
    const text = hostCacheConf(ctx.arena, r.stdout, host_cache_in_container) catch return;
    Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = p.pacman_conf, .data = text }) catch {};
}

pub fn createEnv(ctx: *const Ctx, name: []const u8) !void {
    const p = try rootPaths(ctx, name);
    if (ctx.dry_run) {
        const base = try baseSpec(ctx);
        const argv = try createEnvArgv(ctx, name, base.reference, p.home);
        printCommand(ctx.arena, argv);
        return;
    }
    const base = try ensureBaseImage(ctx);
    try makeDirs(ctx, p);
    removeEntries(ctx, name);
    const argv = try createEnvArgv(ctx, name, base.reference, p.home);
    var map = try setupEnvMap(ctx, ctx.arena);
    const code = try spawnInherit(ctx, argv, &map, null);
    if (code != 0) {
        Io.Dir.cwd().deleteTree(ctx.io, p.env) catch {};
        return error.CreateFailed;
    }
    const container = try containerName(ctx.arena, name);
    const meta: Meta = .{
        .name = name,
        .container = container,
        .image = base.reference,
        .image_id = base.image_id,
        .created_ms = nowMs(ctx.io),
        .last_used_ms = nowMs(ctx.io),
        .boot_id = readBootId(ctx.io, ctx.arena),
        .base_source = base.source,
        .recipe_hash = base.recipe_hash,
    };
    try writeMeta(ctx, p, meta);
    startAndWait(ctx, container) catch |e| {
        _ = runCapture(ctx, ctx.arena, &.{ "podman", "rm", "-f", container }, &map, null, 1 << 20) catch {};
        Io.Dir.cwd().deleteTree(ctx.io, p.env) catch {};
        return e;
    };
    ctr.setupNvidia(ctx, container);
    preparePacmanConf(ctx, p, container);
}

pub fn removeEnvironment(ctx: *const Ctx, name: []const u8) !void {
    const p = try rootPaths(ctx, name);
    const container = try containerName(ctx.arena, name);
    var map = try setupEnvMap(ctx, ctx.arena);
    var states = try stateMap(ctx);
    if (states.get(container) != null) {
        const argv = &.{ "podman", "rm", "-f", container };
        if (ctx.dry_run) {
            printCommand(ctx.arena, argv);
        } else {
            const r = try runCapture(ctx, ctx.arena, argv, &map, null, 2 << 20);
            if (r.code != 0) {
                const detail = std.mem.trim(u8, if (r.stderr.len > 0) r.stderr else r.stdout, " \t\r\n");
                ui.err("couldn't remove {s}: {s}", .{ container, detail });
                return error.RemoveFailed;
            }
        }
    }
    if (ctx.dry_run) {
        ui.command("$ rm -rf {s}", .{p.env});
        return;
    }
    Io.Dir.cwd().deleteTree(ctx.io, p.env) catch {};
    removeEntries(ctx, name);
}

pub fn envNames(ctx: *const Ctx, allocator: std.mem.Allocator) ![][]const u8 {
    const root = try tempRoot(ctx);
    const envs = try ctx.path("{s}/envs", .{root});
    var dir = Io.Dir.cwd().openDir(ctx.io, envs, .{ .iterate = true }) catch return &.{};
    defer dir.close(ctx.io);
    var list: std.ArrayList([]const u8) = .empty;
    var it = dir.iterate();
    while (it.next(ctx.io) catch null) |e| {
        if (!validName(e.name)) continue;
        try list.append(allocator, try allocator.dupe(u8, e.name));
    }
    std.mem.sort([]const u8, list.items, {}, struct {
        fn lt(_: void, a: []const u8, b: []const u8) bool {
            return std.mem.order(u8, a, b) == .lt;
        }
    }.lt);
    return list.toOwnedSlice(allocator);
}

pub fn touch(ctx: *const Ctx, p: Paths, meta: *Meta) void {
    meta.last_used_ms = nowMs(ctx.io);
    writeMeta(ctx, p, meta.*) catch {};
}

pub fn gc(ctx: *const Ctx) void {
    if (ctx.dry_run) return;
    const names = envNames(ctx, ctx.arena) catch return;
    if (names.len == 0) return;
    const now = nowMs(ctx.io);
    const ttl = ttlMs(ctx);
    const boot = readBootId(ctx.io, ctx.arena);
    var stale: std.ArrayList([]const u8) = .empty;
    for (names) |name| {
        const p = rootPaths(ctx, name) catch continue;
        const meta = (readMeta(ctx, p) catch continue) orelse continue;
        if (expired(now, meta.last_used_ms, ttl, meta.boot_id, boot)) stale.append(ctx.arena, name) catch {};
    }
    if (stale.items.len == 0) return;
    const states = stateMap(ctx) catch return;
    for (stale.items) |name| {
        const p = rootPaths(ctx, name) catch continue;
        var lock = acquireLock(ctx, name, true) catch continue;
        defer lock.release();
        const fresh = (readMeta(ctx, p) catch null) orelse continue;
        if (!expired(now, fresh.last_used_ms, ttl, fresh.boot_id, boot)) continue;
        const container = fresh.container;
        var map = setupEnvMap(ctx, ctx.arena) catch continue;
        if (states.get(container) != null) {
            _ = runCapture(ctx, ctx.arena, &.{ "podman", "rm", "-f", container }, &map, null, 2 << 20) catch {};
        }
        Io.Dir.cwd().deleteTree(ctx.io, p.env) catch {};
        removeEntries(ctx, name);
        ui.dim("removed expired temp environment {s}", .{name});
    }
}

pub fn sanitizeAppId(allocator: std.mem.Allocator, raw: []const u8) ![]const u8 {
    var out: std.ArrayList(u8) = .empty;
    for (raw) |c| {
        const ok = std.ascii.isAlphanumeric(c) or c == '-' or c == '_' or c == '.';
        try out.append(allocator, if (ok) c else '-');
    }
    while (out.items.len > 0 and out.items[0] == '-') _ = out.orderedRemove(0);
    if (out.items.len == 0) return allocator.dupe(u8, "app");
    return out.toOwnedSlice(allocator);
}

pub fn desktopEntry(allocator: std.mem.Allocator, env_name: []const u8, self_exe: []const u8, desk: local.DesktopInfo, icon: []const u8) ![]u8 {
    const name = desk.name orelse "Application";
    const comment = desk.comment orelse try std.fmt.allocPrint(allocator, "Installed in malta temp environment {s}", .{env_name});
    const exec = desk.exec orelse return error.BadDesktop;
    const categories = desk.categories orelse "Utility;";
    return std.fmt.allocPrint(allocator,
        \\[Desktop Entry]
        \\Type=Application
        \\Name={s}
        \\Comment={s}
        \\Exec="{s}" temp run {s} {s}
        \\Icon={s}
        \\Categories={s}
        \\Terminal={s}
        \\X-Malta-Temp={s}
        \\
    , .{ name, comment, self_exe, env_name, exec, icon, categories, if (desk.terminal) "true" else "false", env_name });
}

fn entryPrefix(allocator: std.mem.Allocator, env_name: []const u8) ![]const u8 {
    return std.fmt.allocPrint(allocator, "malta-temp-{s}-", .{env_name});
}

fn deletePrefixed(ctx: *const Ctx, dir_path: []const u8, prefix: []const u8) void {
    var dir = Io.Dir.cwd().openDir(ctx.io, dir_path, .{ .iterate = true }) catch return;
    defer dir.close(ctx.io);
    var names: std.ArrayList([]const u8) = .empty;
    var it = dir.iterate();
    while (it.next(ctx.io) catch null) |e| {
        if (std.mem.startsWith(u8, e.name, prefix)) names.append(ctx.arena, ctx.arena.dupe(u8, e.name) catch continue) catch {};
    }
    for (names.items) |name| {
        const full = ctx.path("{s}/{s}", .{ dir_path, name }) catch continue;
        Io.Dir.cwd().deleteFile(ctx.io, full) catch {};
    }
}

pub fn removeEntries(ctx: *const Ctx, env_name: []const u8) void {
    const prefix = entryPrefix(ctx.arena, env_name) catch return;
    deletePrefixed(ctx, ctx.apps_dir, prefix);
    const icons = ctx.path("{s}/icons", .{ctx.data_dir}) catch return;
    deletePrefixed(ctx, icons, prefix);
}

fn containerDesktopFiles(ctx: *const Ctx, p: Paths, container: []const u8) ![][]const u8 {
    const script = "for d in /usr/share/applications /usr/local/share/applications \"$1/applications\" \"$1/flatpak/exports/share/applications\" /var/lib/flatpak/exports/share/applications; do [ -d \"$d\" ] && find \"$d\" -maxdepth 1 -type f -name '*.desktop' -print; done; exit 0";
    const r = ctr.execCapture(ctx, container, &.{ "sh", "-c", script, "desk", p.data }, 1 << 20) orelse return &.{};
    var out: std.ArrayList([]const u8) = .empty;
    var it = std.mem.splitScalar(u8, r.stdout, '\n');
    while (it.next()) |line| {
        const trimmed = std.mem.trim(u8, line, " \t\r");
        if (std.mem.startsWith(u8, trimmed, "/") and std.mem.endsWith(u8, trimmed, ".desktop")) try out.append(ctx.arena, trimmed);
    }
    return out.items;
}

fn containerIconPath(ctx: *const Ctx, p: Paths, container: []const u8, icon: []const u8) ?[]const u8 {
    if (icon.len == 0) return null;
    if (icon[0] == '/') {
        if (std.mem.indexOf(u8, icon, "..") != null) return null;
        const r = ctr.execCapture(ctx, container, &.{ "sh", "-c", "test -f \"$1\" && printf '%s\\n' \"$1\"", "icon", icon }, 4096) orelse return null;
        const path = std.mem.trim(u8, r.stdout, " \t\r\n");
        if (path.len > 0) return path;
        return null;
    }
    if (std.mem.indexOfAny(u8, icon, "/\n\r") != null) return null;
    const script = "for d in /usr/share/icons /usr/share/pixmaps /usr/local/share/icons \"$2/flatpak/exports/share/icons\" /var/lib/flatpak/exports/share/icons; do [ -d \"$d\" ] || continue; f=$(find \"$d\" -type f \\( -name \"$1.svg\" -o -name \"$1.png\" -o -name \"$1.xpm\" \\) -print -quit 2>/dev/null); [ -n \"$f\" ] && { printf '%s\\n' \"$f\"; exit 0; }; done; exit 1";
    const r = ctr.execCapture(ctx, container, &.{ "sh", "-c", script, "icon", icon, p.data }, 4096) orelse return null;
    const path = std.mem.trim(u8, r.stdout, " \t\r\n");
    if (path.len > 0) return path;
    return null;
}

pub fn exportEntries(ctx: *const Ctx, env_name: []const u8, container: []const u8) void {
    removeEntries(ctx, env_name);
    const prefix = entryPrefix(ctx.arena, env_name) catch return;
    const self_exe = ctr.selfPath(ctx);
    const icons_dir = ctx.path("{s}/icons", .{ctx.data_dir}) catch return;
    const p = rootPaths(ctx, env_name) catch return;
    const files = containerDesktopFiles(ctx, p, container) catch return;
    if (files.len == 0) return;
    Io.Dir.cwd().createDirPath(ctx.io, ctx.apps_dir) catch return;
    for (files) |path| {
        const r = ctr.execCapture(ctx, container, &.{ "cat", path }, 1 << 16) orelse continue;
        const desk = local.parseDesktop(r.stdout);
        if (desk.hidden or desk.no_display) continue;
        const name = desk.name orelse continue;
        if (name.len == 0 or desk.exec == null or desk.exec.?.len == 0) continue;
        const base = std.fs.path.basename(path);
        const stem = base[0 .. base.len - ".desktop".len];
        const id = sanitizeAppId(ctx.arena, stem) catch continue;
        var icon_value: []const u8 = "application-x-executable";
        if (desk.icon) |icon_name| {
            if (containerIconPath(ctx, p, container, icon_name)) |icon_path| {
                const ext = std.fs.path.extension(icon_path);
                const icon_dest = ctx.path("{s}/{s}{s}{s}", .{ icons_dir, prefix, id, if (ext.len > 0) ext else ".png" }) catch continue;
                const ir = ctr.execCapture(ctx, container, &.{ "cat", icon_path }, 4 << 20) orelse null;
                if (ir) |icon_bytes| {
                    Io.Dir.cwd().createDirPath(ctx.io, icons_dir) catch {};
                    if (Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = icon_dest, .data = icon_bytes.stdout })) |_| {
                        icon_value = icon_dest;
                    } else |_| {}
                }
            }
        }
        const body = desktopEntry(ctx.arena, env_name, self_exe, desk, icon_value) catch continue;
        const dest = ctx.path("{s}/{s}{s}.desktop", .{ ctx.apps_dir, prefix, id }) catch continue;
        Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = dest, .data = body }) catch {};
    }
}

test "names" {
    try std.testing.expect(validName("dev"));
    try std.testing.expect(validName("dev-2_a.b"));
    try std.testing.expect(!validName(""));
    try std.testing.expect(!validName("-dev"));
    try std.testing.expect(!validName("dev/1"));
    try std.testing.expect(!validName("a..b"));
    const container = try containerName(std.testing.allocator, "dev");
    defer std.testing.allocator.free(container);
    try std.testing.expectEqualStrings("malta-temp-dev", container);
    try std.testing.expectEqualStrings("dev", nameFromContainer(container).?);
    try std.testing.expect(nameFromContainer("other") == null);
}

test "paths and metadata round-trip" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const p = try paths(a, "/state/malta/temp", "dev");
    try std.testing.expectEqualStrings("/state/malta/temp/envs/dev/home", p.home);
    try std.testing.expectEqualStrings("/state/malta/temp/envs/dev/meta.json", p.meta);
    const meta: Meta = .{ .name = "dev", .container = "malta-temp-dev", .image = image, .image_id = "sha256:abc", .created_ms = 1, .last_used_ms = 2, .boot_id = "boot" };
    const text = try formatMeta(a, meta);
    const back = try parseMeta(a, text);
    try std.testing.expectEqualStrings("dev", back.name);
    try std.testing.expectEqualStrings("sha256:abc", back.image_id);
    try std.testing.expectEqual(@as(i64, 2), back.last_used_ms);
    const old = try parseMeta(a, "{\"name\":\"old\",\"container\":\"malta-temp-old\",\"image\":\"localhost/malta-temp-base:v3\",\"created_ms\":1,\"last_used_ms\":2}\n");
    try std.testing.expectEqualStrings("", old.base_source);
    try std.testing.expectEqualStrings("", old.recipe_hash);
}

test "expiry uses boot id and ttl" {
    try std.testing.expect(expired(100, 10, 50, "a", "b"));
    try std.testing.expect(!expired(100, 60, 50, "a", "a"));
    try std.testing.expect(expired(100, 10, 50, "a", "a"));
    try std.testing.expect(!expired(100, 10, 0, "a", "a"));
    try std.testing.expectEqual(@as(i64, 24), parseTtlHours("bad"));
    try std.testing.expectEqual(@as(i64, 0), parseTtlHours("0"));
}

test "create argv has podman labels no entry and malta binary" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const image_ref = try std.fmt.allocPrint(a, "{s}:0123456789abcdef", .{prepared_image_prefix});
    const argv = try createArgv(a, "dev", image_ref, "/state/home", "/home/u", "/run/user/1000", "/home/u/.local/bin/mt", &.{"/dev/dri:/dev/dri"});
    const joined = try std.mem.join(a, " ", argv);
    try std.testing.expect(std.mem.startsWith(u8, joined, "podman create --name malta-temp-dev --privileged"));
    try std.testing.expect(std.mem.indexOf(u8, joined, "--label malta.temp=1 --label malta.temp.name=dev") != null);
    try std.testing.expect(std.mem.indexOf(u8, joined, "/usr/local/bin/mt:ro") != null);
    try std.testing.expect(std.mem.indexOf(u8, joined, "/home/u:/home/u:rslave") != null);
    try std.testing.expect(std.mem.indexOf(u8, joined, "/run/user/1000:/run/user/1000:rslave") != null);
    try std.testing.expect(std.mem.indexOf(u8, joined, "--runtime=crun") != null);
    try std.testing.expect(std.mem.indexOf(u8, joined, "--userns keep-id:size=65536") != null);
    try std.testing.expect(std.mem.indexOf(u8, joined, try std.fmt.allocPrint(a, "--entrypoint /bin/sleep {s} infinity", .{image_ref})) != null);
}

test "host cache config replaces or inserts cachedir" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const replaced = try hostCacheConf(a, "[options]\nCacheDir = /var/cache/pacman/pkg/\nSigLevel = Required\n[core]\nServer = x\n", "/run/host/var/cache/pacman/pkg");
    try std.testing.expectEqualStrings("[options]\nCacheDir = /run/host/var/cache/pacman/pkg/\nSigLevel = Required\n[core]\nServer = x\n", replaced);
    const inserted = try hostCacheConf(a, "[options]\nSigLevel = Required\n[core]\nServer = x\n", "/run/host/var/cache/pacman/pkg");
    try std.testing.expectEqualStrings("[options]\nCacheDir = /run/host/var/cache/pacman/pkg/\nSigLevel = Required\n[core]\nServer = x\n", inserted);
}

test "base containerfile includes user sudo drivers and fuse" {
    const cf = try baseContainerfile(std.testing.allocator, image, "gabriel", 1000, 1000);
    defer std.testing.allocator.free(cf);
    try std.testing.expect(std.mem.indexOf(u8, cf, "FROM quay.io/toolbx/arch-toolbox:latest") != null);
    try std.testing.expect(std.mem.indexOf(u8, cf, "useradd -m -u 1000 -g 1000 -s /bin/bash gabriel") != null);
    try std.testing.expect(std.mem.indexOf(u8, cf, "getent group 1000") != null);
    try std.testing.expect(std.mem.indexOf(u8, cf, "getent passwd 1000") != null);
    try std.testing.expect(std.mem.indexOf(u8, cf, "NOPASSWD: ALL") != null);
    try std.testing.expect(std.mem.indexOf(u8, cf, "pacman -Syu --noconfirm") != null);
    try std.testing.expect(std.mem.indexOf(u8, cf, "fuse2") != null);
}

test "temp desktop entries wrap exec in mt temp run" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    try std.testing.expectEqualStrings("firefox-esr", try sanitizeAppId(a, "firefox esr"));
    try std.testing.expectEqualStrings("org.gnome.Calculator", try sanitizeAppId(a, "org.gnome.Calculator"));
    try std.testing.expectEqualStrings("app", try sanitizeAppId(a, "///"));
    const body = try desktopEntry(a, "dev", "/home/u/.local/bin/mt", .{ .name = "Firefox", .comment = "Web browser", .exec = "firefox %U", .categories = "Network;", .terminal = false }, "/icons/firefox.png");
    try std.testing.expect(std.mem.indexOf(u8, body, "Exec=\"/home/u/.local/bin/mt\" temp run dev firefox %U\n") != null);
    try std.testing.expect(std.mem.indexOf(u8, body, "Name=Firefox\n") != null);
    try std.testing.expect(std.mem.indexOf(u8, body, "Icon=/icons/firefox.png\n") != null);
    try std.testing.expect(std.mem.indexOf(u8, body, "X-Malta-Temp=dev\n") != null);
}
