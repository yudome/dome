const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;
const ui = @import("../ui/mod.zig");
const proc = @import("../ctx.zig");

pub const Output = struct { code: u8, stdout: []const u8, stderr: []const u8 };

pub const EnvItem = struct { key: []const u8, value: []const u8 };

pub const Lock = struct {
    file: Io.File,
    io: Io,

    pub fn release(self: *Lock) void {
        self.file.unlock(self.io);
        self.file.close(self.io);
    }
};

pub fn nowMs(io: Io) i64 {
    return @intCast(@divTrunc(Io.Timestamp.now(io, .real).toNanoseconds(), std.time.ns_per_ms));
}

pub fn exists(io: Io, path: []const u8) bool {
    Io.Dir.cwd().access(io, path, .{}) catch return false;
    return true;
}

pub fn isDir(io: Io, path: []const u8) bool {
    const st = Io.Dir.cwd().statFile(io, path, .{}) catch return false;
    return st.kind == .directory;
}

pub fn userRuntimeDir(ctx: *const Ctx, allocator: std.mem.Allocator) !?[]const u8 {
    const canonical = try std.fmt.allocPrint(allocator, "/run/user/{d}", .{std.os.linux.getuid()});
    if (isDir(ctx.io, canonical)) return canonical;
    if (ctx.env.get("XDG_RUNTIME_DIR")) |v| if (v.len > 0 and isDir(ctx.io, v)) return v;
    return null;
}

pub fn sessionRuntimeDir(ctx: *const Ctx, allocator: std.mem.Allocator) !?[]const u8 {
    if (ctx.env.get("XDG_RUNTIME_DIR")) |v| if (v.len > 0 and isDir(ctx.io, v)) return v;
    return userRuntimeDir(ctx, allocator);
}

pub fn workdir(allocator: std.mem.Allocator, cwd: []const u8, home: []const u8) ![]const u8 {
    if (std.mem.eql(u8, cwd, home) or (std.mem.startsWith(u8, cwd, home) and cwd.len > home.len and cwd[home.len] == '/')) return cwd;
    if (std.mem.eql(u8, cwd, "/tmp") or std.mem.startsWith(u8, cwd, "/tmp/")) return cwd;
    if (std.mem.eql(u8, cwd, "/run/host") or std.mem.startsWith(u8, cwd, "/run/host/")) return cwd;
    if (std.mem.eql(u8, cwd, "/")) return "/run/host";
    return std.fmt.allocPrint(allocator, "/run/host{s}", .{cwd});
}

pub fn findWayland(io: Io, allocator: std.mem.Allocator, runtime: []const u8) ?[]const u8 {
    var dir = Io.Dir.cwd().openDir(io, runtime, .{ .iterate = true }) catch return null;
    defer dir.close(io);
    var it = dir.iterate();
    while (it.next(io) catch null) |e| {
        if (!std.mem.startsWith(u8, e.name, "wayland-") or std.mem.endsWith(u8, e.name, ".lock")) continue;
        return allocator.dupe(u8, e.name) catch null;
    }
    return null;
}

pub fn findHyprSignature(io: Io, allocator: std.mem.Allocator, runtime: []const u8) ?[]const u8 {
    const dir_path = std.fmt.allocPrint(allocator, "{s}/hypr", .{runtime}) catch return null;
    var dir = Io.Dir.cwd().openDir(io, dir_path, .{ .iterate = true }) catch return null;
    defer dir.close(io);
    var it = dir.iterate();
    while (it.next(io) catch null) |e| {
        if (e.name.len == 0 or std.mem.startsWith(u8, e.name, ".")) continue;
        return allocator.dupe(u8, e.name) catch null;
    }
    return null;
}

pub fn findDisplay(io: Io, allocator: std.mem.Allocator) ?[]const u8 {
    var dir = Io.Dir.cwd().openDir(io, "/tmp/.X11-unix", .{ .iterate = true }) catch return null;
    defer dir.close(io);
    var it = dir.iterate();
    while (it.next(io) catch null) |e| {
        if (e.name.len < 2 or e.name[0] != 'X') continue;
        var digits = true;
        for (e.name[1..]) |c| if (!std.ascii.isDigit(c)) {
            digits = false;
            break;
        };
        if (!digits) continue;
        return std.fmt.allocPrint(allocator, ":{s}", .{e.name[1..]}) catch null;
    }
    return null;
}

pub fn addEnv(list: *std.ArrayList(EnvItem), arena: std.mem.Allocator, key: []const u8, value: []const u8) !void {
    if (value.len == 0) return;
    try list.append(arena, .{ .key = key, .value = value });
}

pub fn addSessionEnv(ctx: *const Ctx, arena: std.mem.Allocator, list: *std.ArrayList(EnvItem)) !void {
    if (try sessionRuntimeDir(ctx, arena)) |rt| {
        try addEnv(list, arena, "XDG_RUNTIME_DIR", rt);
        try addEnv(list, arena, "WAYLAND_DISPLAY", ctx.env.get("WAYLAND_DISPLAY") orelse (findWayland(ctx.io, arena, rt) orelse ""));
        try addEnv(list, arena, "DISPLAY", ctx.env.get("DISPLAY") orelse (findDisplay(ctx.io, arena) orelse ""));
        if (ctx.env.get("XAUTHORITY")) |v| try addEnv(list, arena, "XAUTHORITY", v);
        const bus = ctx.env.get("DBUS_SESSION_BUS_ADDRESS") orelse blk: {
            const p_bus = try std.fmt.allocPrint(arena, "{s}/bus", .{rt});
            break :blk if (exists(ctx.io, p_bus)) try std.fmt.allocPrint(arena, "unix:path={s}", .{p_bus}) else "";
        };
        try addEnv(list, arena, "DBUS_SESSION_BUS_ADDRESS", bus);
        const pulse = ctx.env.get("PULSE_SERVER") orelse blk: {
            const p_pulse = try std.fmt.allocPrint(arena, "{s}/pulse/native", .{rt});
            break :blk if (exists(ctx.io, p_pulse)) try std.fmt.allocPrint(arena, "unix:{s}", .{p_pulse}) else "";
        };
        try addEnv(list, arena, "PULSE_SERVER", pulse);
        const hypr = ctx.env.get("HYPRLAND_INSTANCE_SIGNATURE") orelse (findHyprSignature(ctx.io, arena, rt) orelse "");
        if (hypr.len > 0) {
            try addEnv(list, arena, "HYPRLAND_INSTANCE_SIGNATURE", hypr);
            try addEnv(list, arena, "XDG_CURRENT_DESKTOP", ctx.env.get("XDG_CURRENT_DESKTOP") orelse "Hyprland");
        } else if (ctx.env.get("XDG_CURRENT_DESKTOP")) |v| try addEnv(list, arena, "XDG_CURRENT_DESKTOP", v);
        const session_type = ctx.env.get("XDG_SESSION_TYPE") orelse if (ctx.env.get("WAYLAND_DISPLAY") != null or findWayland(ctx.io, arena, rt) != null) "wayland" else "";
        try addEnv(list, arena, "XDG_SESSION_TYPE", session_type);
    }
}

pub fn setupEnvMap(ctx: *const Ctx, arena: std.mem.Allocator) !std.process.Environ.Map {
    var map = try ctx.env.clone(arena);
    if (try userRuntimeDir(ctx, arena)) |rt| try map.put("XDG_RUNTIME_DIR", rt);
    return map;
}

pub fn hostDeviceVolumes(ctx: *const Ctx, arena: std.mem.Allocator) ![]const []const u8 {
    var list: std.ArrayList([]const u8) = .empty;
    for ([_][]const u8{ "/dev/dri", "/dev/fuse", "/dev/snd" }) |p| if (exists(ctx.io, p)) try list.append(arena, try std.fmt.allocPrint(arena, "{s}:{s}", .{ p, p }));
    var dir = Io.Dir.cwd().openDir(ctx.io, "/dev", .{ .iterate = true }) catch return list.items;
    defer dir.close(ctx.io);
    var it = dir.iterate();
    while (it.next(ctx.io) catch null) |e| {
        if (!std.mem.startsWith(u8, e.name, "nvidia")) continue;
        const full = try std.fmt.allocPrint(arena, "/dev/{s}", .{e.name});
        try list.append(arena, try std.fmt.allocPrint(arena, "{s}:{s}", .{ full, full }));
    }
    return list.items;
}

pub const Label = struct { key: []const u8, value: []const u8 };

pub const CreateSpec = struct {
    name: []const u8,
    image: []const u8,
    labels: []const Label = &.{},
    env: []const EnvItem = &.{},
    mounts: []const []const u8 = &.{},
    device_volumes: []const []const u8 = &.{},
    entrypoint: []const u8 = "/bin/sleep",
    command: []const []const u8 = &.{"infinity"},
    runtime: []const u8 = "crun",
    userns_keep_id: bool = true,
    userns_size: u32 = 65536,
    privileged: bool = false,
    unconfined: bool = false,
    host_ipc: bool = false,
    host_network: bool = false,
    host_pid: bool = false,
    unlimited_pids: bool = false,
    host_ulimits: bool = false,
    keep_groups: bool = true,
    user: []const u8 = "root:root",
};

pub fn createArgv(allocator: std.mem.Allocator, spec: CreateSpec) ![]const []const u8 {
    var list: std.ArrayList([]const u8) = .empty;
    try list.appendSlice(allocator, &.{ "podman", "create", "--name", spec.name });
    if (spec.privileged) try list.append(allocator, "--privileged");
    if (spec.unconfined) try list.appendSlice(allocator, &.{ "--security-opt", "label=disable", "--security-opt", "apparmor=unconfined" });
    if (spec.unlimited_pids) try list.append(allocator, "--pids-limit=-1");
    if (spec.user.len > 0) try list.appendSlice(allocator, &.{ "--user", spec.user });
    if (spec.host_ipc) try list.appendSlice(allocator, &.{ "--ipc", "host" });
    if (spec.host_network) try list.appendSlice(allocator, &.{ "--network", "host" });
    if (spec.host_pid) try list.appendSlice(allocator, &.{ "--pid", "host" });
    for (spec.labels) |l| try list.appendSlice(allocator, &.{ "--label", try std.fmt.allocPrint(allocator, "{s}={s}", .{ l.key, l.value }) });
    for (spec.env) |e| try list.appendSlice(allocator, &.{ "--env", try std.fmt.allocPrint(allocator, "{s}={s}", .{ e.key, e.value }) });
    for (spec.mounts) |m| try list.appendSlice(allocator, &.{ "--volume", m });
    for (spec.device_volumes) |d| try list.appendSlice(allocator, &.{ "--volume", d });
    try list.append(allocator, try std.fmt.allocPrint(allocator, "--runtime={s}", .{spec.runtime}));
    if (spec.keep_groups) try list.appendSlice(allocator, &.{ "--annotation", "run.oci.keep_original_groups=1" });
    if (spec.host_ulimits) try list.appendSlice(allocator, &.{ "--ulimit", "host" });
    if (spec.userns_keep_id) try list.appendSlice(allocator, &.{ "--userns", try std.fmt.allocPrint(allocator, "keep-id:size={d}", .{spec.userns_size}) });
    try list.appendSlice(allocator, &.{ "--entrypoint", spec.entrypoint });
    try list.append(allocator, spec.image);
    try list.appendSlice(allocator, spec.command);
    return list.toOwnedSlice(allocator);
}

pub const ExecOptions = struct {
    uid: u32,
    gid: u32,
    workdir: ?[]const u8 = null,
    env: []const EnvItem = &.{},
    interactive: bool = false,
    tty: bool = false,
};

pub fn execArgv(allocator: std.mem.Allocator, container: []const u8, cmd: []const []const u8, opts: ExecOptions) ![]const []const u8 {
    var list: std.ArrayList([]const u8) = .empty;
    try list.appendSlice(allocator, &.{ "podman", "exec" });
    if (opts.interactive) try list.append(allocator, "--interactive");
    if (opts.tty) try list.append(allocator, "--tty");
    try list.appendSlice(allocator, &.{ "--user", try std.fmt.allocPrint(allocator, "{d}:{d}", .{ opts.uid, opts.gid }) });
    if (opts.workdir) |w| try list.appendSlice(allocator, &.{ "--workdir", w });
    for (opts.env) |e| try list.appendSlice(allocator, &.{ "--env", try std.fmt.allocPrint(allocator, "{s}={s}", .{ e.key, e.value }) });
    try list.append(allocator, container);
    try list.appendSlice(allocator, cmd);
    return list.toOwnedSlice(allocator);
}

pub fn parsePodmanPs(allocator: std.mem.Allocator, text: []const u8) !std.StringHashMapUnmanaged([]const u8) {
    var map: std.StringHashMapUnmanaged([]const u8) = .empty;
    if (std.mem.trim(u8, text, " \t\r\n").len == 0) return map;
    const root = std.json.parseFromSliceLeaky(std.json.Value, allocator, text, .{}) catch return error.BadState;
    const items = switch (root) {
        .array => |a| a.items,
        else => return error.BadState,
    };
    for (items) |item| {
        const obj = switch (item) {
            .object => |o| o,
            else => continue,
        };
        const names = obj.get("Names") orelse continue;
        var name: ?[]const u8 = null;
        switch (names) {
            .string => |s| name = s,
            .array => |a| for (a.items) |n| switch (n) {
                .string => |s| {
                    name = s;
                    break;
                },
                else => {},
            },
            else => {},
        }
        const found = name orelse continue;
        const state_value = obj.get("State") orelse obj.get("Status") orelse continue;
        const state = switch (state_value) {
            .string => |s| s,
            else => continue,
        };
        try map.put(allocator, found, state);
    }
    return map;
}

pub fn stateMap(ctx: *const Ctx, filter: []const u8) !std.StringHashMapUnmanaged([]const u8) {
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ "podman", "ps", "-a", "--filter", filter, "--format", "json" });
    var env_map = try setupEnvMap(ctx, ctx.arena);
    const r = try runCapture(ctx, ctx.arena, argv.items, &env_map, null, 8 << 20);
    if (r.code != 0) return error.PodmanFailed;
    return parsePodmanPs(ctx.arena, r.stdout) catch return error.BadState;
}

pub fn startAndWait(ctx: *const Ctx, container: []const u8, filter: []const u8) !void {
    var env_map = try setupEnvMap(ctx, ctx.arena);
    var states = try stateMap(ctx, filter);
    if (states.get(container)) |s| if (std.mem.eql(u8, s, "running")) return;
    const started = try runCapture(ctx, ctx.arena, &.{ "podman", "start", container }, &env_map, null, 1 << 20);
    if (started.code != 0) {
        const detail = std.mem.trim(u8, if (started.stderr.len > 0) started.stderr else started.stdout, " \t\r\n");
        if (detail.len > 0) ui.err("couldn't start {s}: {s}", .{ container, detail });
        return error.StartFailed;
    }
    const deadline = nowMs(ctx.io) + 5_000;
    while (nowMs(ctx.io) < deadline) {
        states = stateMap(ctx, filter) catch return error.PodmanFailed;
        if (states.get(container)) |s| if (std.mem.eql(u8, s, "running")) return;
        std.Io.sleep(ctx.io, .fromMilliseconds(50), .awake) catch {};
    }
    return error.StartFailed;
}

pub fn imageId(ctx: *const Ctx, image_name: []const u8) []const u8 {
    var env_map = setupEnvMap(ctx, ctx.arena) catch return "";
    const r = runCapture(ctx, ctx.arena, &.{ "podman", "image", "inspect", image_name, "--format", "{{.Id}}" }, &env_map, null, 1 << 20) catch return "";
    if (r.code != 0) return "";
    return std.mem.trim(u8, r.stdout, " \t\r\n");
}

pub fn imageLabel(ctx: *const Ctx, image_name: []const u8, key: []const u8) []const u8 {
    var env_map = setupEnvMap(ctx, ctx.arena) catch return "";
    const fmt = std.fmt.allocPrint(ctx.arena, "{{{{index .Config.Labels \"{s}\"}}}}", .{key}) catch return "";
    const r = runCapture(ctx, ctx.arena, &.{ "podman", "image", "inspect", image_name, "--format", fmt }, &env_map, null, 4096) catch return "";
    if (r.code != 0) return "";
    const out = std.mem.trim(u8, r.stdout, " \t\r\n");
    if (std.mem.eql(u8, out, "<no value>")) return "";
    return out;
}

pub fn selfPath(ctx: *const Ctx) []const u8 {
    var buf: [std.Io.Dir.max_path_bytes]u8 = undefined;
    const len = Io.Dir.readLinkAbsolute(ctx.io, "/proc/self/exe", &buf) catch return "mt";
    return ctx.arena.dupe(u8, buf[0..len]) catch "mt";
}

pub fn hostNvidia(ctx: *const Ctx) bool {
    Io.Dir.cwd().access(ctx.io, "/dev/nvidiactl", .{}) catch return false;
    return true;
}

pub fn safeUser(name: []const u8) bool {
    if (name.len == 0 or name.len > 32) return false;
    for (name) |c| if (!(std.ascii.isAlphanumeric(c) or c == '_' or c == '-')) return false;
    return true;
}

pub fn userFromPasswd(text: []const u8, uid: u32) ?[]const u8 {
    var lines = std.mem.splitScalar(u8, text, '\n');
    while (lines.next()) |line| {
        var it = std.mem.splitScalar(u8, line, ':');
        const name = it.next() orelse continue;
        _ = it.next() orelse continue;
        const id = std.fmt.parseInt(u32, it.next() orelse continue, 10) catch continue;
        if (id == uid) return name;
    }
    return null;
}

pub const Identity = struct { name: []const u8, uid: u32, gid: u32 };

pub fn hostIdentity(ctx: *const Ctx) Identity {
    const uid = std.os.linux.getuid();
    const gid = std.os.linux.getgid();
    const passwd = Io.Dir.cwd().readFileAlloc(ctx.io, "/etc/passwd", ctx.arena, .limited(16 << 20)) catch "";
    const raw = userFromPasswd(passwd, uid) orelse (ctx.env.get("USER") orelse "user");
    return .{ .name = if (safeUser(raw)) raw else "user", .uid = uid, .gid = gid };
}

pub fn subidHas(text: []const u8, user: []const u8) bool {
    var lines = std.mem.splitScalar(u8, text, '\n');
    while (lines.next()) |raw| {
        const line = std.mem.trim(u8, raw, " \t\r");
        var it = std.mem.splitScalar(u8, line, ':');
        const name = it.next() orelse continue;
        if (!std.mem.eql(u8, name, user)) continue;
        _ = std.fmt.parseInt(u64, it.next() orelse continue, 10) catch continue;
        const count = std.fmt.parseInt(u64, it.next() orelse continue, 10) catch continue;
        if (count > 0) return true;
    }
    return false;
}

pub fn rootIsShared(mountinfo: []const u8) bool {
    var lines = std.mem.splitScalar(u8, mountinfo, '\n');
    while (lines.next()) |line| {
        var it = std.mem.tokenizeScalar(u8, line, ' ');
        var idx: usize = 0;
        var mount: []const u8 = "";
        var shared = false;
        while (it.next()) |tok| : (idx += 1) {
            if (idx == 4) mount = tok;
            if (idx >= 6) {
                if (std.mem.eql(u8, tok, "-")) break;
                if (std.mem.startsWith(u8, tok, "shared:")) shared = true;
            }
        }
        if (std.mem.eql(u8, mount, "/")) return shared;
    }
    return false;
}

pub fn runCapture(ctx: *const Ctx, allocator: std.mem.Allocator, argv: []const []const u8, env_map: ?*const std.process.Environ.Map, cwd: ?[]const u8, limit: usize) !Output {
    const r = std.process.run(allocator, ctx.io, .{
        .argv = argv,
        .environ_map = env_map,
        .cwd = if (cwd) |d| .{ .path = d } else .inherit,
        .stdout_limit = .limited(limit),
        .stderr_limit = .limited(limit),
    }) catch |e| switch (e) {
        error.FileNotFound => return .{ .code = 127, .stdout = "", .stderr = "command not found" },
        else => return error.SpawnFailed,
    };
    return .{ .code = proc.exitCode(r.term), .stdout = r.stdout, .stderr = r.stderr };
}

pub fn spawnInherit(ctx: *const Ctx, argv: []const []const u8, env_map: ?*const std.process.Environ.Map, cwd: ?[]const u8) !u8 {
    var child = std.process.spawn(ctx.io, .{
        .argv = argv,
        .environ_map = env_map,
        .cwd = if (cwd) |d| .{ .path = d } else .inherit,
    }) catch |e| switch (e) {
        error.FileNotFound => return 127,
        else => return error.SpawnFailed,
    };
    const term = child.wait(ctx.io) catch return error.WaitFailed;
    return proc.exitCode(term);
}

pub fn printCommand(allocator: std.mem.Allocator, argv: []const []const u8) void {
    ui.command("$ {s}", .{std.mem.join(allocator, " ", argv) catch return});
}

pub fn imageRefs(ctx: *const Ctx, prefix: []const u8) ![][]const u8 {
    var env_map = try setupEnvMap(ctx, ctx.arena);
    const r = try runCapture(ctx, ctx.arena, &.{ "podman", "images", "--format", "{{.Repository}}:{{.Tag}}" }, &env_map, null, 1 << 20);
    if (r.code != 0) return error.PodmanFailed;
    var out: std.ArrayList([]const u8) = .empty;
    var it = std.mem.splitScalar(u8, r.stdout, '\n');
    while (it.next()) |raw| {
        const line = std.mem.trim(u8, raw, " \t\r");
        if (line.len == 0 or !std.mem.startsWith(u8, line, prefix)) continue;
        try out.append(ctx.arena, try ctx.arena.dupe(u8, line));
    }
    return out.items;
}

pub fn removeImage(ctx: *const Ctx, ref: []const u8) bool {
    const argv = &.{ "podman", "image", "rm", ref };
    if (ctx.dry_run) {
        printCommand(ctx.arena, argv);
        return true;
    }
    var env_map = setupEnvMap(ctx, ctx.arena) catch return false;
    const r = runCapture(ctx, ctx.arena, argv, &env_map, null, 1 << 20) catch return false;
    return r.code == 0;
}

pub fn execCapture(ctx: *const Ctx, container: []const u8, argv: []const []const u8, limit: usize) ?Output {
    var full: std.ArrayList([]const u8) = .empty;
    full.appendSlice(ctx.arena, &.{ "podman", "exec", container }) catch return null;
    full.appendSlice(ctx.arena, argv) catch return null;
    var env_map = setupEnvMap(ctx, ctx.arena) catch return null;
    const r = runCapture(ctx, ctx.arena, full.items, &env_map, null, limit) catch return null;
    if (r.code != 0) return null;
    return r;
}

pub fn acquireLock(ctx: *const Ctx, path: []const u8, exclusive: bool) !Lock {
    if (std.fs.path.dirname(path)) |d| try Io.Dir.cwd().createDirPath(ctx.io, d);
    var file = try Io.Dir.cwd().createFile(ctx.io, path, .{ .truncate = false, .permissions = @enumFromInt(0o600) });
    errdefer file.close(ctx.io);
    const got = try file.tryLock(ctx.io, if (exclusive) .exclusive else .shared);
    if (!got) {
        file.close(ctx.io);
        return error.Busy;
    }
    return .{ .file = file, .io = ctx.io };
}

pub fn waitLock(ctx: *const Ctx, path: []const u8, exclusive: bool, timeout_ms: i64) !Lock {
    const deadline = nowMs(ctx.io) + timeout_ms;
    while (true) {
        return acquireLock(ctx, path, exclusive) catch |e| switch (e) {
            error.Busy => {
                if (nowMs(ctx.io) >= deadline) return error.Busy;
                std.Io.sleep(ctx.io, .fromMilliseconds(200), .awake) catch {};
                continue;
            },
            else => return e,
        };
    }
}

pub fn checkPrereqs(ctx: *const Ctx) !void {
    if (std.os.linux.geteuid() == 0) {
        ui.err("container environments must run as your normal user, not root", .{});
        return error.RunningAsRoot;
    }
    var missing = false;
    for ([_][]const u8{ "podman", "crun", "fuse-overlayfs" }) |name| {
        if (!ctx.hasCmd(name)) {
            ui.err("missing prerequisite: {s}", .{name});
            missing = true;
        }
    }
    if (!ctx.hasCmd("newuidmap") or !ctx.hasCmd("newgidmap")) {
        ui.err("missing prerequisite: shadow (newuidmap/newgidmap)", .{});
        missing = true;
    }
    const uid = std.os.linux.getuid();
    const passwd = Io.Dir.cwd().readFileAlloc(ctx.io, "/etc/passwd", ctx.arena, .limited(16 << 20)) catch "";
    const user = userFromPasswd(passwd, uid) orelse (ctx.env.get("USER") orelse "user");
    for ([_][]const u8{ "/etc/subuid", "/etc/subgid" }) |path| {
        const text = Io.Dir.cwd().readFileAlloc(ctx.io, path, ctx.arena, .limited(4 << 20)) catch "";
        if (!subidHas(text, user)) {
            ui.err("missing prerequisite: {s} range for {s} (e.g. {s}:100000:65536)", .{ path, user, user });
            missing = true;
        }
    }
    if ((try userRuntimeDir(ctx, ctx.arena)) == null) {
        ui.err("missing prerequisite: runtime directory /run/user/{d}", .{uid});
        missing = true;
    }
    const mountinfo = Io.Dir.cwd().readFileAlloc(ctx.io, "/proc/self/mountinfo", ctx.arena, .limited(8 << 20)) catch "";
    if (mountinfo.len > 0 and !rootIsShared(mountinfo)) {
        ui.err("missing prerequisite: shared root mount propagation (run: sudo mount --make-rshared /)", .{});
        missing = true;
    }
    if (missing) {
        ui.plain("    install host prerequisites once as root:  sudo pacman -S --needed podman crun shadow fuse-overlayfs", .{});
        return error.MissingDependency;
    }
}

pub fn recipeHash(allocator: std.mem.Allocator, recipe: []const u8) ![]const u8 {
    var digest: [32]u8 = undefined;
    std.crypto.hash.sha2.Sha256.hash(recipe, &digest, .{});
    const hex = std.fmt.bytesToHex(digest, .lower);
    return allocator.dupe(u8, hex[0..16]);
}

pub fn imageReference(allocator: std.mem.Allocator, tag_prefix: []const u8, hash: []const u8) ![]const u8 {
    return std.fmt.allocPrint(allocator, "{s}:{s}", .{ tag_prefix, hash });
}

pub const PreparedImage = struct {
    tag_prefix: []const u8,
    recipe: []const u8,
    work_dir: []const u8,
    lock_path: []const u8,
    force: bool = false,
};

pub const PreparedResult = struct {
    reference: []const u8,
    image_id: []const u8,
    recipe_hash: []const u8,
};

pub fn ensurePreparedImage(ctx: *const Ctx, spec: PreparedImage) !PreparedResult {
    const hash = try recipeHash(ctx.arena, spec.recipe);
    const ref = try imageReference(ctx.arena, spec.tag_prefix, hash);
    const cf_path = try std.fmt.allocPrint(ctx.arena, "{s}/Containerfile", .{spec.work_dir});
    if (ctx.dry_run) {
        if (spec.force) {
            var build: std.ArrayList([]const u8) = .empty;
            try build.appendSlice(ctx.arena, &.{ "podman", "build", "--force-rm", "--no-cache", "-t", ref, "-f", cf_path, spec.work_dir });
            printCommand(ctx.arena, build.items);
        }
        return .{ .reference = ref, .image_id = imageId(ctx, ref), .recipe_hash = hash };
    }
    if (!spec.force) {
        const existing = imageId(ctx, ref);
        if (existing.len > 0) return .{ .reference = ref, .image_id = existing, .recipe_hash = hash };
    }
    var lock = try waitLock(ctx, spec.lock_path, true, 600_000);
    defer lock.release();
    if (!spec.force) {
        const again = imageId(ctx, ref);
        if (again.len > 0) return .{ .reference = ref, .image_id = again, .recipe_hash = hash };
    }
    try Io.Dir.cwd().createDirPath(ctx.io, spec.work_dir);
    try Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = cf_path, .data = spec.recipe });
    var map = try setupEnvMap(ctx, ctx.arena);
    ui.dim("preparing container image {s} (first use only)", .{ref});
    var build: std.ArrayList([]const u8) = .empty;
    try build.appendSlice(ctx.arena, &.{ "podman", "build", "--force-rm" });
    if (spec.force) try build.append(ctx.arena, "--no-cache");
    try build.appendSlice(ctx.arena, &.{ "-t", ref, "-f", cf_path, spec.work_dir });
    const code = try spawnInherit(ctx, build.items, &map, null);
    if (code != 0) {
        ui.err("couldn't build container image {s}", .{ref});
        return error.ImageBuildFailed;
    }
    const built = imageId(ctx, ref);
    if (built.len == 0) {
        ui.err("container image {s} is missing after build", .{ref});
        return error.ImageBuildFailed;
    }
    return .{ .reference = ref, .image_id = built, .recipe_hash = hash };
}

pub fn pullImage(ctx: *const Ctx, reference: []const u8) !void {
    const argv = &.{ "podman", "pull", reference };
    if (ctx.dry_run) {
        printCommand(ctx.arena, argv);
        return;
    }
    var map = try setupEnvMap(ctx, ctx.arena);
    const code = try spawnInherit(ctx, argv, &map, null);
    if (code != 0) {
        ui.err("couldn't pull {s}", .{reference});
        return error.ImagePullFailed;
    }
}

pub fn setupNvidia(ctx: *const Ctx, container: []const u8) void {
    if (!hostNvidia(ctx)) return;
    const script =
        "for f in $(find /run/host/usr/lib /run/host/usr/lib32 -maxdepth 6 \\( -type f -o -type l \\) \\( -iname '*nvidia*' -o -iname 'libcuda*' -o -iname 'libnvoptix*' -o -iname 'libnvcuvid*' \\) 2>/dev/null); do d=${f#/run/host}; [ -e \"$d\" ] && continue; mkdir -p \"$(dirname \"$d\")\"; ln -s \"$f\" \"$d\"; done;" ++
        "for f in $(find /run/host/usr/bin /run/host/usr/sbin /run/host/bin /run/host/sbin -maxdepth 1 -type f -iname '*nvidia*' 2>/dev/null); do d=${f#/run/host}; [ -e \"$d\" ] && continue; mkdir -p \"$(dirname \"$d\")\"; ln -s \"$f\" \"$d\"; done;" ++
        "for f in $(find /run/host/etc -maxdepth 6 -iname '*nvidia*' -type f 2>/dev/null); do d=${f#/run/host}; [ -e \"$d\" ] && continue; mkdir -p \"$(dirname \"$d\")\"; ln -s \"$f\" \"$d\"; done;" ++
        "for f in $(find /run/host/usr/share -maxdepth 7 -type f \\( -path '*/glvnd/egl_vendor.d/*nvidia*' -o -path '*/OpenCL/vendors/*nvidia*' -o -path '*/X11/xorg.conf.d/*nvidia*' -o -path '*/egl_external_platform.d/*nvidia*' -o -path '*/nvidia/nvoptix.bin' -o -path '*/vulkan/explicit_layer.d/*nvidia*' -o -path '*/vulkan/icd.d/*nvidia*' -o -path '*/vulkan/implicit_layer.d/*nvidia*' -o -path '*/vulkansc/icd.d/*nvidia*' -o -name '*nvidia*.icd' -o -name '*nvidia*.json' -o -name '*nvidia.yaml' \\) 2>/dev/null); do d=${f#/run/host}; [ -e \"$d\" ] && continue; mkdir -p \"$(dirname \"$d\")\"; ln -s \"$f\" \"$d\"; done;" ++
        "ldconfig 2>/dev/null || true";
    var env_map = setupEnvMap(ctx, ctx.arena) catch return;
    _ = runCapture(ctx, ctx.arena, &.{ "podman", "exec", container, "sh", "-c", script }, &env_map, null, 1 << 20) catch return;
}

test "exec argv carries user workdir env and command" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const argv = try execArgv(a, "malta-temp-dev", &.{ "echo", "hi" }, .{
        .uid = 1000,
        .gid = 1000,
        .workdir = "/home/u/dev",
        .env = &.{ .{ .key = "XDG_RUNTIME_DIR", .value = "/run/user/1000" }, .{ .key = "WAYLAND_DISPLAY", .value = "wayland-1" } },
        .interactive = true,
        .tty = true,
    });
    const joined = try std.mem.join(a, " ", argv);
    try std.testing.expect(std.mem.startsWith(u8, joined, "podman exec --interactive --tty --user 1000:1000 --workdir /home/u/dev --env XDG_RUNTIME_DIR=/run/user/1000 --env WAYLAND_DISPLAY=wayland-1 malta-temp-dev echo hi"));
}

test "parse podman ps json" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const text =
        \\[{"Names":["malta-temp-a"],"State":"running","Labels":{"malta.temp":"1"}},
        \\ {"Names":"malta-temp-b","Status":"Exited (0)"}]
    ;
    var map = try parsePodmanPs(a, text);
    try std.testing.expectEqualStrings("running", map.get("malta-temp-a").?);
    try std.testing.expectEqualStrings("Exited (0)", map.get("malta-temp-b").?);
    try std.testing.expect(map.get("missing") == null);
    const empty = try parsePodmanPs(a, "");
    try std.testing.expect(empty.count() == 0);
}

test "create argv carries generic container flags" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const labels = [_]Label{ .{ .key = "malta.temp", .value = "1" }, .{ .key = "malta.temp.name", .value = "dev" } };
    const env = [_]EnvItem{.{ .key = "HOME", .value = "/state/home" }};
    const mounts = [_][]const u8{ "/tmp:/tmp:rslave", "/home/u:/home/u:rslave" };
    const devices = [_][]const u8{"/dev/dri:/dev/dri"};
    const argv = try createArgv(a, .{
        .name = "malta-temp-dev",
        .image = "localhost/malta-temp-base:0123456789abcdef",
        .labels = &labels,
        .env = &env,
        .mounts = &mounts,
        .device_volumes = &devices,
        .privileged = true,
        .unconfined = true,
        .host_ipc = true,
        .host_network = true,
        .host_pid = true,
        .unlimited_pids = true,
        .host_ulimits = true,
    });
    const joined = try std.mem.join(a, " ", argv);
    try std.testing.expect(std.mem.startsWith(u8, joined, "podman create --name malta-temp-dev --privileged --security-opt label=disable --security-opt apparmor=unconfined --pids-limit=-1 --user root:root --ipc host --network host --pid host"));
    try std.testing.expect(std.mem.indexOf(u8, joined, "--label malta.temp=1 --label malta.temp.name=dev") != null);
    try std.testing.expect(std.mem.indexOf(u8, joined, "--env HOME=/state/home") != null);
    try std.testing.expect(std.mem.indexOf(u8, joined, "/home/u:/home/u:rslave") != null);
    try std.testing.expect(std.mem.indexOf(u8, joined, "/dev/dri:/dev/dri") != null);
    try std.testing.expect(std.mem.indexOf(u8, joined, "--runtime=crun") != null);
    try std.testing.expect(std.mem.indexOf(u8, joined, "--userns keep-id:size=65536") != null);
    try std.testing.expect(std.mem.indexOf(u8, joined, "--entrypoint /bin/sleep localhost/malta-temp-base:0123456789abcdef infinity") != null);
}

test "content hash changes with recipe and is stable" {
    const a = std.testing.allocator;
    const h1 = try recipeHash(a, "FROM arch\nRUN one\n");
    defer a.free(h1);
    const h2 = try recipeHash(a, "FROM arch\nRUN one\n");
    defer a.free(h2);
    const h3 = try recipeHash(a, "FROM arch\nRUN two\n");
    defer a.free(h3);
    try std.testing.expectEqualStrings(h1, h2);
    try std.testing.expectEqual(@as(usize, 16), h1.len);
    try std.testing.expect(!std.mem.eql(u8, h1, h3));
    const ref = try imageReference(a, "localhost/malta-temp-base", h1);
    defer a.free(ref);
    try std.testing.expect(std.mem.startsWith(u8, ref, "localhost/malta-temp-base:"));
}

test "user subids and mount propagation helpers" {
    try std.testing.expect(subidHas("user:100000:65536\nother:1:2\n", "user"));
    try std.testing.expect(!subidHas("user:100000:0\n", "user"));
    try std.testing.expectEqualStrings("gabriel", userFromPasswd("root:x:0:0::/root:/bin/sh\ngabriel:x:1000:1000::/home/gabriel:/bin/zsh\n", 1000).?);
    try std.testing.expect(userFromPasswd("root:x:0:0::/root:/bin/sh\n", 1000) == null);
    try std.testing.expect(rootIsShared("36 35 98:0 / / rw shared:1 - ext4 /dev/root rw\n"));
    try std.testing.expect(!rootIsShared("36 35 98:0 / / rw private:1 - ext4 /dev/root rw\n"));
}

test "workdir maps to host root outside home and tmp" {
    const a = std.testing.allocator;
    const home = "/home/u";
    try std.testing.expectEqualStrings("/home/u/proj", try workdir(a, "/home/u/proj", home));
    try std.testing.expectEqualStrings("/home/u", try workdir(a, "/home/u", home));
    try std.testing.expectEqualStrings("/tmp/x", try workdir(a, "/tmp/x", home));
    const outside = try workdir(a, "/var/tmp/x", home);
    defer a.free(outside);
    try std.testing.expectEqualStrings("/run/host/var/tmp/x", outside);
    try std.testing.expectEqualStrings("/run/host", try workdir(a, "/", home));
    try std.testing.expectEqualStrings("/run/host/etc", try workdir(a, "/run/host/etc", home));
}
