const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const ui = @import("ui/mod.zig");

pub const Report = struct {
    code: u8,
    stdout: []u8,
    stderr: []u8,
};

pub fn exitCode(term: std.process.Child.Term) u8 {
    return switch (term) {
        .exited => |c| c,
        .signal, .stopped => |s| 128 +| @as(u8, @truncate(@backingInt(s))),
        .unknown => 255,
    };
}

pub fn runCapture(io: Io, gpa: std.mem.Allocator, argv: []const []const u8, cwd: ?[]const u8, limit: usize) !Report {
    const r = std.process.run(gpa, io, .{
        .argv = argv,
        .cwd = if (cwd) |d| .{ .path = d } else .inherit,
        .stdout_limit = .limited(limit),
        .stderr_limit = .limited(limit),
    }) catch |e| switch (e) {
        error.FileNotFound => return .{ .code = 127, .stdout = &.{}, .stderr = try gpa.dupe(u8, "command not found") },
        error.OutOfMemory => return error.OutOfMemory,
        else => return error.SpawnFailed,
    };
    return .{ .code = exitCode(r.term), .stdout = r.stdout, .stderr = r.stderr };
}

pub const Ctx = struct {
    io: Io,
    arena: Allocator,
    gpa: Allocator,
    env: *const std.process.Environ.Map,

    yes: bool = false,
    dry_run: bool = false,
    verbose: bool = false,
    notes: ?*std.ArrayList([]const u8) = null,

    dbpath: []const u8,
    pacman_conf: []const u8,
    pacman: []const u8,
    cache_dir: []const u8,
    state_dir: []const u8,
    config_dir: []const u8,
    data_dir: []const u8,
    apps_dir: []const u8,
    bin_dir: []const u8,
    aur_url: []const u8,
    sudo: ?[]const u8,
    is_root: bool,

    pub fn init(io: Io, arena: Allocator, gpa: Allocator, env: *const std.process.Environ.Map) !Ctx {
        const home = env.get("HOME") orelse "/root";
        const is_root = std.os.linux.geteuid() == 0;
        const xdg_cache = env.get("XDG_CACHE_HOME") orelse try std.fmt.allocPrint(arena, "{s}/.cache", .{home});
        const xdg_state = env.get("XDG_STATE_HOME") orelse try std.fmt.allocPrint(arena, "{s}/.local/state", .{home});
        const xdg_data = env.get("XDG_DATA_HOME") orelse try std.fmt.allocPrint(arena, "{s}/.local/share", .{home});
        const xdg_config = env.get("XDG_CONFIG_HOME") orelse try std.fmt.allocPrint(arena, "{s}/.config", .{home});
        return .{
            .io = io,
            .arena = arena,
            .gpa = gpa,
            .env = env,
            .dbpath = env.get("MALTA_DBPATH") orelse "/var/lib/pacman",
            .pacman_conf = env.get("MALTA_PACMAN_CONF") orelse "/etc/pacman.conf",
            .pacman = env.get("MALTA_PACMAN") orelse "pacman",
            .cache_dir = env.get("MALTA_CACHE_DIR") orelse try std.fmt.allocPrint(arena, "{s}/malta", .{xdg_cache}),
            .state_dir = env.get("MALTA_STATE_DIR") orelse try std.fmt.allocPrint(arena, "{s}/malta", .{xdg_state}),
            .config_dir = env.get("MALTA_CONFIG_DIR") orelse try std.fmt.allocPrint(arena, "{s}/malta", .{xdg_config}),
            .data_dir = try std.fmt.allocPrint(arena, "{s}/malta", .{xdg_data}),
            .apps_dir = try std.fmt.allocPrint(arena, "{s}/applications", .{xdg_data}),
            .bin_dir = env.get("MALTA_BIN_DIR") orelse try std.fmt.allocPrint(arena, "{s}/.local/bin", .{home}),
            .aur_url = env.get("MALTA_AUR_URL") orelse "https://aur.archlinux.org",
            .sudo = if (is_root) null else (env.get("MALTA_SUDO") orelse "sudo"),
            .is_root = is_root,
        };
    }

    pub fn setting(self: *const Ctx, key: []const u8) ?[]const u8 {
        const p = self.path("{s}/settings", .{self.config_dir}) catch return null;
        const text = Io.Dir.cwd().readFileAlloc(self.io, p, self.arena, .limited(1 << 16)) catch return null;
        return settingIn(text, key);
    }

    pub fn path(self: *const Ctx, comptime fmt: []const u8, args: anytype) ![]const u8 {
        return std.fmt.allocPrint(self.arena, fmt, args);
    }

    pub fn hasCmd(self: *const Ctx, name: []const u8) bool {
        const p = self.env.get("PATH") orelse "/usr/local/bin:/usr/bin:/bin";
        var it = std.mem.tokenizeScalar(u8, p, ':');
        var buf: [Io.Dir.max_path_bytes]u8 = undefined;
        while (it.next()) |dir| {
            const full = std.fmt.bufPrint(&buf, "{s}/{s}", .{ dir, name }) catch continue;
            Io.Dir.cwd().access(self.io, full, .{ .execute = true }) catch continue;
            return true;
        }
        return false;
    }

    fn echo(self: *const Ctx, argv: []const []const u8) void {
        ui.command("$ {s}", .{std.mem.join(self.arena, " ", argv) catch return});
    }

    pub fn run(self: *const Ctx, argv: []const []const u8) !void {
        return self.runIn(argv, null);
    }

    pub fn runIn(self: *const Ctx, argv: []const []const u8, cwd: ?[]const u8) !void {
        if (self.dry_run or self.verbose) self.echo(argv);
        if (self.dry_run) return;
        var c = std.process.spawn(self.io, .{
            .argv = argv,
            .cwd = if (cwd) |d| .{ .path = d } else .inherit,
        }) catch return error.SpawnFailed;
        const term = c.wait(self.io) catch return error.WaitFailed;
        if (exitCode(term) != 0) return error.CommandFailed;
    }

    pub fn rootArgv(self: *const Ctx, argv: []const []const u8) ![]const []const u8 {
        const s = self.sudo orelse return argv;
        const full = try self.arena.alloc([]const u8, argv.len + 1);
        full[0] = s;
        @memcpy(full[1..], argv);
        return full;
    }

    pub fn runRoot(self: *const Ctx, argv: []const []const u8) !void {
        return self.run(try self.rootArgv(argv));
    }

    pub fn cacheSudo(self: *const Ctx) !void {
        const s = self.sudo orelse return;
        if (!std.mem.eql(u8, std.fs.path.basename(s), "sudo") or self.dry_run) return;
        try self.run(&.{ s, "-v" });
    }

    pub fn capture(self: *const Ctx, argv: []const []const u8, cwd: ?[]const u8) !Report {
        if (self.verbose) self.echo(argv);
        return runCapture(self.io, self.arena, argv, cwd, 64 * 1024 * 1024);
    }

    pub fn confirm(self: *const Ctx, comptime fmt: []const u8, args: anytype, default_yes: bool) bool {
        if (self.yes) return true;
        if (!ui.stdinIsInteractive()) return default_yes;
        if (default_yes) ui.question(fmt ++ " [Y/n] ", args) else ui.question(fmt ++ " [y/N] ", args);
        var buf: [64]u8 = undefined;
        const stdin: Io.File = .{ .handle = std.posix.STDIN_FILENO, .flags = .{ .nonblocking = false } };
        const n = stdin.readStreaming(self.io, &.{&buf}) catch return false;
        const ans = std.mem.trim(u8, buf[0..n], " \t\r\n");
        if (ans.len == 0) return default_yes;
        return ans[0] == 'y' or ans[0] == 'Y';
    }

    pub fn localIndexPath(self: *const Ctx) ![]const u8 {
        return self.path("{s}/local.idx", .{self.cache_dir});
    }
    pub fn syncIndexPath(self: *const Ctx) ![]const u8 {
        return self.path("{s}/sync.idx", .{self.cache_dir});
    }
};

pub const Out = struct {
    buf: std.ArrayList(u8) = .empty,
    gpa: Allocator,
    colorize: bool,

    pub fn init(gpa: Allocator) Out {
        return .{ .gpa = gpa, .colorize = ui.colorOnStdout() };
    }

    pub fn print(self: *Out, comptime fmt: []const u8, args: anytype) void {
        self.buf.print(self.gpa, fmt, args) catch {};
    }

    pub fn styled(self: *Out, style: ui.Style, text: []const u8) void {
        if (self.colorize) self.buf.appendSlice(self.gpa, style.code()) catch {};
        self.buf.appendSlice(self.gpa, text) catch {};
        if (self.colorize) self.buf.appendSlice(self.gpa, ui.Style.reset.code()) catch {};
    }

    pub fn flush(self: *Out) void {
        var wrapped: std.ArrayList(u8) = .empty;
        defer wrapped.deinit(self.gpa);
        ui.wrapInto(&wrapped, self.gpa, self.buf.items, ui.termWidth());
        ui.writeStdoutAll(wrapped.items);
        self.buf.clearRetainingCapacity();
    }
};

pub fn settingIn(text: []const u8, key: []const u8) ?[]const u8 {
    var found: ?[]const u8 = null;
    var lines = std.mem.tokenizeScalar(u8, text, '\n');
    while (lines.next()) |raw| {
        const l = std.mem.trim(u8, raw, " \t\r");
        if (l.len == 0 or l[0] == '#') continue;
        const eq = std.mem.findScalar(u8, l, '=') orelse continue;
        if (std.mem.eql(u8, std.mem.trim(u8, l[0..eq], " \t"), key)) found = std.mem.trim(u8, l[eq + 1 ..], " \t");
    }
    return found;
}

pub fn isNo(v: []const u8) bool {
    for ([_][]const u8{ "no", "false", "off", "0" }) |n| if (std.ascii.eqlIgnoreCase(v, n)) return true;
    return false;
}

pub fn fresh(io: Io, path: []const u8, seconds: i64) bool {
    const st = Io.Dir.cwd().statFile(io, path, .{}) catch return false;
    const age = Io.Timestamp.now(io, .real).toNanoseconds() - st.mtime.toNanoseconds();
    return age >= 0 and age < seconds * std.time.ns_per_s;
}

test settingIn {
    const t = "# malta settings\ndefault_repos = yes\n  default_repos=no  \nother = 1\n";
    try std.testing.expectEqualStrings("no", settingIn(t, "default_repos").?);
    try std.testing.expect(settingIn(t, "missing") == null);
    try std.testing.expect(isNo("Off") and !isNo("yes"));
}

test fresh {
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const path = try std.fmt.allocPrint(std.testing.allocator, ".zig-cache/tmp/{s}/stamp", .{tmp.sub_path});
    defer std.testing.allocator.free(path);
    try Io.Dir.cwd().writeFile(std.testing.io, .{ .sub_path = path, .data = "" });
    try std.testing.expect(fresh(std.testing.io, path, 3600));
    try std.testing.expect(!fresh(std.testing.io, path, 0));
    try std.testing.expect(!fresh(std.testing.io, ".zig-cache/tmp/no-such-stamp", 3600));
}
